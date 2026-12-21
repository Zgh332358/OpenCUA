//! Line-by-line streaming command DSL & StreamGuard (inspired by Freefall's `commands.py` + `stream_guard.py`).
//!
//! Instead of waiting for an entire fragile JSON blob to finish streaming, the LLM emits one concise
//! command per line and each complete line is executed immediately while the model keeps writing:
//!
//! ```text
//! thought "Open Xiaohongshu and inspect the search bar"
//! open_url "https://www.xiaohongshu.com/explore" "chrome"
//! wait 2000
//! observe
//! ```
//!
//! For final answers, `done` captures either a quoted string (with `\n` escapes) or raw multi-line
//! Markdown following the `done` line — completely eliminating JSON escaping & truncation failures.

use std::collections::BTreeMap;

use crate::types::{Action, MouseButton};

#[derive(Debug, Clone)]
pub enum ParsedLine {
    Thought(String),
    Plan(Vec<String>),
    Check(usize),
    Note(String),
    Action(Action),
    Done(String),
}

/// Deduplicates, reorders, and validates streamed deltas across reconnects/retries
/// so no command line is ever executed twice or mixed across diverging retry plans.
#[derive(Debug, Default)]
pub struct StreamGuard {
    pub emitted_text: String,
    pub attempt: u32,
    got: String,
    pending: BTreeMap<usize, String>,
    pub repeats: usize,
    pub reordered: usize,
    pub restarts: usize,
    pub diverged: Option<String>,
}

const MAX_PENDING_CHUNKS: usize = 256;

impl StreamGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a plain sequential SSE text delta.
    pub fn feed_plain(&mut self, chunk: &str) -> String {
        if self.diverged.is_some() || chunk.is_empty() {
            return String::new();
        }
        self.got.push_str(chunk);
        self.emit_new()
    }

    /// Feed an offset-tagged delta (supports duplicate drop, out-of-order reassembly, and retry divergence check).
    pub fn feed_indexed(&mut self, attempt: u32, offset: usize, chunk: &str) -> String {
        if self.diverged.is_some() || chunk.is_empty() {
            return String::new();
        }
        if attempt < self.attempt {
            self.repeats += 1;
            return String::new();
        }
        if attempt > self.attempt {
            self.attempt = attempt;
            self.restarts += 1;
            self.got.clear();
            self.pending.clear();
        }

        let have = self.got.len();
        let end = offset + chunk.len();
        if end <= have {
            if &self.got[offset..end] != chunk {
                self.diverged = Some("replayed chunk disagreed with earlier text".into());
                return String::new();
            }
            self.repeats += 1;
            return String::new();
        }
        if offset > have {
            if let Some(prev) = self.pending.get(&offset) {
                if prev != chunk {
                    self.diverged = Some("conflicting out-of-order chunk".into());
                    return String::new();
                }
                self.repeats += 1;
                return String::new();
            }
            if self.pending.len() >= MAX_PENDING_CHUNKS {
                self.diverged = Some("too many out-of-order chunks".into());
                return String::new();
            }
            self.pending.insert(offset, chunk.to_string());
            self.reordered += 1;
            return String::new();
        }

        let overlap = have - offset;
        if &self.got[offset..] != &chunk[..overlap] {
            self.diverged = Some("overlapping chunk disagreed with earlier text".into());
            return String::new();
        }
        self.got.push_str(&chunk[overlap..]);
        self.drain_pending();
        self.emit_new()
    }

    fn drain_pending(&mut self) {
        loop {
            let have = self.got.len();
            let next_key = self.pending.keys().next().copied();
            let Some(off) = next_key else {
                break;
            };
            if off > have {
                break;
            }
            let s = self.pending.remove(&off).unwrap();
            let end = off + s.len();
            if end <= have {
                if &self.got[off..end] != s {
                    self.diverged = Some("pending chunk disagreed with earlier text".into());
                    return;
                }
                continue;
            }
            let overlap = have - off;
            if &self.got[off..] != &s[..overlap] {
                self.diverged = Some("pending overlap disagreed with earlier text".into());
                return;
            }
            self.got.push_str(&s[overlap..]);
        }
    }

    fn emit_new(&mut self) -> String {
        if self.diverged.is_some() {
            return String::new();
        }
        let already = self.emitted_text.len();
        if self.got.len() <= already {
            if !self.emitted_text.starts_with(&self.got) {
                self.diverged = Some("retried plan diverged from already-executed lines".into());
            }
            return String::new();
        }
        if !self.got.starts_with(&self.emitted_text) {
            self.diverged = Some("retried plan diverged from already-executed lines".into());
            return String::new();
        }
        let delta = self.got[already..].to_string();
        self.emitted_text.push_str(&delta);
        delta
    }
}

/// Strip Unicode `Cf` format/zero-width characters (e.g. `\u{200B}`, `\u{FEFF}`, bidi marks)
/// so hidden characters cannot evade safety keyword checks (`"Se\u{200B}nd"` -> `"Send"`).
pub fn sanitize_invisible(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            !matches!(
                c,
                '\u{00AD}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2060}'..='\u{206F}'
                    | '\u{FEFF}'
            )
        })
        .collect()
}

/// Tokenize a single command line supporting double/single quotes and `\n` / `\t` / `\"` / `\\` escapes.
fn tokenize_line(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_quote: Option<char> = None;
    let mut escape = false;
    let mut had_token = false;

    for ch in line.chars() {
        if let Some(q) = in_quote {
            if escape {
                match ch {
                    'n' => cur.push('\n'),
                    'r' => cur.push('\r'),
                    't' => cur.push('\t'),
                    '\\' => cur.push('\\'),
                    '"' => cur.push('"'),
                    '\'' => cur.push('\''),
                    other => {
                        cur.push('\\');
                        cur.push(other);
                    }
                }
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == q {
                in_quote = None;
            } else {
                cur.push(ch);
            }
            continue;
        }

        if ch == '"' || ch == '\'' {
            in_quote = Some(ch);
            had_token = true;
        } else if ch.is_whitespace() {
            if had_token || !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
                had_token = false;
            }
        } else {
            cur.push(ch);
            had_token = true;
        }
    }
    if had_token || !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn parse_element_id(tok: &str) -> Option<usize> {
    tok.trim().strip_prefix('#')?.parse::<usize>().ok()
}

fn unquote_rest(rest: &str) -> String {
    let t = rest.trim();
    if t.len() >= 2 && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\''))) {
        let toks = tokenize_line(t);
        if toks.len() == 1 {
            return toks.into_iter().next().unwrap_or_default();
        }
    }
    t.replace("\\n", "\n")
}

/// Detect whether raw model output contains unparsed XML/DSML tool-call markup
/// (so plain-Markdown fallbacks NEVER mistake a broken tool call for a finished `done` report).
pub fn contains_unparsed_tool_markup(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    lower.contains("<tool_call")
        || lower.contains("<action>")
        || lower.contains("<function_call")
        || lower.contains("<invoke")
        || lower.contains("dsml｜")
        || lower.contains("dsml|")
        || lower.contains("｜dsml")
        || lower.contains("|dsml")
        || lower.contains("<｜tool")
        || lower.contains("<|tool")
}

/// Strip DeepSeek/Step DSML wrappers (`<｜DSML｜...>` / `<｜｜DSML｜｜ ...>` / `<|DSML|...>`)
/// and unwrap inline `invoke name="inspect 180 190 760 300..."` commands directly back into DSL lines.
fn unwrap_dsml_line(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if !lower.contains("dsml") {
        return raw.to_string();
    }
    // Pure container tags like `<｜｜DSML｜｜ calls>`, `</｜｜DSML｜｜ invoke>`, `</｜｜DSML｜｜ calls>`
    if let Some(inv_pos) = lower.find("invoke") {
        let after_invoke = &raw[inv_pos + "invoke".len()..];
        let after_lower = after_invoke.to_ascii_lowercase();
        if let Some(name_pos) = after_lower.find("name=") {
            let mut rest = after_invoke[name_pos + "name=".len()..].trim_start();
            let quote = rest.chars().next().filter(|&c| c == '"' || c == '\'');
            if let Some(q) = quote {
                rest = &rest[q.len_utf8()..];
            }
            // Extract command payload up to closing quote, `>`, or next `<` (handles malformed missing quote!)
            let end = rest
                .find(|c: char| Some(c) == quote || c == '<' || c == '>')
                .unwrap_or(rest.len());
            let cmd_head = rest[..end].trim();
            // Check if there are trailing args between `>` and closing `</...DSML...>`
            let trailing = if let Some(gt) = rest[end..].find('>') {
                let tail = &rest[end + gt + 1..];
                let t_end = tail.find('<').unwrap_or(tail.len());
                tail[..t_end].trim()
            } else {
                ""
            };
            if !cmd_head.is_empty() && !trailing.is_empty() {
                return format!("{cmd_head} {trailing}");
            }
            return cmd_head.to_string();
        }
        // Closing `</...DSML... invoke>`
        return String::new();
    }
    // Any other pure DSML tag line (`calls`, `/calls`, `parameter`, `/parameter`)
    if raw.trim().starts_with('<') && raw.trim().ends_with('>') {
        return String::new();
    }
    raw.to_string()
}

/// Strip Markdown list/bullet prefixes (`1. `, `- `, `* `, `` ` ``), DSML wrappers, and normalize curly quotes.
fn sanitize_dsl_line(raw: &str) -> String {
    let unwrapped = unwrap_dsml_line(raw);
    let mut s = unwrapped
        .trim()
        .replace(['\u{201C}', '\u{201D}', '\u{201E}'], "\"")
        .replace(['\u{2018}', '\u{2019}'], "'");
    // Strip leading bullets or backticks
    loop {
        let trimmed = s.trim_start();
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("• "))
            .or_else(|| trimmed.strip_prefix("> "))
        {
            s = rest.to_string();
            continue;
        }
        // Strip leading numbered list prefix like `1. ` or `2) `
        let bytes = trimmed.as_bytes();
        let mut digits = 0usize;
        while digits < bytes.len() && bytes[digits].is_ascii_digit() {
            digits += 1;
        }
        if digits > 0 && digits + 1 < bytes.len() && (bytes[digits] == b'.' || bytes[digits] == b')') && bytes[digits + 1] == b' ' {
            s = trimmed[digits + 2..].to_string();
            continue;
        }
        break;
    }
    let s = s.trim().trim_matches('`').trim().to_string();
    s
}

/// Parse one complete DSL command line into `ParsedLine`.
/// Returns `Ok(None)` for blank lines, comments, or markdown fence markers.
pub fn parse_command_line(raw_line: &str) -> Result<Option<ParsedLine>, String> {
    let raw_trimmed = raw_line.trim();
    if raw_trimmed.is_empty() || raw_trimmed.starts_with("```") || raw_trimmed.starts_with("//") {
        return Ok(None);
    }
    let cleaned = sanitize_dsl_line(raw_trimmed);
    let trimmed = cleaned.as_str();
    if trimmed.is_empty() || trimmed.starts_with("```") || trimmed.starts_with("//") {
        return Ok(None);
    }

    // Split verb and remainder
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let verb_raw = parts.next().unwrap_or("");
    let verb = verb_raw.to_ascii_lowercase();
    let rest = parts.next().unwrap_or("").trim();

    if verb == "thought" || verb == "think" {
        return Ok(Some(ParsedLine::Thought(unquote_rest(rest))));
    }
    if verb == "plan" || verb == "checklist" {
        let raw_items = unquote_rest(rest);
        let items: Vec<String> = if raw_items.contains('|') {
            raw_items
                .split('|')
                .map(|s| s.trim().trim_matches('"').trim_matches('\'').trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        } else if raw_items.contains('；') || raw_items.contains(';') {
            raw_items
                .split(['；', ';'])
                .map(|s| s.trim().trim_matches('"').trim_matches('\'').trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        } else {
            let toks = tokenize_line(trimmed);
            if toks.len() > 2 {
                toks[1..].to_vec()
            } else if !raw_items.is_empty() {
                vec![raw_items]
            } else {
                Vec::new()
            }
        };
        if items.is_empty() {
            return Err("plan requires at least one milestone".into());
        }
        return Ok(Some(ParsedLine::Plan(items)));
    }
    if verb == "check" || verb == "check_item" {
        let first = rest.split_whitespace().next().unwrap_or("");
        let clean = first.trim_start_matches('#').trim_end_matches(['.', ')', ',']);
        let id = clean.parse::<usize>().map_err(|_| "check requires 1-based item id")?;
        return Ok(Some(ParsedLine::Check(id)));
    }
    if verb == "note" || verb == "memo" || verb == "record" {
        let body = unquote_rest(rest);
        if body.is_empty() {
            return Err("note requires text".into());
        }
        return Ok(Some(ParsedLine::Note(body)));
    }
    if verb == "done" || verb == "answer" {
        return Ok(Some(ParsedLine::Done(unquote_rest(rest))));
    }

    let toks = tokenize_line(trimmed);
    if toks.is_empty() {
        return Ok(None);
    }

    match verb.as_str() {
        "open_url" | "openurl" => {
            let url = toks.get(1).ok_or("open_url missing url")?.clone();
            let browser = toks.get(2).cloned().filter(|s| !s.is_empty());
            Ok(Some(ParsedLine::Action(Action::OpenUrl { url, browser })))
        }
        "open_app" | "openapp" | "open" => {
            let name = if toks.len() >= 2 {
                toks[1..].join(" ")
            } else {
                return Err("open_app missing app name".into());
            };
            if name.starts_with("http://") || name.starts_with("https://") {
                Ok(Some(ParsedLine::Action(Action::OpenUrl {
                    url: name,
                    browser: None,
                })))
            } else {
                Ok(Some(ParsedLine::Action(Action::OpenApp { name })))
            }
        }
        "focus" | "focus_window" | "el_focus" | "element_focus" => {
            let arg = toks.get(1).ok_or("focus missing target")?;
            if let Some(id) = parse_element_id(arg) {
                Ok(Some(ParsedLine::Action(Action::ElementFocus { id })))
            } else {
                Ok(Some(ParsedLine::Action(Action::FocusWindow {
                    target: toks[1..].join(" "),
                })))
            }
        }
        "web_search" | "search" => {
            let query = if toks.len() >= 2 {
                toks[1..].join(" ")
            } else {
                return Err("web_search missing query".into());
            };
            Ok(Some(ParsedLine::Action(Action::WebSearch { query })))
        }
        "web_fetch" | "fetch" => {
            let url = toks.get(1).ok_or("web_fetch missing url")?.clone();
            Ok(Some(ParsedLine::Action(Action::WebFetch { url })))
        }
        "run_cli" | "cli" => {
            let command = if toks.len() == 2 {
                toks[1].clone()
            } else if !rest.is_empty() {
                unquote_rest(rest)
            } else {
                return Err("run_cli missing command".into());
            };
            Ok(Some(ParsedLine::Action(Action::RunCli { command })))
        }
        "observe" | "observe_screen" => {
            if toks.len() >= 5 {
                let x = toks[1].parse::<i32>().map_err(|_| "observe x")?;
                let y = toks[2].parse::<i32>().map_err(|_| "observe y")?;
                let w = toks[3].parse::<i32>().map_err(|_| "observe w")?;
                let h = toks[4].parse::<i32>().map_err(|_| "observe h")?;
                Ok(Some(ParsedLine::Action(Action::ObserveScreen {
                    roi: Some([x, y, w, h]),
                })))
            } else {
                Ok(Some(ParsedLine::Action(Action::ObserveScreen { roi: None })))
            }
        }
        "inspect" | "inspect_region" => {
            if toks.len() < 5 {
                return Err("inspect requires X Y W H".into());
            }
            let x = toks[1].parse::<i32>().map_err(|_| "inspect x")?;
            let y = toks[2].parse::<i32>().map_err(|_| "inspect y")?;
            let w = toks[3].parse::<i32>().map_err(|_| "inspect w")?;
            let h = toks[4].parse::<i32>().map_err(|_| "inspect h")?;
            Ok(Some(ParsedLine::Action(Action::InspectRegion { x, y, w, h })))
        }
        "click" | "double" => {
            if toks.len() < 3 {
                return Err("click requires X Y".into());
            }
            let x = toks[1].parse::<f64>().map_err(|_| "click x")?;
            let y = toks[2].parse::<f64>().map_err(|_| "click y")?;
            let mut button = MouseButton::Left;
            let mut double = verb == "double";
            for opt in toks.iter().skip(3) {
                match opt.to_ascii_lowercase().as_str() {
                    "left" => button = MouseButton::Left,
                    "right" => button = MouseButton::Right,
                    "middle" => button = MouseButton::Middle,
                    "double" | "x2" => double = true,
                    _ => {}
                }
            }
            Ok(Some(ParsedLine::Action(Action::Click { x, y, button, double })))
        }
        "move" => {
            if toks.len() < 3 {
                return Err("move requires X Y".into());
            }
            let x = toks[1].parse::<f64>().map_err(|_| "move x")?;
            let y = toks[2].parse::<f64>().map_err(|_| "move y")?;
            Ok(Some(ParsedLine::Action(Action::Move { x, y })))
        }
        "scroll" => {
            if toks.len() < 4 {
                return Err("scroll requires X Y DY".into());
            }
            let x = toks[1].parse::<f64>().map_err(|_| "scroll x")?;
            let y = toks[2].parse::<f64>().map_err(|_| "scroll y")?;
            let dy = toks[3].parse::<i32>().map_err(|_| "scroll dy")?;
            Ok(Some(ParsedLine::Action(Action::Scroll { x, y, dy })))
        }
        "type" | "el_type" | "element_type" => {
            if toks.len() < 2 {
                return Err("type missing text".into());
            }
            if let Some(id) = parse_element_id(&toks[1]) {
                let text = toks.get(2).cloned().ok_or("element_type missing text")?;
                Ok(Some(ParsedLine::Action(Action::ElementType { id, text })))
            } else {
                let text = if toks.len() == 2 {
                    toks[1].clone()
                } else {
                    unquote_rest(rest)
                };
                Ok(Some(ParsedLine::Action(Action::Type { text })))
            }
        }
        "paste" => {
            if toks.len() < 2 {
                return Err("paste missing text".into());
            }
            let text = if toks.len() == 2 {
                toks[1].clone()
            } else {
                unquote_rest(rest)
            };
            Ok(Some(ParsedLine::Action(Action::Paste { text })))
        }
        "press" | "el_press" | "element_press" => {
            let arg = toks.get(1).ok_or("press missing key or #id")?;
            if let Some(id) = parse_element_id(arg) {
                Ok(Some(ParsedLine::Action(Action::ElementPress { id })))
            } else {
                Ok(Some(ParsedLine::Action(Action::Press { keys: arg.clone() })))
            }
        }
        "wait" => {
            let ms = toks
                .get(1)
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(1000)
                .clamp(50, 10_000);
            Ok(Some(ParsedLine::Action(Action::Wait { ms })))
        }
        _ => Err(format!("unknown command verb: {verb_raw}")),
    }
}

/// Incremental streaming line parser: feeds SSE text deltas and yields complete `ParsedLine`s immediately.
/// Once a `done` line is seen, all trailing lines are accumulated as verbatim Markdown for `finish()`.
#[derive(Debug, Default)]
pub struct LineStreamParser {
    pub guard: StreamGuard,
    buf: String,
    pub in_done_mode: bool,
    pub done_lines: Vec<String>,
    pub raw_all: String,
    pub unknown_lines: Vec<String>,
}

impl LineStreamParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, delta: &str) -> Vec<ParsedLine> {
        let clean = self.guard.feed_plain(delta);
        if clean.is_empty() {
            return Vec::new();
        }
        self.raw_all.push_str(&clean);
        self.buf.push_str(&clean);
        let mut out = Vec::new();

        while let Some(nl) = self.buf.find('\n') {
            let line = self.buf[..nl].trim_end_matches('\r').to_string();
            self.buf.drain(..=nl);
            self.process_line(&line, &mut out);
        }
        out
    }

    /// Flush the final partial line when the SSE stream closes, returning any remaining parsed command
    /// and the assembled final `done` Markdown text (if `done` was entered).
    pub fn finish(&mut self) -> (Vec<ParsedLine>, Option<String>) {
        let mut out = Vec::new();
        if !self.buf.trim().is_empty() {
            let rem = std::mem::take(&mut self.buf);
            let line = rem.trim_end_matches('\r').to_string();
            self.process_line(&line, &mut out);
        }
        let done_text = if self.in_done_mode {
            let joined = self.done_lines.join("\n").trim().to_string();
            Some(joined)
        } else {
            None
        };
        (out, done_text)
    }

    fn process_line(&mut self, line: &str, out: &mut Vec<ParsedLine>) {
        if self.in_done_mode {
            if !line.trim().starts_with("```") {
                self.done_lines.push(line.to_string());
            }
            return;
        }
        match parse_command_line(line) {
            Ok(Some(ParsedLine::Done(first))) => {
                self.in_done_mode = true;
                if !first.is_empty() {
                    self.done_lines.push(first);
                }
            }
            Ok(Some(item)) => out.push(item),
            Ok(None) => {}
            Err(_) => {
                if !line.trim().is_empty() {
                    self.unknown_lines.push(line.to_string());
                }
            }
        }
    }
}

/// Extract case-insensitive `<tag>value</tag>` from an XML tool-call block.
fn xml_tag_ci(block: &str, tag: &str) -> Option<String> {
    let lower = block.to_ascii_lowercase();
    let open = format!("<{}>", tag.to_ascii_lowercase());
    let close = format!("</{}>", tag.to_ascii_lowercase());
    let s = lower.find(&open)? + open.len();
    let e_rel = lower[s..].find(&close)?;
    Some(block[s..s + e_rel].trim().to_string())
}

/// Recover actions when a reasoning model (e.g. step-5) slips into native XML tool-call format:
/// `<tool_call_...><action>inspect_region</action><x>480</x><y>60</y><w>480</w><H>250</H></tool_call_...>`
pub fn parse_xml_tool_calls(raw: &str) -> Vec<Action> {
    let lower = raw.to_ascii_lowercase();
    if !lower.contains("<action>") && !lower.contains("<tool_call") {
        return Vec::new();
    }
    let mut actions = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("<action>") {
        let block_start = pos + rel;
        let block_end = lower[block_start..]
            .find("</tool_call")
            .map(|k| block_start + k)
            .or_else(|| {
                lower[block_start + 8..]
                    .find("<action>")
                    .map(|k| block_start + 8 + k)
            })
            .unwrap_or(raw.len());
        let block = &raw[block_start..block_end];
        pos = block_end.max(block_start + 8);

        let Some(act_name) = xml_tag_ci(block, "action") else {
            continue;
        };
        let act_lower = act_name.to_ascii_lowercase();
        let get_i32 = |k: &str| xml_tag_ci(block, k).and_then(|v| v.parse::<i32>().ok());
        let get_f64 = |k: &str| xml_tag_ci(block, k).and_then(|v| v.parse::<f64>().ok());

        let parsed = match act_lower.as_str() {
            "inspect_region" | "inspect" => {
                if let (Some(x), Some(y), Some(w), Some(h)) = (get_i32("x"), get_i32("y"), get_i32("w"), get_i32("h")) {
                    Some(Action::InspectRegion { x, y, w, h })
                } else {
                    None
                }
            }
            "observe" | "observe_screen" => Some(Action::ObserveScreen { roi: None }),
            "click" => {
                if let (Some(x), Some(y)) = (get_f64("x"), get_f64("y")) {
                    let button = match xml_tag_ci(block, "button").unwrap_or_default().to_ascii_lowercase().as_str() {
                        "right" => MouseButton::Right,
                        "middle" => MouseButton::Middle,
                        _ => MouseButton::Left,
                    };
                    let double = xml_tag_ci(block, "double").map(|v| v == "true").unwrap_or(false);
                    Some(Action::Click { x, y, button, double })
                } else {
                    None
                }
            }
            "scroll" => {
                let x = get_f64("x").unwrap_or(480.0);
                let y = get_f64("y").unwrap_or(300.0);
                get_i32("dy").map(|dy| Action::Scroll { x, y, dy })
            }
            "type" => xml_tag_ci(block, "text").map(|text| Action::Type { text }),
            "paste" => xml_tag_ci(block, "text").map(|text| Action::Paste { text }),
            "press" => xml_tag_ci(block, "keys").map(|keys| Action::Press { keys }),
            "open_url" => xml_tag_ci(block, "url").map(|url| Action::OpenUrl {
                url,
                browser: xml_tag_ci(block, "browser"),
            }),
            "open_app" => xml_tag_ci(block, "name").map(|name| Action::OpenApp { name }),
            "web_search" => xml_tag_ci(block, "query").map(|query| Action::WebSearch { query }),
            "web_fetch" => xml_tag_ci(block, "url").map(|url| Action::WebFetch { url }),
            "run_cli" => xml_tag_ci(block, "command").map(|command| Action::RunCli { command }),
            "wait" => Some(Action::Wait {
                ms: xml_tag_ci(block, "ms").and_then(|v| v.parse::<u64>().ok()).unwrap_or(1000),
            }),
            "element_press" | "el_press" => xml_tag_ci(block, "id")
                .and_then(|v| v.trim_start_matches('#').parse::<usize>().ok())
                .map(|id| Action::ElementPress { id }),
            "element_type" | "el_type" => {
                let id = xml_tag_ci(block, "id").and_then(|v| v.trim_start_matches('#').parse::<usize>().ok());
                let text = xml_tag_ci(block, "text");
                match (id, text) {
                    (Some(id), Some(text)) => Some(Action::ElementType { id, text }),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(a) = parsed {
            actions.push(a);
        }
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_streaming_dsl_lines_and_multiline_done_markdown() {
        let mut parser = LineStreamParser::new();
        let mut got = Vec::new();
        got.extend(parser.feed("thought \"搜索小红书\"\nopen_url \"https://www.xiaohongshu.com\" "));
        assert_eq!(got.len(), 1); // thought already emitted mid-stream!
        got.extend(parser.feed("\"chrome\"\nclick 480 72\ntype \"stepfun\"\npress enter\n"));
        assert_eq!(got.len(), 5);
        got.extend(parser.feed("done\n### 前3篇帖子标题\n- 帖子1：Step 5 测评\n- 帖子2：阶跃开源"));
        let (tail, done_md) = parser.finish();
        got.extend(tail);
        assert_eq!(got.len(), 5);
        let md = done_md.expect("should capture multiline markdown after done");
        assert!(md.contains("### 前3篇帖子标题"));
        assert!(md.contains("帖子2：阶跃开源"));
    }

    #[test]
    fn stream_guard_deduplicates_reorders_and_catches_divergence() {
        let mut g = StreamGuard::new();
        // Out-of-order chunk arrives first
        assert_eq!(g.feed_indexed(0, 12, "enter\n"), "");
        assert_eq!(g.reordered, 1);
        // Earlier chunk fills the gap -> both drain in exact order
        assert_eq!(g.feed_indexed(0, 0, "click 10 20\n"), "click 10 20\nenter\n");
        // Duplicate chunk is dropped
        assert_eq!(g.feed_indexed(0, 0, "click 10 20\n"), "");
        assert_eq!(g.repeats, 1);
        // Retry attempt 1 agrees with already-emitted prefix, then adds new line
        assert_eq!(g.feed_indexed(1, 0, "click 10 20\nenter\nwait 500\n"), "wait 500\n");
        // Retry attempt 2 disagrees with already-emitted plan -> diverged!
        assert_eq!(g.feed_indexed(2, 0, "click 99 99\n"), "");
        assert!(g.diverged.is_some());
    }

    #[test]
    fn strips_zero_width_obfuscation_chars() {
        assert_eq!(sanitize_invisible("Se\u{200B}nd\u{FEFF}"), "Send");
    }

    #[test]
    fn recovers_step5_xml_tool_call_inspect_region() {
        let xml = "我会继续放大读取当前帖子详情，提取作者、正文、发布时间和互动数据。<tool_call_24b82c79>\n<action>inspect_region</action>\n<x>480</x>\n<y>60</y>\n<w>480</w>\n<H>250</H>\n</tool_call_24b82c79>";
        let acts = parse_xml_tool_calls(xml);
        assert_eq!(acts.len(), 1);
        assert!(matches!(acts[0], Action::InspectRegion { x: 480, y: 60, w: 480, h: 250 }));
    }

    #[test]
    fn sanitizes_markdown_prefixes_and_curly_quotes() {
        let p1 = parse_command_line("1. `click 0.52 0.38`").unwrap().unwrap();
        assert!(matches!(p1, ParsedLine::Action(Action::Click { x, y, .. }) if (x - 0.52).abs() < 1e-6 && (y - 0.38).abs() < 1e-6));
        let p2 = parse_command_line("- paste “阶跃星辰”").unwrap().unwrap();
        assert!(matches!(p2, ParsedLine::Action(Action::Paste { ref text }) if text == "阶跃星辰"));
    }

    #[test]
    fn recovers_dsml_wrapped_inspect_command_and_blocks_false_done() {
        let dsml = "<｜｜DSML｜｜ calls>\n\n<｜｜DSML｜｜ invoke name=\"inspect 180 190 760 300</｜｜DSML｜｜ parameter>\n\n</｜｜DSML｜｜ invoke>\n\n</｜｜DSML｜｜ calls>";
        assert!(contains_unparsed_tool_markup(dsml));
        let mut parser = LineStreamParser::new();
        let mut got = parser.feed(dsml);
        let (tail, done_md) = parser.finish();
        got.extend(tail);
        assert!(done_md.is_none());
        assert_eq!(got.len(), 1);
        assert!(matches!(
            got[0],
            ParsedLine::Action(Action::InspectRegion { x: 180, y: 190, w: 760, h: 300 })
        ));
    }

    #[test]
    fn parses_plan_check_and_note_memory_dsl_lines() {
        let p = parse_command_line("plan \"打开小红书 | 搜索 stepfun | 记录前5篇 | 汇总\"").unwrap().unwrap();
        assert!(matches!(p, ParsedLine::Plan(ref v) if v.len() == 4 && v[1] == "搜索 stepfun"));

        let c = parse_command_line("check #2").unwrap().unwrap();
        assert!(matches!(c, ParsedLine::Check(2)));

        let n = parse_command_line("note \"帖子1: Step 5 实测 | 作者: Geek\"").unwrap().unwrap();
        assert!(matches!(n, ParsedLine::Note(ref s) if s.contains("Step 5 实测")));
    }
}
