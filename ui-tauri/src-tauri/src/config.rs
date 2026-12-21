//! Persistent Harness configuration and run history stored under `%APPDATA%\WinCUA\`.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use win_cua_core::{Action, Mode};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalPolicy {
    /// Prompt user before every action batch.
    Always,
    /// Prompt user only when actions match high-risk rules (destructive, hotkeys, send/pay/delete).
    HighRisk,
    /// Execute without prompting (still protected by Esc×2 and UIPI checks).
    Never,
}

impl Default for ApprovalPolicy {
    fn default() -> Self {
        Self::HighRisk
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelConfig {
    pub provider: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub temperature: f32,
    pub send_image: bool,
    pub max_steps: usize,
    #[serde(default = "default_true")]
    pub adaptive_steps: bool,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            provider: "openai".into(),
            base_url: "https://api.openai.com/v1".into(),
            api_key: String::new(),
            model: "gpt-4o-mini".into(),
            temperature: 0.1,
            send_image: true,
            max_steps: 30,
            adaptive_steps: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SafetyConfig {
    /// Explicit opt-in required to allow real mouse/keyboard Drive mode.
    pub allow_drive: bool,
    pub approval_policy: ApprovalPolicy,
    /// Process substrings that the agent is forbidden to target or act on.
    pub blocked_apps: Vec<String>,
    /// Keywords in target element names or typed/thought intent that elevate risk to High.
    pub high_risk_keywords: Vec<String>,
    /// Wait time between steps (ms) for target UI to settle.
    pub step_delay_ms: u64,
    /// Approval dialog timeout in seconds (defaults to Deny on timeout).
    pub approval_timeout_secs: u64,
}

impl Default for SafetyConfig {
    fn default() -> Self {
        Self {
            allow_drive: true,
            approval_policy: ApprovalPolicy::HighRisk,
            blocked_apps: vec![
                "1password".into(),
                "keepass".into(),
                "bitwarden".into(),
                "lastpass".into(),
            ],
            high_risk_keywords: vec![
                "delete".into(),
                "remove".into(),
                "erase".into(),
                "format".into(),
                "pay".into(),
                "purchase".into(),
                "checkout".into(),
                "send".into(),
                "submit".into(),
                "password".into(),
                "删除".into(),
                "清空".into(),
                "格式化".into(),
                "支付".into(),
                "付款".into(),
                "转账".into(),
                "发送".into(),
                "提交".into(),
                "密码".into(),
            ],
            step_delay_ms: 500,
            approval_timeout_secs: 120,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerceptionConfig {
    pub max_width: u32,
    pub include_uia: bool,
    pub include_ocr: bool,
    pub draw_som: bool,
    /// Scheme 5: Text-First 3-level Attention Entropy Compression (skips full-screen image
    /// tokens when spatial UIA/OCR skeleton is rich; escalates to high-res ROI on demand).
    #[serde(default = "default_true")]
    pub text_first_compression: bool,
    /// Per-app custom instructions (key: process name substring, value: prompt note).
    pub app_notes: HashMap<String, String>,
}

fn default_true() -> bool {
    true
}

impl Default for PerceptionConfig {
    fn default() -> Self {
        Self {
            max_width: 1280,
            include_uia: true,
            include_ocr: true,
            draw_som: true,
            text_first_compression: true,
            app_notes: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiConfig {
    /// Minimize the WinCUA main window while running Drive mode so it doesn't cover the target.
    pub auto_hide_on_drive: bool,
    /// Show the transparent click-through overlay pill automatically during agent runs.
    pub show_overlay_on_run: bool,
    pub default_mode: Mode,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            auto_hide_on_drive: true,
            show_overlay_on_run: true,
            default_mode: Mode::Drive,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HarnessConfig {
    #[serde(default)]
    pub model: ModelConfig,
    #[serde(default)]
    pub safety: SafetyConfig,
    #[serde(default)]
    pub perception: PerceptionConfig,
    #[serde(default)]
    pub ui: UiConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepRecord {
    pub step: usize,
    pub observe_ms: u64,
    pub llm_ms: u64,
    pub act_ms: u64,
    pub thought: String,
    pub reply: String,
    pub risk_level: String,
    pub risk_reason: String,
    pub approved: Option<bool>,
    #[serde(default)]
    pub compression_pct: Option<u8>,
    #[serde(default)]
    pub tier1_count: Option<usize>,
    pub actions: Vec<Action>,
    pub results: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: String,
    pub task: String,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub status: String, // "running" | "done" | "stopped" | "error"
    pub summary: String,
    #[serde(default)]
    pub final_answer: Option<String>,
    #[serde(default)]
    pub report_path: Option<String>,
    #[serde(default)]
    pub report_url: Option<String>,
    #[serde(default)]
    pub intent_plan: Option<serde_json::Value>,
    pub mode: Mode,
    pub provider: String,
    pub model: String,
    pub target: Option<String>,
    pub steps: Vec<StepRecord>,
}

fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let dir = base.join("WinCUA");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn history_path() -> PathBuf {
    data_dir().join("history.json")
}

pub fn telemetry_path() -> PathBuf {
    data_dir().join("telemetry.jsonl")
}

pub fn reports_dir() -> PathBuf {
    let dir = data_dir().join("reports");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn format_inline_md(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 32);
    let chars: Vec<char> = raw.chars().collect();
    let n = chars.len();
    let mut i = 0;

    while i < n {
        // Markdown link: [label](https://...)
        if chars[i] == '[' {
            if let Some(close_b) = (i + 1..n).find(|&k| chars[k] == ']') {
                if close_b + 1 < n && chars[close_b + 1] == '(' {
                    if let Some(close_p) = (close_b + 2..n).find(|&k| chars[k] == ')') {
                        let label: String = chars[i + 1..close_b].iter().collect();
                        let url: String = chars[close_b + 2..close_p].iter().collect();
                        let u_trim = url.trim();
                        if u_trim.starts_with("http://") || u_trim.starts_with("https://") {
                            out.push_str(&format!(
                                "<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">{}</a>",
                                escape_html(u_trim),
                                escape_html(&label)
                            ));
                            i = close_p + 1;
                            continue;
                        }
                    }
                }
            }
        }
        // Bold: **text**
        if i + 1 < n && chars[i] == '*' && chars[i + 1] == '*' {
            if let Some(end_b) = (i + 2..n.saturating_sub(1)).find(|&k| chars[k] == '*' && chars[k + 1] == '*') {
                let inner: String = chars[i + 2..end_b].iter().collect();
                out.push_str("<strong>");
                out.push_str(&escape_html(&inner));
                out.push_str("</strong>");
                i = end_b + 2;
                continue;
            }
        }
        // Inline code: `code`
        if chars[i] == '`' {
            if let Some(end_c) = (i + 1..n).find(|&k| chars[k] == '`') {
                let inner: String = chars[i + 1..end_c].iter().collect();
                out.push_str("<code>");
                out.push_str(&escape_html(&inner));
                out.push_str("</code>");
                i = end_c + 1;
                continue;
            }
        }
        // Bare URL: http:// or https://
        let rest: String = chars[i..n.min(i + 8)].iter().collect();
        if rest.starts_with("https://") || rest.starts_with("http://") {
            let mut end = i;
            while end < n
                && !chars[end].is_whitespace()
                && !matches!(chars[end], ')' | ']' | '>' | '"' | '\'' | '，' | '。' | '；' | '）')
            {
                end += 1;
            }
            let url: String = chars[i..end].iter().collect();
            let esc = escape_html(&url);
            out.push_str(&format!(
                "<a href=\"{esc}\" target=\"_blank\" rel=\"noopener noreferrer\">{esc}</a>"
            ));
            i = end;
            continue;
        }
        out.push_str(&escape_html(&chars[i].to_string()));
        i += 1;
    }
    out
}

pub fn render_markdown_to_html(md: &str) -> String {
    let mut html = String::with_capacity(md.len() * 2);
    let mut in_ul = false;

    for raw_line in md.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            if in_ul {
                html.push_str("</ul>\n");
                in_ul = false;
            }
            continue;
        }
        if line == "---" || line == "***" {
            if in_ul {
                html.push_str("</ul>\n");
                in_ul = false;
            }
            html.push_str("<hr/>\n");
            continue;
        }
        if let Some(h) = line.strip_prefix("### ") {
            if in_ul {
                html.push_str("</ul>\n");
                in_ul = false;
            }
            html.push_str(&format!("<h3>{}</h3>\n", format_inline_md(h)));
            continue;
        }
        if let Some(h) = line.strip_prefix("## ") {
            if in_ul {
                html.push_str("</ul>\n");
                in_ul = false;
            }
            html.push_str(&format!("<h2>{}</h2>\n", format_inline_md(h)));
            continue;
        }
        if let Some(h) = line.strip_prefix("# ") {
            if in_ul {
                html.push_str("</ul>\n");
                in_ul = false;
            }
            html.push_str(&format!("<h1>{}</h1>\n", format_inline_md(h)));
            continue;
        }
        if let Some(item) = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("• "))
        {
            if !in_ul {
                html.push_str("<ul>\n");
                in_ul = true;
            }
            html.push_str(&format!("<li>{}</li>\n", format_inline_md(item)));
            continue;
        }
        if in_ul {
            html.push_str("</ul>\n");
            in_ul = false;
        }
        html.push_str(&format!("<p>{}</p>\n", format_inline_md(line)));
    }
    if in_ul {
        html.push_str("</ul>\n");
    }
    html
}

/// Save a standalone `.md` + styled offline `.html` deliverable document under `%APPDATA%\WinCUA\reports\`.
/// Returns `(html_fs_path, file_url)`.
pub fn write_deliverable_report(
    run_id: &str,
    task: &str,
    intent_goal: Option<&str>,
    answer: &str,
    model: &str,
    steps_count: usize,
) -> Option<(String, String)> {
    if answer.trim().is_empty() {
        return None;
    }
    let dir = reports_dir();
    let safe_id: String = run_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let stem = if safe_id.is_empty() {
        "report".to_string()
    } else {
        format!("report_{safe_id}")
    };

    let md_path = dir.join(format!("{stem}.md"));
    let html_path = dir.join(format!("{stem}.html"));

    let mut md_doc = format!("# WinCUA 任务交付报告\n\n- **用户指令**：{task}\n");
    if let Some(g) = intent_goal.filter(|s| !s.trim().is_empty()) {
        md_doc.push_str(&format!("- **拆解目标**：{g}\n"));
    }
    md_doc.push_str(&format!("- **模型 / 步数**：{model} / {steps_count} 步\n\n---\n\n{answer}\n"));
    let _ = fs::write(&md_path, &md_doc);

    let body_html = render_markdown_to_html(answer);
    let goal_meta = intent_goal
        .filter(|s| !s.trim().is_empty())
        .map(|g| format!("<div class=\"meta-row\"><span>拆解目标</span><strong>{}</strong></div>", escape_html(g)))
        .unwrap_or_default();

    let html_doc = format!(
        r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>WinCUA 交付报告 - {title}</title>
<style>
  :root {{
    color-scheme: light dark;
    --bg: #f5f7fa; --card: #ffffff; --fg: #1b1f24; --muted: #57606a;
    --border: #d8dee4; --accent: #0f6cbd; --code-bg: #f0f3f6;
  }}
  @media (prefers-color-scheme: dark) {{
    :root {{
      --bg: #141414; --card: #1f1f1f; --fg: #f3f3f3; --muted: #a6a6a6;
      --border: #333333; --accent: #479ef5; --code-bg: #292929;
    }}
  }}
  body {{
    margin: 0; padding: 32px 20px; background: var(--bg); color: var(--fg);
    font-family: "Segoe UI Variable", "Segoe UI", "Microsoft YaHei UI", sans-serif;
    line-height: 1.7;
  }}
  .wrap {{
    max-width: 860px; margin: 0 auto; background: var(--card);
    border: 1px solid var(--border); border-radius: 12px; padding: 28px 32px;
    box-shadow: 0 4px 18px rgba(0,0,0,0.08);
  }}
  .badge {{
    display: inline-block; font-size: 12px; font-weight: 600;
    color: var(--accent); background: rgba(15,108,189,0.12);
    padding: 3px 10px; border-radius: 999px; margin-bottom: 10px;
  }}
  h1.doc-title {{ margin: 0 0 14px; font-size: 22px; line-height: 1.35; }}
  .meta {{
    display: flex; flex-direction: column; gap: 6px; padding: 12px 14px;
    border-radius: 8px; background: var(--code-bg); margin-bottom: 22px; font-size: 13px;
  }}
  .meta-row {{ display: flex; gap: 10px; flex-wrap: wrap; }}
  .meta-row span {{ color: var(--muted); min-width: 68px; }}
  .content h1, .content h2, .content h3 {{ margin: 18px 0 8px; line-height: 1.4; }}
  .content h2 {{ font-size: 18px; border-bottom: 1px solid var(--border); padding-bottom: 4px; }}
  .content h3 {{ font-size: 15.5px; }}
  .content p {{ margin: 8px 0; }}
  .content ul {{ padding-left: 22px; margin: 8px 0; }}
  .content li {{ margin: 5px 0; }}
  .content a {{ color: var(--accent); text-decoration: none; word-break: break-all; }}
  .content a:hover {{ text-decoration: underline; }}
  .content code {{
    background: var(--code-bg); padding: 2px 6px; border-radius: 4px;
    font-family: Consolas, monospace; font-size: 12.5px;
  }}
  .footer {{
    margin-top: 26px; padding-top: 12px; border-top: 1px solid var(--border);
    font-size: 12px; color: var(--muted); display: flex; justify-content: space-between; flex-wrap: wrap; gap: 8px;
  }}
</style>
</head>
<body>
  <div class="wrap">
    <div class="badge">WinCUA v2 任务交付文档</div>
    <h1 class="doc-title">{title}</h1>
    <div class="meta">
      {goal_meta}
      <div class="meta-row"><span>模型 / 步数</span><strong>{model_esc} · {steps_count} 步</strong></div>
      <div class="meta-row"><span>Markdown 源文件</span><code>{md_esc}</code></div>
    </div>
    <article class="content">
      {body_html}
    </article>
    <div class="footer">
      <span>由 WinCUA 自动归档于本地报告目录</span>
      <span>Run ID: {id_esc}</span>
    </div>
  </div>
</body>
</html>"#,
        title = escape_html(task),
        goal_meta = goal_meta,
        model_esc = escape_html(model),
        steps_count = steps_count,
        md_esc = escape_html(&md_path.display().to_string()),
        body_html = body_html,
        id_esc = escape_html(run_id),
    );

    if fs::write(&html_path, html_doc).is_ok() {
        let fs_path = html_path.to_string_lossy().into_owned();
        let file_url = format!("file:///{}", fs_path.replace('\\', "/"));
        Some((fs_path, file_url))
    } else {
        None
    }
}

pub fn append_telemetry(entry: &serde_json::Value) {
    use std::io::Write;
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(telemetry_path())
    {
        if let Ok(line) = serde_json::to_string(entry) {
            let _ = writeln!(f, "{line}");
        }
    }
}

pub fn load_config() -> HarnessConfig {
    let path = config_path();
    fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<HarnessConfig>(&s).ok())
        .unwrap_or_default()
}

pub fn save_config(cfg: &HarnessConfig) -> Result<(), String> {
    let path = config_path();
    let json = serde_json::to_string_pretty(cfg).map_err(|e| format!("serialize config: {e}"))?;
    fs::write(&path, json).map_err(|e| format!("write {}: {e}", path.display()))
}

pub fn load_history() -> Vec<RunRecord> {
    let path = history_path();
    fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<RunRecord>>(&s).ok())
        .unwrap_or_default()
}

pub fn append_run(run: RunRecord) {
    let mut list = load_history();
    list.insert(0, run);
    list.truncate(30);
    if let Ok(json) = serde_json::to_string_pretty(&list) {
        let _ = fs::write(history_path(), json);
    }
}

pub fn clear_history() -> Result<(), String> {
    let path = history_path();
    if path.exists() {
        fs::remove_file(&path).map_err(|e| format!("remove history: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_markdown_links_and_headings_to_html() {
        let html = render_markdown_to_html(
            "## 最新动态\n- **MiniMax** 官网：[MiniMax](https://www.minimax.io/)\n- 参考：https://www.minimax.cn/",
        );
        assert!(html.contains("<h2>最新动态</h2>"));
        assert!(html.contains("<strong>MiniMax</strong>"));
        assert!(html.contains("<a href=\"https://www.minimax.io/\" target=\"_blank\""));
        assert!(html.contains("<a href=\"https://www.minimax.cn/\" target=\"_blank\""));
    }
}
