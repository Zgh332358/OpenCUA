//! Path-A Restricted CLI Sandbox for L1 Fast Terminal Operations.
//!
//! Security boundaries:
//! - Hard denylist blocks destructive system commands, registry edits, credential theft, and encoded shells.
//! - Distinguishes read-only inspection commands (`is_readonly_cli`) from mutating commands (which
//!   must pass through the Harness Approval Gate).
//! - Runs hidden (`CREATE_NO_WINDOW`) with bounded stdout/stderr (16 KB) and a strict 15s timeout.

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_OUTPUT_BYTES: usize = 16 * 1024;
const CLI_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CliOutput {
    pub ok: bool,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub elapsed_ms: u64,
    pub readonly: bool,
}

const HARD_DENY_PATTERNS: &[&str] = &[
    "rm -rf",
    "del /f",
    "del /s",
    "rmdir /s",
    "remove-item -recurse",
    "format-volume",
    "format.com",
    "format c:",
    "format d:",
    "format e:",
    "diskpart",
    "bcdedit",
    "shutdown",
    "restart-computer",
    "reg delete",
    "reg add",
    "net user",
    "net localgroup",
    "runas",
    "-encodedcommand",
    " -enc ",
    "invoke-expression",
    "iex ",
    "iex(",
    "downloadstring",
    "\\.ssh",
    "/.ssh",
    "id_rsa",
    "chrome\\user data",
    "edge\\user data",
    "credentials",
    "lsass",
    "mimikatz",
];

const READONLY_PREFIXES: &[&str] = &[
    "dir",
    "ls",
    "get-childitem",
    "get-content",
    "type ",
    "cat ",
    "pwd",
    "get-location",
    "whoami",
    "hostname",
    "get-date",
    "date /t",
    "ipconfig",
    "systeminfo",
    "where ",
    "where.exe",
    "get-process",
    "tasklist",
    "git status",
    "git log",
    "git diff",
    "git branch",
    "python --version",
    "node -v",
    "node --version",
    "cargo --version",
    "rustc --version",
];

/// Returns `Err(reason)` if the command hits the hard security denylist.
pub fn validate_cli_command(cmd: &str) -> Result<(), String> {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return Err("命令不能为空".into());
    }
    if trimmed.len() > 1000 {
        return Err("命令长度超过安全上限 (1000 字符)".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    for pat in HARD_DENY_PATTERNS {
        if lower.contains(pat) {
            return Err(format!("安全沙箱硬拦截危险命令模式: `{pat}`"));
        }
    }
    Ok(())
}

/// Conservative check: returns `true` ONLY for simple, unchained read-only inspection commands.
pub fn is_readonly_cli(cmd: &str) -> bool {
    let trimmed = cmd.trim();
    if validate_cli_command(trimmed).is_err() {
        return false;
    }
    // Reject shell chaining / redirection / subshells for automatic read-only classification
    if trimmed.contains(';')
        || trimmed.contains('|')
        || trimmed.contains('&')
        || trimmed.contains('>')
        || trimmed.contains('<')
        || trimmed.contains("$(")
        || trimmed.contains('`')
    {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    READONLY_PREFIXES
        .iter()
        .any(|p| lower == p.trim() || lower.starts_with(p))
}

/// Execute a PowerShell command inside a restricted working directory with hard deny & timeout.
pub fn run_restricted_cli(cmd: &str, working_dir: Option<&str>) -> Result<CliOutput, String> {
    validate_cli_command(cmd)?;
    let readonly = is_readonly_cli(cmd);
    let t0 = Instant::now();

    let wrapped = format!(
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $OutputEncoding = [System.Text.Encoding]::UTF8; {cmd}"
    );
    let mut command = Command::new("powershell.exe");
    command
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &wrapped])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);

    if let Some(dir) = working_dir.filter(|d| !d.trim().is_empty()) {
        command.current_dir(dir);
    }

    let mut child = command.spawn().map_err(|e| format!("启动 CLI 子进程失败: {e}"))?;

    let deadline = Instant::now() + CLI_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("CLI 命令执行超时 (>{}s)，已强行终止", CLI_TIMEOUT.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(format!("等待 CLI 子进程异常: {e}"));
            }
        }
    }

    let out = child
        .wait_with_output()
        .map_err(|e| format!("读取 CLI 输出失败: {e}"))?;
    let exit_code = out.status.code().unwrap_or(-1);
    let mut stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if stdout.len() > MAX_OUTPUT_BYTES {
        let mut cut = MAX_OUTPUT_BYTES;
        while cut > 0 && !stdout.is_char_boundary(cut) {
            cut -= 1;
        }
        stdout.truncate(cut);
        stdout.push_str("\n...[truncated]");
    }
    if stderr.len() > MAX_OUTPUT_BYTES {
        let mut cut = MAX_OUTPUT_BYTES;
        while cut > 0 && !stderr.is_char_boundary(cut) {
            cut -= 1;
        }
        stderr.truncate(cut);
        stderr.push_str("\n...[truncated]");
    }

    Ok(CliOutput {
        ok: exit_code == 0,
        exit_code,
        stdout: stdout.trim().to_string(),
        stderr: stderr.trim().to_string(),
        elapsed_ms: t0.elapsed().as_millis() as u64,
        readonly,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_readonly_get_date_with_format_flag() {
        assert!(validate_cli_command("Get-Date -Format yyyy-MM-dd").is_ok());
        assert!(is_readonly_cli("Get-Date -Format yyyy-MM-dd"));
        assert!(!is_readonly_cli("Get-Date; Remove-Item foo"));
    }

    #[test]
    fn blocks_hard_denylist_commands() {
        assert!(validate_cli_command("rm -rf /").is_err());
        assert!(validate_cli_command("Format-Volume -DriveLetter C").is_err());
        assert!(validate_cli_command("shutdown /s /t 0").is_err());
        assert!(validate_cli_command("powershell -EncodedCommand ZQBjAGgAbwA=").is_err());
    }
}
