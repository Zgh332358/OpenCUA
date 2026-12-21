//! Full, untruncated MCP JSON-RPC wire packet recorder (`%APPDATA%\WinCUA\mcp_trace.jsonl`).
//!
//! Captures every `tools/call` request arguments and response payload (folding giant base64
//! JPEG strings into `<jpeg N bytes>` placeholders so logs remain fast, compact, and readable)
//! for forensic debugging of LLM instruction-following issues.

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::{json, Value};

const MAX_IN_MEM_PACKETS: usize = 60;
const MAX_TRACE_FILE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Serialize)]
pub struct TracePacket {
    pub id: u64,
    pub ts_ms: u64,
    pub tool: String,
    pub elapsed_ms: u64,
    pub is_error: bool,
    pub request_args: Value,
    pub response_summary: Value,
    pub image_bytes: Option<usize>,
}

pub struct McpTracer {
    next_id: u64,
    packets: VecDeque<TracePacket>,
    path: PathBuf,
}

impl McpTracer {
    pub fn new() -> Self {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let path = base.join("WinCUA").join("mcp_trace.jsonl");
        Self {
            next_id: 1,
            packets: VecDeque::with_capacity(MAX_IN_MEM_PACKETS),
            path,
        }
    }

    pub fn trace_path(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    pub fn recent(&self, limit: usize) -> Vec<TracePacket> {
        let n = limit.clamp(1, MAX_IN_MEM_PACKETS);
        let skip = self.packets.len().saturating_sub(n);
        self.packets.iter().skip(skip).cloned().collect()
    }

    pub fn clear(&mut self) {
        self.packets.clear();
        let _ = fs::write(&self.path, b"");
    }

    /// Record one complete MCP `tools/call` exchange without truncating text or action args.
    pub fn record(&mut self, ts_ms: u64, tool: &str, args: &Value, raw_result: &Value, elapsed_ms: u64) -> u64 {
        let id = self.next_id;
        self.next_id += 1;

        let is_error = raw_result
            .get("isError")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let mut image_bytes: Option<usize> = None;
        let mut sanitized_blocks = Vec::new();
        if let Some(arr) = raw_result.get("content").and_then(|v| v.as_array()) {
            for blk in arr {
                let kind = blk.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if kind == "image" {
                    let b64_len = blk.get("data").and_then(|v| v.as_str()).map(|s| s.len()).unwrap_or(0);
                    let approx_bytes = (b64_len * 3) / 4;
                    image_bytes = Some(approx_bytes);
                    sanitized_blocks.push(json!({
                        "type": "image",
                        "mimeType": blk.get("mimeType").cloned().unwrap_or_else(|| json!("image/jpeg")),
                        "data": format!("<jpeg ~{} KB ({} b64 chars)>", approx_bytes / 1024, b64_len),
                    }));
                } else {
                    sanitized_blocks.push(blk.clone());
                }
            }
        }

        let pkt = TracePacket {
            id,
            ts_ms,
            tool: tool.to_string(),
            elapsed_ms,
            is_error,
            request_args: args.clone(),
            response_summary: json!({ "isError": is_error, "content": sanitized_blocks }),
            image_bytes,
        };

        if self.packets.len() >= MAX_IN_MEM_PACKETS {
            self.packets.pop_front();
        }
        self.packets.push_back(pkt.clone());

        self.append_disk(&pkt);
        id
    }

    fn append_disk(&self, pkt: &TracePacket) {
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        // Auto-rotate if file grows above 8 MB so disk usage stays bounded.
        if let Ok(meta) = fs::metadata(&self.path) {
            if meta.len() > MAX_TRACE_FILE_BYTES {
                let rotated = self.path.with_extension("jsonl.prev");
                let _ = fs::rename(&self.path, rotated);
            }
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&self.path) {
            if let Ok(line) = serde_json::to_string(pkt) {
                let _ = writeln!(f, "{line}");
            }
        }
    }
}
