//! L1 Fast Web Research Tools (`web_search` and `web_fetch`) — 1–2s pure HTTP/text retrieval
//! with SSRF protection, HTML stripping, and zero screenshot/browser overhead.

use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FetchedPage {
    pub url: String,
    pub title: String,
    pub text: String,
    pub elapsed_ms: u64,
}

static WEB_CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();

fn web_client() -> Result<&'static reqwest::blocking::Client, String> {
    if let Some(c) = WEB_CLIENT.get() {
        return Ok(c);
    }
    let c = reqwest::blocking::Client::builder()
        .http1_only()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::limited(5))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .build()
        .map_err(|e| format!("web client init: {e}"))?;
    let _ = WEB_CLIENT.set(c);
    Ok(WEB_CLIENT.get().unwrap())
}

fn url_encode(q: &str) -> String {
    let mut out = String::with_capacity(q.len() * 2);
    for b in q.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn decode_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
}

fn strip_cdata(s: &str) -> &str {
    let t = s.trim();
    t.strip_prefix("<![CDATA[")
        .and_then(|r| r.strip_suffix("]]>"))
        .unwrap_or(t)
}

fn extract_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let start_idx = xml.find(&open)?;
    let after_open = &xml[start_idx + open.len()..];
    let gt = after_open.find('>')?;
    let inner = &after_open[gt + 1..];
    let end = inner.find(&close)?;
    Some(&inner[..end])
}

/// Remove `<script>`, `<style>`, `<noscript>`, `<svg>`, HTML comments, and tags cleanly.
pub fn html_to_text(html: &str, max_chars: usize) -> String {
    let mut cleaned = html.to_string();
    for tag in ["script", "style", "noscript", "svg", "nav", "footer"] {
        loop {
            let lower = cleaned.to_ascii_lowercase();
            let open_pat = format!("<{tag}");
            let close_pat = format!("</{tag}>");
            let Some(s) = lower.find(&open_pat) else {
                break;
            };
            let Some(e_rel) = lower[s..].find(&close_pat) else {
                cleaned.truncate(s);
                break;
            };
            cleaned.replace_range(s..s + e_rel + close_pat.len(), " ");
        }
    }

    let mut out = String::with_capacity(cleaned.len().min(max_chars * 2));
    let mut in_tag = false;
    let mut last_ws = true;
    for ch in cleaned.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !last_ws {
                    out.push(' ');
                    last_ws = true;
                }
            }
            '>' => {
                in_tag = false;
            }
            c if !in_tag => {
                if c.is_whitespace() {
                    if !last_ws {
                        out.push(' ');
                        last_ws = true;
                    }
                } else {
                    out.push(c);
                    last_ws = false;
                }
            }
            _ => {}
        }
        if out.chars().count() >= max_chars {
            break;
        }
    }
    decode_entities(out.trim())
}

fn is_ssrf_blocked(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return true;
    }
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .unwrap_or("");
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    host.is_empty()
        || host == "localhost"
        || host.starts_with("127.")
        || host.starts_with("10.")
        || host.starts_with("192.168.")
        || host.starts_with("169.254.")
        || host.starts_with("0.")
        || host == "[::1]"
        || host.ends_with(".local")
}

/// Fast L1 web search via Bing RSS (clean XML, zero browser overhead) with Bing HTML fallback.
pub fn web_search(query: &str, max_results: usize) -> Result<Vec<SearchHit>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Err("搜索词不能为空".into());
    }
    let limit = max_results.clamp(1, 10);
    let client = web_client()?;

    // 1) Bing RSS feed: clean structured <item> entries with title, link, description.
    // Match market/language to the query so English queries (e.g. "Step 5 Artificial Analysis score")
    // return global benchmark pages instead of Chinese-only generic results.
    let (lang, mkt) = if q.is_ascii() {
        ("en-US", "en-US")
    } else {
        ("zh-Hans", "zh-CN")
    };
    let rss_url = format!(
        "https://www.bing.com/search?q={}&format=rss&setlang={lang}&mkt={mkt}",
        url_encode(q)
    );
    if let Ok(resp) = client.get(&rss_url).send() {
        if resp.status().is_success() {
            if let Ok(xml) = resp.text() {
                let mut hits = Vec::new();
                let mut rest = xml.as_str();
                while let Some(pos) = rest.find("<item>") {
                    let after = &rest[pos + 6..];
                    let Some(end) = after.find("</item>") else {
                        break;
                    };
                    let item = &after[..end];
                    rest = &after[end + 7..];

                    let title = extract_tag(item, "title")
                        .map(|s| decode_entities(strip_cdata(s)))
                        .unwrap_or_default();
                    let url = extract_tag(item, "link")
                        .map(|s| decode_entities(strip_cdata(s)))
                        .unwrap_or_default();
                    let snippet = extract_tag(item, "description")
                        .map(|s| html_to_text(strip_cdata(s), 400))
                        .unwrap_or_default();

                    if !title.is_empty() && !url.is_empty() {
                        hits.push(SearchHit { title, url, snippet });
                        if hits.len() >= limit {
                            break;
                        }
                    }
                }
                if !hits.is_empty() {
                    return Ok(hits);
                }
            }
        }
    }

    // 2) Fallback: Bing standard HTML search page text extraction.
    let html_url = format!("https://www.bing.com/search?q={}&setlang=zh-Hans", url_encode(q));
    let resp = client
        .get(&html_url)
        .send()
        .map_err(|e| format!("网页搜索请求失败: {e}"))?;
    let body = resp.text().map_err(|e| format!("读取搜索结果失败: {e}"))?;
    let plain = html_to_text(&body, 3500);
    if plain.is_empty() {
        return Err("未能从搜索引擎提取到有效文本".into());
    }
    Ok(vec![SearchHit {
        title: format!("Bing 搜索结果: {q}"),
        url: html_url,
        snippet: plain,
    }])
}

/// SSRF-protected fast web page fetcher returning stripped readable text.
pub fn web_fetch(url: &str, max_chars: usize) -> Result<FetchedPage, String> {
    let t0 = std::time::Instant::now();
    if is_ssrf_blocked(url) {
        return Err(format!("安全策略拒绝抓取内网或非法协议 URL: {url}"));
    }
    let client = web_client()?;
    let resp = client
        .get(url)
        .send()
        .map_err(|e| format!("抓取网页失败 ({url}): {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("网页返回 HTTP {} ({url})", status.as_u16()));
    }
    let body = resp.text().map_err(|e| format!("读取网页内容失败: {e}"))?;
    // Cap raw HTML processing to 512KB
    let slice: String = body.chars().take(512 * 1024).collect();
    let title = extract_tag(&slice, "title")
        .map(|s| html_to_text(s, 160))
        .unwrap_or_default();
    let text = html_to_text(&slice, max_chars.clamp(500, 8000));
    Ok(FetchedPage {
        url: url.to_string(),
        title,
        text,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    })
}
