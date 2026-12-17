//! Zero-LLM Local Instant Fast-Path Router (<1ms matching, <25ms total execution).
//!
//! Inspired by Freefall's `instant.py`: deterministic routine desktop tasks (launching apps,
//! opening URLs, web search in Chrome/Edge, switching windows, basic hotkeys/scroll) skip
//! slow multi-step LLM visual loops completely while preserving Dry-run & safety telemetry.

use crate::types::Action;

#[derive(Debug, Clone)]
pub struct InstantPlan {
    pub label: String,
    pub actions: Vec<Action>,
}

fn strip_polite_prefix(s: &str) -> &str {
    let mut cur = s.trim();
    for prefix in [
        "请帮我",
        "麻烦帮我",
        "帮我一下",
        "帮我",
        "请你",
        "请",
        "麻烦",
        "please ",
        "help me ",
    ] {
        if let Some(rest) = cur.strip_prefix(prefix) {
            cur = rest.trim();
        }
    }
    cur.trim_end_matches(|c| matches!(c, '。' | '！' | '!' | '.' | '?' | '？'))
        .trim()
}

fn url_encode_query(q: &str) -> String {
    let mut out = String::with_capacity(q.len() * 2);
    for b in q.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn detect_browser(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("chrome") || lower.contains("chome") || lower.contains("谷歌") {
        Some("chrome".into())
    } else if lower.contains("edge") || lower.contains("微软浏览器") {
        Some("edge".into())
    } else {
        None
    }
}

fn looks_like_domain_or_url(s: &str) -> bool {
    let t = s.trim();
    if t.starts_with("http://") || t.starts_with("https://") {
        return true;
    }
    !t.contains(' ')
        && (t.ends_with(".com")
            || t.ends_with(".cn")
            || t.ends_with(".ai")
            || t.ends_with(".org")
            || t.ends_with(".io")
            || t.ends_with(".dev")
            || t.ends_with(".net")
            || t.contains(".com/")
            || t.contains(".ai/")
            || t.contains(".org/"))
}

/// Phrases indicating compound intent, multi-step workflow, or information extraction/summarization.
/// Any task containing these MUST NOT be intercepted by the 0-LLM instant fast-path and must
/// instead go through the Intent Decomposer + Output Contract pipeline.
const NON_INSTANT_MARKERS: &[&str] = &[
    "并且",
    "并",
    "然后",
    "接着",
    "之后",
    "再",
    "告诉",
    "总结",
    "汇总",
    "归纳",
    "分析",
    "介绍",
    "说明",
    "解释",
    "看看",
    "查看",
    "读一下",
    "读一下",
    "发了什么",
    "写了什么",
    "有什么",
    "是什么",
    "怎么样",
    "最新",
    "回复",
    "发消息",
    "发送",
    "输入",
    "点击",
    "下载",
    "保存",
    "帮我写",
    " and ",
    " then ",
    "tell me",
    "summarize",
    "summary",
    "what ",
    "explain",
];

fn has_compound_or_info_intent(clean: &str, lower: &str) -> bool {
    NON_INSTANT_MARKERS
        .iter()
        .any(|m| clean.contains(m) || lower.contains(m))
}

/// Attempt to resolve a **strictly single-intent, action-only** request into an instant
/// deterministic plan (0 LLM calls). Compound tasks or tasks expecting a textual summary
/// ("...并告诉我...", "...总结...") ALWAYS return `None` so they enter the Intent Decomposer.
pub fn match_instant(task: &str) -> Option<InstantPlan> {
    let clean = strip_polite_prefix(task);
    if clean.is_empty() || clean.chars().count() > 60 {
        return None;
    }
    let lower = clean.to_ascii_lowercase();

    // Strict guard: never hijack multi-intent or read-and-summarize instructions!
    if has_compound_or_info_intent(clean, &lower) {
        return None;
    }

    // 1) Pure action-only browser search: ONLY when user explicitly says "打开浏览器搜索 X" / "在chrome搜索 X"
    //    with a short clean query and NO follow-up intent.
    for marker in ["搜索", "search "] {
        if let Some(pos) = lower.find(marker) {
            let before = clean[..pos].trim();
            let query = clean[pos + marker.len()..].trim();
            if query.is_empty() || query.chars().count() > 28 {
                continue;
            }
            let is_explicit_browser = before.contains("浏览器")
                || before.to_ascii_lowercase().contains("chrome")
                || before.to_ascii_lowercase().contains("chome")
                || before.to_ascii_lowercase().contains("edge")
                || before.contains("谷歌")
                || before.contains("百度");
            if is_explicit_browser {
                let browser = detect_browser(before);
                let engine_url = if before.contains("百度") {
                    format!("https://www.baidu.com/s?wd={}", url_encode_query(query))
                } else if before.to_ascii_lowercase().contains("google") || before.contains("谷歌") {
                    format!("https://www.google.com/search?q={}", url_encode_query(query))
                } else {
                    format!("https://www.bing.com/search?q={}", url_encode_query(query))
                };
                return Some(InstantPlan {
                    label: format!("快速通道：打开浏览器搜索「{query}」"),
                    actions: vec![Action::OpenUrl {
                        url: engine_url,
                        browser,
                    }],
                });
            }
        }
    }

    // 2) Direct open single URL or app: "打开微信", "启动记事本", "打开 https://github.com", "切换到微信"
    for prefix in ["打开", "启动", "运行", "切换到", "切换", "open ", "launch ", "switch to "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let target = clean[clean.len() - rest.len()..].trim();
            if target.is_empty() || target.chars().count() > 40 {
                continue;
            }
            if looks_like_domain_or_url(target) {
                return Some(InstantPlan {
                    label: format!("快速通道：打开网址 {target}"),
                    actions: vec![Action::OpenUrl {
                        url: target.to_string(),
                        browser: None,
                    }],
                });
            }
            if prefix.starts_with("切换") || prefix.starts_with("switch") {
                return Some(InstantPlan {
                    label: format!("快速通道：聚焦窗口「{target}」"),
                    actions: vec![Action::FocusWindow {
                        target: target.to_string(),
                    }],
                });
            }
            return Some(InstantPlan {
                label: format!("快速通道：启动应用「{target}」"),
                actions: vec![Action::OpenApp {
                    name: target.to_string(),
                }],
            });
        }
    }

    // 3) Direct hotkey press: "按 ctrl+c", "按下 enter", "press alt+tab"
    for prefix in ["按下", "按一下", "按 ", "press "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let keys = rest.trim();
            if !keys.is_empty() && !keys.contains(' ') {
                return Some(InstantPlan {
                    label: format!("快速通道：发送热键 `{keys}`"),
                    actions: vec![Action::Press { keys: keys.to_string() }],
                });
            }
        }
    }

    None
}
