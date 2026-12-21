//! Native high-speed Windows OS tools (`open_app`, `open_url`, `focus_window`).
//! Replaces slow 3-4 step Win+R / Start Menu GUI navigation with <20ms deterministic OS calls.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

use crate::probe;

/// Cached Start Menu `.lnk` shortcut index: lowercase stem -> full path.
static SHORTCUT_INDEX: OnceLock<HashMap<String, PathBuf>> = OnceLock::new();

fn collect_lnk(dir: &Path, depth: usize, out: &mut HashMap<String, PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_lnk(&path, depth + 1, out);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                let key = stem.to_ascii_lowercase();
                out.entry(key).or_insert(path);
            }
        }
    }
}

fn shortcut_index() -> &'static HashMap<String, PathBuf> {
    SHORTCUT_INDEX.get_or_init(|| {
        let mut map = HashMap::new();
        let roots = [
            std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs")),
            std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs")),
            std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Desktop")),
            std::env::var_os("PUBLIC").map(|p| PathBuf::from(p).join("Desktop")),
        ];
        for root in roots.into_iter().flatten() {
            collect_lnk(&root, 0, &mut map);
        }
        map
    })
}

/// Common Chinese & English desktop app aliases -> candidate process / shortcut / executable names.
fn app_aliases(name: &str) -> Vec<String> {
    let lower = name.trim().to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower).to_string();
    let mut out = vec![lower.clone()];
    if stem != lower {
        out.push(stem.clone());
    }
    let extras: &[&str] = match stem.as_str() {
        "微信" | "wechat" | "weixin" => &["weixin", "wechat", "微信"],
        "企业微信" | "wecom" | "wxwork" => &["wxwork", "企业微信"],
        "chrome" | "google chrome" | "谷歌浏览器" | "谷歌" | "chome" => &["chrome", "google chrome"],
        "edge" | "微软浏览器" | "浏览器" => &["msedge", "microsoft edge", "chrome", "google chrome"],
        "记事本" | "notepad" => &["notepad", "记事本"],
        "计算器" | "calc" | "calculator" => &["calc", "calculator"],
        "资源管理器" | "文件资源管理器" | "explorer" => &["explorer"],
        "终端" | "命令行" | "terminal" | "wt" => &["wt", "powershell", "cmd"],
        "设置" | "系统设置" | "settings" => &["ms-settings:"],
        "vscode" | "vs code" | "code" => &["code", "visual studio code"],
        "飞书" | "feishu" | "lark" => &["feishu", "lark", "飞书"],
        "钉钉" | "dingtalk" => &["dingtalk", "钉钉"],
        "qq" => &["qq", "tencent qq"],
        "网易云音乐" | "cloudmusic" => &["cloudmusic", "网易云音乐"],
        "画图" | "mspaint" | "paint" => &["mspaint"],
        _ => &[],
    };
    for &e in extras {
        if !out.iter().any(|x| x == e) {
            out.push(e.to_string());
        }
    }
    out
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn shell_execute(file: &str, params: Option<&str>) -> Result<(), String> {
    let file_w = to_wide(file);
    let params_w = params.map(to_wide);
    let params_ptr = params_w
        .as_ref()
        .map(|v| PCWSTR(v.as_ptr()))
        .unwrap_or(PCWSTR::null());

    // ShellExecuteW returns an HINSTANCE > 32 on success.
    let res = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(file_w.as_ptr()),
            params_ptr,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = res.0 as isize;
    if code <= 32 {
        return Err(format!("ShellExecuteW failed for '{file}' (code={code})"));
    }
    Ok(())
}

/// Restore and force-bring the largest window matching `target` (including minimized windows)
/// to the foreground, and VERIFY it genuinely holds foreground focus (no silent false-OK!).
pub fn focus_window(target: &str) -> Result<String, String> {
    let aliases = app_aliases(target);
    let mut matched_desc: Option<String> = None;
    for cand in &aliases {
        if let Ok((_, win)) = probe::find_target_including_minimized(cand) {
            if probe::ensure_window_in_front(win.hwnd, win.pid, 420) {
                return Ok(format!(
                    "focused {} ({}, rect={:?}) [verified foreground]",
                    win.process_name, win.title, win.rect
                ));
            }
            matched_desc = Some(format!("{} ({})", win.process_name, win.title));
        }
    }
    if let Some(desc) = matched_desc {
        let fg_now = probe::foreground_window_identity()
            .map(|(_, pid, p)| format!("{p} (pid={pid})"))
            .unwrap_or_else(|| "unknown".into());
        return Err(format!(
            "TARGET_NOT_IN_FRONT: found {desc} but foreground remained {fg_now}"
        ));
    }
    Err(format!("no visible or minimized window matching '{target}'"))
}

/// Focus an already-running app or launch/wake it (including tray-hidden apps like WeChat 4.0)
/// via Start Menu `.lnk`, common install paths, or `ShellExecuteW`, then verify foreground focus.
pub fn open_app(name: &str) -> Result<(&'static str, String), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("app name cannot be empty".into());
    }

    // 1) Already running as a visible/minimized window AND genuinely brought to foreground?
    if let Ok(msg) = focus_window(trimmed) {
        return Ok(("os-focus", msg));
    }

    let aliases = app_aliases(trimmed);

    // Helper: after launching/waking via shortcut or exe (e.g. tray-hidden WeChat), wait briefly
    // and force-focus the woken window so it sits above Step Code / browser!
    let verify_after_launch = |via: &'static str, launched: String| -> Result<(&'static str, String), String> {
        std::thread::sleep(std::time::Duration::from_millis(450));
        if let Ok(fmsg) = focus_window(trimmed) {
            return Ok((via, format!("{launched} -> {fmsg}")));
        }
        Ok((via, launched))
    };

    // 2) Direct URI scheme (e.g. `ms-settings:`)
    for cand in &aliases {
        if cand.ends_with(':') {
            shell_execute(cand, None)?;
            return Ok(("os-shell-uri", format!("launched {cand}")));
        }
    }

    // 3) Match Start Menu / Desktop `.lnk` shortcut index (exact match first, then substring).
    let index = shortcut_index();
    for cand in &aliases {
        if let Some(path) = index.get(cand.as_str()) {
            let p = path.to_string_lossy().into_owned();
            shell_execute(&p, None)?;
            return verify_after_launch("os-shortcut", format!("launched shortcut {p}"));
        }
    }
    for cand in &aliases {
        if cand.chars().count() < 2 {
            continue;
        }
        if let Some((_, path)) = index.iter().find(|(k, _)| k.contains(cand.as_str())) {
            let p = path.to_string_lossy().into_owned();
            shell_execute(&p, None)?;
            return verify_after_launch("os-shortcut", format!("launched shortcut {p}"));
        }
    }

    // 4) Well-known standard Windows install paths for apps often missing from PATH (e.g. WeChat / Chrome).
    let known_paths: &[(&str, &[&str])] = &[
        (
            "wechat",
            &[
                r"C:\Program Files\Tencent\Weixin\Weixin.exe",
                r"C:\Program Files (x86)\Tencent\WeChat\WeChat.exe",
                r"D:\Program Files\Tencent\Weixin\Weixin.exe",
                r"D:\Program Files (x86)\Tencent\WeChat\WeChat.exe",
                r"D:\WeChat\WeChat.exe",
            ],
        ),
        (
            "chrome",
            &[
                r"C:\Program Files\Google\Chrome\Application\chrome.exe",
                r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
            ],
        ),
        (
            "msedge",
            &[
                r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
                r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            ],
        ),
    ];
    for (tag, paths) in known_paths {
        if aliases.iter().any(|a| a == tag || (a == "weixin" && *tag == "wechat")) {
            for &p in *paths {
                if Path::new(p).exists() {
                    shell_execute(p, None)?;
                    return verify_after_launch("os-known-path", format!("launched {p}"));
                }
            }
        }
    }

    // 5) Fallback: ShellExecuteW directly on App Paths / PATH executable name (e.g. `chrome`, `notepad`, `calc`).
    for cand in &aliases {
        if shell_execute(cand, None).is_ok() {
            return verify_after_launch("os-shell", format!("launched {cand}"));
        }
    }

    Err(format!("could not find or launch app '{trimmed}'"))
}

/// Open an HTTP/HTTPS URL directly in the specified browser (`chrome`, `edge`) or the system default browser (<15ms).
pub fn open_url(url: &str, browser: Option<&str>) -> Result<(&'static str, String), String> {
    let raw = url.trim();
    if raw.is_empty() {
        return Err("url cannot be empty".into());
    }
    let normalized = if raw.starts_with("http://") || raw.starts_with("https://") || raw.starts_with("ms-settings:") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };

    if let Some(b) = browser.map(str::trim).filter(|s| !s.is_empty()) {
        let lower = b.to_ascii_lowercase();
        let exe = match lower.as_str() {
            "chrome" | "google chrome" | "chome" | "谷歌" | "谷歌浏览器" => "chrome.exe",
            "edge" | "msedge" | "微软浏览器" => "msedge.exe",
            "firefox" | "火狐" => "firefox.exe",
            other => other,
        };
        if shell_execute(exe, Some(&normalized)).is_ok() {
            return Ok(("os-browser-url", format!("opened {normalized} in {exe}")));
        }
    }

    shell_execute(&normalized, None)?;
    Ok(("os-url", format!("opened {normalized}")))
}

/// Open an external `http(s)://` / `file:///` link or an existing local report file/folder via `ShellExecuteW`.
pub fn open_external(target: &str) -> Result<(), String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err("target cannot be empty".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("file:///") {
        return shell_execute(trimmed, None);
    }
    let p = Path::new(trimmed);
    if !p.exists() {
        return Err(format!("文件或目录不存在: {trimmed}"));
    }
    if p.is_dir() {
        return shell_execute(trimmed, None);
    }
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(ext.as_str(), "html" | "htm" | "md" | "txt" | "pdf" | "json" | "png" | "jpg") {
        return shell_execute(trimmed, None);
    }
    Err(format!("安全策略仅允许打开网页链接或文档文件: {trimmed}"))
}

/// Reveal an existing local file in Windows Explorer (`/select,<path>`).
pub fn reveal_in_explorer(path: &str) -> Result<(), String> {
    let trimmed = path.trim();
    let p = Path::new(trimmed);
    if !p.exists() {
        return Err(format!("文件不存在: {trimmed}"));
    }
    shell_execute("explorer.exe", Some(&format!("/select,\"{trimmed}\"")))
}

#[cfg(test)]
mod tests {
    use super::app_aliases;

    #[test]
    fn expands_weixin_exe_aliases_cleanly() {
        let a = app_aliases("Weixin.exe");
        assert!(a.contains(&"weixin".to_string()));
        assert!(a.contains(&"wechat".to_string()));
        assert!(a.contains(&"微信".to_string()));
    }
}
