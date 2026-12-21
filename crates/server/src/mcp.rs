//! Model Context Protocol (MCP) JSON-RPC 2.0 stdio transport for Step Code & MCP clients.
//!
//! IMPORTANT: In `--mcp` mode, `stdout` is exclusively reserved for newline-delimited
//! JSON-RPC messages. All diagnostic logs must go to `stderr`.

use std::io::{self, BufRead, Write};
use std::sync::{mpsc::Sender, Arc, Mutex};
use std::time::Instant;

use serde_json::{json, Value};
use win_cua_core::{Action, Mode, MouseButton};

use crate::{now_ms, ConsoleState, EngineCmd};

const PROTOCOL_VERSION: &str = "2024-11-05";

/// Run the blocking MCP stdio loop until stdin reaches EOF.
pub fn run_mcp_stdio(tx: Sender<EngineCmd>, state: Arc<Mutex<ConsoleState>>) {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for line_res in stdin.lock().lines() {
        let line = match line_res {
            Ok(l) => l,
            Err(e) => {
                eprintln!("[opencua-mcp] stdin read error: {e}");
                break;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                let _ = write_json_line(&mut out, &err_resp);
                continue;
            }
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications have no `id` and expect no response.
        if id.is_none() {
            if method == "notifications/initialized" {
                if let Ok(mut st) = state.lock() {
                    st.mcp_connected = true;
                    st.push_event("mcp", "initialized", "Step Code MCP 客户端已连接", true, 0, "");
                }
            }
            continue;
        }
        let id = id.unwrap();

        let response = match method {
            "initialize" => {
                let client_name = params
                    .pointer("/clientInfo/name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Step Code")
                    .to_string();
                let requested_ver = params
                    .get("protocolVersion")
                    .and_then(|v| v.as_str())
                    .unwrap_or(PROTOCOL_VERSION);
                if let Ok(mut st) = state.lock() {
                    st.mcp_connected = true;
                    st.client_name = client_name.clone();
                    let url = st.console_url.clone();
                    st.push_event(
                        "mcp",
                        "initialize",
                        &format!("客户端 {client_name} 握手成功"),
                        true,
                        0,
                        &url,
                    );
                }
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": requested_ver,
                        "capabilities": {
                            "tools": { "listChanged": false }
                        },
                        "serverInfo": {
                            "name": "opencua-windows",
                            "version": env!("CARGO_PKG_VERSION")
                        },
                        "instructions": "OpenCUA Windows Computer-Use MCP server. Visual console is live at the URL returned by `cua_console_info` (open it in Step Code's right-hand Browser tab, Ctrl+T)."
                    }
                })
            }
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions() }
            }),
            "tools/call" => {
                let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let result = handle_tool_call(tool_name, &args, &tx, &state);
                json!({ "jsonrpc": "2.0", "id": id, "result": result })
            }
            "resources/list" => json!({ "jsonrpc": "2.0", "id": id, "result": { "resources": [] } }),
            "prompts/list" => json!({ "jsonrpc": "2.0", "id": id, "result": { "prompts": [] } }),
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            }),
        };

        if let Err(e) = write_json_line(&mut out, &response) {
            eprintln!("[opencua-mcp] stdout write error: {e}");
            break;
        }
    }
}

fn write_json_line(out: &mut impl Write, v: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *out, v).map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
    out.write_all(b"\n")?;
    out.flush()
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "cua_console_info",
            "description": "Get OpenCUA live status: right-pane Web Console URL (open in Step Code's Browser tab Ctrl+T), current execution mode (dry_run/background/drive), Escx2 emergency stop status, local ONNX vision model readiness, and displays.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "cua_list_windows",
            "description": "List all visible top-level Windows desktop windows with hwnd, title, process name, and bounding rect.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "cua_set_mode",
            "description": "Switch OpenCUA execution mode (`dry_run`, `background`, or `drive`) and/or reset the Escx2 emergency stop flag.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mode": {
                        "type": "string",
                        "enum": ["dry_run", "background", "drive"],
                        "description": "Execution mode. `drive` performs real mouse/keyboard input; `dry_run` plans without clicking."
                    },
                    "reset_stop": {
                        "type": "boolean",
                        "description": "If true, clears the Escx2 emergency stop lock."
                    }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "cua_observe",
            "description": "Capture a specific target window (STRONGLY RECOMMENDED for desktop apps like `target: '微信'` — 4x sharper text and zero background/console distraction) or the full desktop (omit `target` or pass `target: 'fullscreen'`). Overlays a 100px coordinate grid and fuses UIA + OmniParser v2 + PP-OCRv5 Mobile. All returned coordinates [x, y] match the returned image frame space directly.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": "Target window name/process/pid (e.g. '微信', 'Weixin.exe', 'pid:21624') for crisp window-only capture, or 'fullscreen' for the entire monitor."
                    },
                    "pid": {
                        "type": "integer",
                        "description": "Optional target process PID (shorthand for target='pid:<pid>')."
                    },
                    "draw_grid": {
                        "type": "boolean",
                        "description": "Overlay 100px coordinate grid (default true)."
                    },
                    "include_ocr": {
                        "type": "boolean",
                        "description": "Run local OCR + OmniParser vision fusion (default true)."
                    },
                    "max_width": {
                        "type": "integer",
                        "description": "Downscale width in pixels (defaults to Console setting, 1280px)."
                    }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "cua_inspect_region",
            "description": "Zoom in at lossless 1:1 native screen resolution on a rectangle [x, y, w, h] in the current frame coordinate space, and run local OCR on that crop. Use this to read small text (e.g. post body, tables, dense UI).",
            "inputSchema": {
                "type": "object",
                "required": ["x", "y", "w", "h"],
                "properties": {
                    "x": { "type": "integer", "description": "Left X in frame coordinates." },
                    "y": { "type": "integer", "description": "Top Y in frame coordinates." },
                    "w": { "type": "integer", "description": "Width in frame coordinates." },
                    "h": { "type": "integer", "description": "Height in frame coordinates." }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "cua_act",
            "description": "Execute 1 to 5 Windows GUI actions in sequence (click, double_click, right_click, move, scroll, type, paste, press, open_url, open_app, focus_window, wait, element_press, element_type). Coordinates [x, y] match the LATEST screenshot frame space (window-scoped if the last frame was window-scoped, or full-screen). By default (`return_screenshot: true`), waits for UI settle and returns the fresh screenshot (auto-scoped to the focused desktop app window for 4x sharper text, with 100px grid + red-white click crosshair). Max 5 actions per call so every visual transition is verified.",
            "inputSchema": {
                "type": "object",
                "required": ["actions"],
                "properties": {
                    "mode": {
                        "type": "string",
                        "enum": ["dry_run", "background", "drive"],
                        "description": "Optional per-call mode override; defaults to the current Console mode."
                    },
                    "target": {
                        "type": "string",
                        "description": "Optional window target for the post-action screenshot (e.g. '微信' for crisp single-window capture, or 'fullscreen' for full monitor). Defaults to auto-tracking the focused app."
                    },
                    "return_screenshot": {
                        "type": "boolean",
                        "description": "Wait for UI settle and return the updated screenshot + elements/OCR atomically (defaults to Console setting, normally true)."
                    },
                    "settle_ms": {
                        "type": "integer",
                        "description": "Milliseconds to wait for screen change/settle before capturing the post-action screenshot (default 250; auto-extended to 850ms for open_url/open_app)."
                    },
                    "actions": {
                        "type": "array",
                        "description": "Ordered list of actions to execute.",
                        "items": {
                            "type": "object",
                            "required": ["type"],
                            "properties": {
                                "type": {
                                    "type": "string",
                                    "enum": [
                                        "click", "double_click", "right_click", "move",
                                        "scroll", "type", "paste", "press",
                                        "open_url", "open_app", "focus_window", "wait",
                                        "element_press", "element_type"
                                    ]
                                },
                                "x": { "type": "integer" },
                                "y": { "type": "integer" },
                                "delta": { "type": "integer", "description": "Scroll delta (negative = down, positive = up, e.g. -420)." },
                                "text": { "type": "string", "description": "Text to type or paste." },
                                "key": { "type": "string", "description": "Key or hotkey chord, e.g. 'enter', 'ctrl+l', 'alt+f4'." },
                                "url": { "type": "string", "description": "URL for open_url." },
                                "browser": { "type": "string", "description": "Optional browser hint ('chrome', 'edge')." },
                                "name": { "type": "string", "description": "Application name for open_app." },
                                "target": { "type": "string", "description": "Window process/title/pid for focus_window (e.g. '微信', 'Weixin.exe', 'pid:1234')." },
                                "ms": { "type": "integer", "description": "Wait duration in milliseconds." },
                                "id": { "type": "integer", "description": "Element ID from cua_observe for element_press / element_type." },
                                "expected_name": { "type": "string", "description": "Optional expected element name for stale_target verification." }
                            }
                        }
                    }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "cua_release_capture",
            "description": "Immediately release Windows.Graphics.Capture sessions so the Windows yellow capture border disappears.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "cua_notebook",
            "description": "Persistent external task checklist & lossless working notes (stored on disk and displayed live in the right-pane OpenCUA Console). Use this on multi-step / multi-page tasks so extracted facts (post titles, authors, numbers, URLs) and task completion progress survive host context compaction without amnesia or goal drift.",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["get", "reset", "set_plan", "check", "add_note"],
                        "description": "Operation: `reset` starts a new task notebook; `set_plan` sets checklist milestones; `check` marks item id done/undone; `add_note` appends a lossless finding; `get` reads back full checklist & all notes."
                    },
                    "goal": {
                        "type": "string",
                        "description": "Task goal description (for `reset`)."
                    },
                    "plan": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Ordered milestone titles (for `reset` or `set_plan`)."
                    },
                    "id": {
                        "type": "integer",
                        "description": "1-based checklist item id (for `check`)."
                    },
                    "done": {
                        "type": "boolean",
                        "description": "Completion flag for `check` (default true)."
                    },
                    "text": {
                        "type": "string",
                        "description": "Lossless finding to record (for `add_note`)."
                    }
                },
                "additionalProperties": false
            }
        }
    ])
}

fn parse_mode(s: &str) -> Option<Mode> {
    match s.to_ascii_lowercase().as_str() {
        "dry_run" | "dry-run" | "dryrun" => Some(Mode::DryRun),
        "background" | "bg" => Some(Mode::Background),
        "drive" => Some(Mode::Drive),
        _ => None,
    }
}

fn tool_ok_text(text: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false
    })
}

fn tool_err(msg: impl Into<String>) -> Value {
    json!({
        "content": [{ "type": "text", "text": msg.into() }],
        "isError": true
    })
}

fn handle_tool_call(
    name: &str,
    args: &Value,
    tx: &Sender<EngineCmd>,
    state: &Arc<Mutex<ConsoleState>>,
) -> Value {
    let t0 = Instant::now();
    if let Ok(mut st) = state.lock() {
        st.total_mcp_calls = st.total_mcp_calls.saturating_add(1);
    }
    let result = dispatch_tool_call(name, args, tx, state, t0);
    let elapsed_ms = t0.elapsed().as_millis() as u64;
    if let Ok(mut st) = state.lock() {
        st.tracer.record(now_ms(), name, args, &result, elapsed_ms);
    }
    result
}

fn normalize_target_arg(raw: Option<&str>) -> Option<Option<String>> {
    let s = raw?.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("fullscreen") || s.eq_ignore_ascii_case("screen") {
        Some(None)
    } else {
        Some(Some(s.to_string()))
    }
}

fn dispatch_tool_call(
    name: &str,
    args: &Value,
    tx: &Sender<EngineCmd>,
    state: &Arc<Mutex<ConsoleState>>,
    t0: Instant,
) -> Value {
    match name {
        "cua_console_info" => {
            let (rtx, rrx) = std::sync::mpsc::channel();
            let _ = tx.send(EngineCmd::Status(rtx));
            let safety = rrx.recv().ok();

            let (vtx, vrx) = std::sync::mpsc::channel();
            let _ = tx.send(EngineCmd::VisionStatus(vtx));
            let vision = vrx.recv().ok();

            let (dtx, drx) = std::sync::mpsc::channel();
            let _ = tx.send(EngineCmd::Displays(dtx));
            let displays = drx.recv().unwrap_or_default();

            let (console_url, mode, settings) = state
                .lock()
                .map(|s| (s.console_url.clone(), s.mode, s.settings.clone()))
                .unwrap_or_else(|_| ("http://127.0.0.1:18765".into(), Mode::Drive, crate::CuaSettings::default()));

            let payload = json!({
                "console_url": console_url,
                "stepcode_tip": format!("在 Step Code 右侧栏按 Ctrl+T 打开「浏览器」标签，访问 {console_url} 即可看到实时 OpenCUA 控制台与设置面板。"),
                "mode": mode,
                "settings": settings,
                "safety": safety,
                "vision_onnx": vision,
                "displays": displays,
            });
            if let Ok(mut st) = state.lock() {
                st.push_event(
                    "mcp",
                    "cua_console_info",
                    "查询控制台与引擎状态",
                    true,
                    t0.elapsed().as_millis() as u64,
                    &console_url,
                );
            }
            tool_ok_text(serde_json::to_string_pretty(&payload).unwrap_or_default())
        }

        "cua_list_windows" => {
            let (rtx, rrx) = std::sync::mpsc::channel();
            let _ = tx.send(EngineCmd::Windows(rtx));
            match rrx.recv() {
                Ok(wins) => {
                    let count = wins.len();
                    if let Ok(mut st) = state.lock() {
                        st.push_event(
                            "mcp",
                            "cua_list_windows",
                            &format!("列出 {count} 个可见窗口"),
                            true,
                            t0.elapsed().as_millis() as u64,
                            "",
                        );
                    }
                    tool_ok_text(serde_json::to_string_pretty(&wins).unwrap_or_default())
                }
                Err(_) => tool_err("engine channel closed"),
            }
        }

        "cua_set_mode" => {
            let mut changed = Vec::new();
            if let Some(m_str) = args.get("mode").and_then(|v| v.as_str()) {
                if let Some(m) = parse_mode(m_str) {
                    if let Ok(mut st) = state.lock() {
                        st.mode = m;
                    }
                    changed.push(format!("mode={m:?}"));
                } else {
                    return tool_err(format!("Unknown mode: {m_str}"));
                }
            }
            if args.get("reset_stop").and_then(|v| v.as_bool()).unwrap_or(false) {
                let (rtx, rrx) = std::sync::mpsc::channel();
                let _ = tx.send(EngineCmd::ResetStop(rtx));
                let _ = rrx.recv();
                changed.push("emergency_stop=cleared".into());
            }
            let summary = if changed.is_empty() {
                "无变更".into()
            } else {
                changed.join(", ")
            };
            if let Ok(mut st) = state.lock() {
                st.push_event(
                    "mcp",
                    "cua_set_mode",
                    &summary,
                    true,
                    t0.elapsed().as_millis() as u64,
                    "",
                );
            }
            tool_ok_text(format!("OK: {summary}"))
        }

        "cua_observe" => {
            let cfg = state
                .lock()
                .map(|s| s.settings.clone())
                .unwrap_or_default();
            let target = match normalize_target_arg(args.get("target").and_then(|v| v.as_str())) {
                Some(explicit) => explicit,
                None => args
                    .get("pid")
                    .and_then(|v| v.as_u64())
                    .map(|p| format!("pid:{p}")),
            };
            if let Ok(mut st) = state.lock() {
                st.active_capture_target = target.clone();
            }
            let draw_grid = args.get("draw_grid").and_then(|v| v.as_bool());
            let include_ocr = args.get("include_ocr").and_then(|v| v.as_bool()).unwrap_or(true);
            let max_width = args.get("max_width").and_then(|v| v.as_u64()).map(|v| v as u32);
            let opts = cfg.to_observe_options(target.clone(), include_ocr, draw_grid, max_width);

            let (rtx, rrx) = std::sync::mpsc::channel();
            let _ = tx.send(EngineCmd::Observe(opts, rtx));
            match rrx.recv() {
                Ok(Ok(obs)) => {
                    if cfg.auto_release_capture {
                        let (rel_tx, rel_rx) = std::sync::mpsc::channel();
                        let _ = tx.send(EngineCmd::ReleaseCapture(rel_tx));
                        let _ = rel_rx.recv();
                    }
                    let elapsed = t0.elapsed().as_millis() as u64;
                    let elem_count = obs.elements.len();
                    let ocr_count = obs.ocr_lines.len();
                    let summary_text = format_observe_text(&obs);
                    let b64 = obs.jpeg_base64.clone();

                    if let Ok(mut st) = state.lock() {
                        st.latest_frame = Some(obs);
                        st.last_frame_updated_ms = now_ms();
                        st.push_event(
                            "mcp",
                            "cua_observe",
                            &format!("采屏完成 · {elem_count} 控件 / {ocr_count} OCR"),
                            true,
                            elapsed,
                            "",
                        );
                    }

                    json!({
                        "content": [
                            {
                                "type": "image",
                                "data": b64,
                                "mimeType": "image/jpeg"
                            },
                            {
                                "type": "text",
                                "text": summary_text
                            }
                        ],
                        "isError": false
                    })
                }
                Ok(Err(e)) => {
                    if let Ok(mut st) = state.lock() {
                        st.push_event("mcp", "cua_observe", "采屏失败", false, t0.elapsed().as_millis() as u64, &e);
                    }
                    tool_err(format!("cua_observe failed: {e}"))
                }
                Err(_) => tool_err("engine channel closed"),
            }
        }

        "cua_inspect_region" => {
            let x = args.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let y = args.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let w = args.get("w").and_then(|v| v.as_i64()).unwrap_or(400).max(64) as i32;
            let h = args.get("h").and_then(|v| v.as_i64()).unwrap_or(300).max(64) as i32;

            let auto_rel = state
                .lock()
                .map(|s| s.settings.auto_release_capture)
                .unwrap_or(true);
            let (rtx, rrx) = std::sync::mpsc::channel();
            let _ = tx.send(EngineCmd::InspectRegion([x, y, w, h], rtx));
            match rrx.recv() {
                Ok(Ok(obs)) => {
                    if auto_rel {
                        let (rel_tx, rel_rx) = std::sync::mpsc::channel();
                        let _ = tx.send(EngineCmd::ReleaseCapture(rel_tx));
                        let _ = rel_rx.recv();
                    }
                    let elapsed = t0.elapsed().as_millis() as u64;
                    let ocr_text = obs
                        .ocr_lines
                        .iter()
                        .map(|l| l.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    let b64 = obs.jpeg_base64.clone();
                    let detail = format!(
                        "Zoomed region [{x}, {y}, {w}, {h}] -> {}x{}px ({} OCR lines):\n{}",
                        obs.width,
                        obs.height,
                        obs.ocr_lines.len(),
                        if ocr_text.is_empty() { "(no OCR text detected)" } else { &ocr_text }
                    );
                    if let Ok(mut st) = state.lock() {
                        st.push_event(
                            "mcp",
                            "cua_inspect_region",
                            &format!("放大 [{x},{y} {w}x{h}] · {} 行文字", obs.ocr_lines.len()),
                            true,
                            elapsed,
                            &ocr_text.chars().take(160).collect::<String>(),
                        );
                    }
                    json!({
                        "content": [
                            { "type": "image", "data": b64, "mimeType": "image/jpeg" },
                            { "type": "text", "text": detail }
                        ],
                        "isError": false
                    })
                }
                Ok(Err(e)) => tool_err(format!("cua_inspect_region failed: {e}")),
                Err(_) => tool_err("engine channel closed"),
            }
        }

        "cua_act" => {
            let (default_mode, cfg, prev_cap_target) = state
                .lock()
                .map(|s| (s.mode, s.settings.clone(), s.active_capture_target.clone()))
                .unwrap_or_else(|_| (Mode::Drive, crate::CuaSettings::default(), None));
            let mode = args
                .get("mode")
                .and_then(|v| v.as_str())
                .and_then(parse_mode)
                .unwrap_or(default_mode);
            let return_screenshot = args
                .get("return_screenshot")
                .and_then(|v| v.as_bool())
                .unwrap_or(cfg.act_return_screenshot);
            let settle_ms = args
                .get("settle_ms")
                .and_then(|v| v.as_u64())
                .unwrap_or(cfg.act_settle_ms)
                .min(3000);

            let Some(arr) = args.get("actions").and_then(|v| v.as_array()) else {
                return tool_err("Missing `actions` array");
            };
            if arr.len() > 5 {
                return tool_err(format!(
                    "Too many actions in one cua_act batch ({} > 5). Split into smaller 1–4 action batches so you verify each UI state before clicking further.",
                    arr.len()
                ));
            }

            let mut actions = Vec::with_capacity(arr.len());
            for (idx, item) in arr.iter().enumerate() {
                match parse_mcp_action(item) {
                    Ok(a) => actions.push(a),
                    Err(e) => return tool_err(format!("Invalid action[{idx}]: {e}")),
                }
            }
            if actions.is_empty() {
                return tool_err("`actions` array is empty");
            }

            // Decide target window for the POST-ACTION screenshot (after `actions` execute in the PREVIOUS frame's space):
            // 1) Explicit `target` arg wins (`"fullscreen"` clears scope).
            // 2) Otherwise, if `auto_window_capture` is enabled, track `FocusWindow`/`OpenApp` (and clear on `OpenUrl`).
            let post_target = if let Some(explicit) = normalize_target_arg(args.get("target").and_then(|v| v.as_str())) {
                explicit
            } else if cfg.auto_window_capture {
                let mut inferred = prev_cap_target;
                for a in &actions {
                    match a {
                        Action::FocusWindow { target } => inferred = Some(target.clone()),
                        Action::OpenApp { name } => inferred = Some(name.clone()),
                        Action::OpenUrl { .. } => inferred = None,
                        _ => {}
                    }
                }
                inferred
            } else {
                None
            };

            let action_summary = actions
                .iter()
                .map(|a| format!("{a:?}"))
                .collect::<Vec<_>>()
                .join(" ; ");

            let observe_opts = if return_screenshot && mode != Mode::DryRun {
                Some(cfg.to_observe_options(post_target.clone(), true, None, None))
            } else {
                None
            };

            let (rtx, rrx) = std::sync::mpsc::channel();
            let _ = tx.send(EngineCmd::ActAndObserve {
                mode,
                actions,
                observe_opts,
                settle_ms,
                auto_release: cfg.auto_release_capture,
                reply: rtx,
            });
            match rrx.recv() {
                Ok((batch, obs_opt)) => {
                    let elapsed = t0.elapsed().as_millis() as u64;
                    let all_ok = batch.results.iter().all(|r| r.ok);
                    let batch_json = serde_json::to_string_pretty(&batch).unwrap_or_default();

                    if let Some(Ok(obs)) = obs_opt {
                        let b64 = obs.jpeg_base64.clone();
                        let obs_text = format_observe_text(&obs);
                        let marker_tag = obs
                            .click_marker
                            .map(|[mx, my]| format!(" · 准星({mx},{my})"))
                            .unwrap_or_default();
                        let scope_tag = if obs.target.is_some() { " · 单窗高清" } else { "" };
                        let effective_target = if obs.target.is_some() { post_target } else { None };
                        if let Ok(mut st) = state.lock() {
                            st.active_capture_target = effective_target;
                            st.latest_frame = Some(obs);
                            st.last_frame_updated_ms = now_ms();
                            st.push_event(
                                "mcp",
                                "cua_act+obs",
                                &format!("[{mode:?}] {}{scope_tag}{marker_tag}", truncate_chars(&action_summary, 60)),
                                all_ok,
                                elapsed,
                                &truncate_chars(&batch_json, 220),
                            );
                        }
                        return json!({
                            "content": [
                                {
                                    "type": "image",
                                    "data": b64,
                                    "mimeType": "image/jpeg"
                                },
                                {
                                    "type": "text",
                                    "text": format!("[Action Results]\n{batch_json}\n\n[Post-Action Screen]\n{obs_text}")
                                }
                            ],
                            "isError": !all_ok
                        });
                    }

                    if let Ok(mut st) = state.lock() {
                        st.push_event(
                            "mcp",
                            "cua_act",
                            &format!("[{mode:?}] {}", truncate_chars(&action_summary, 72)),
                            all_ok,
                            elapsed,
                            &truncate_chars(&batch_json, 200),
                        );
                    }
                    json!({
                        "content": [{ "type": "text", "text": batch_json }],
                        "isError": !all_ok
                    })
                }
                Err(_) => tool_err("engine channel closed"),
            }
        }

        "cua_release_capture" => {
            let (rtx, rrx) = std::sync::mpsc::channel();
            let _ = tx.send(EngineCmd::ReleaseCapture(rtx));
            let _ = rrx.recv();
            if let Ok(mut st) = state.lock() {
                st.push_event(
                    "mcp",
                    "cua_release_capture",
                    "已释放屏幕捕获（黄色边框已关闭）",
                    true,
                    t0.elapsed().as_millis() as u64,
                    "",
                );
            }
            tool_ok_text("OK: Capture sessions released.".into())
        }

        "cua_notebook" => {
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("get")
                .to_ascii_lowercase();
            let Ok(mut st) = state.lock() else {
                return tool_err("state lock poisoned");
            };
            let ev_summary: String;
            match action.as_str() {
                "reset" => {
                    let goal = args.get("goal").and_then(|v| v.as_str()).unwrap_or("");
                    st.notebook.reset(goal);
                    if let Some(arr) = args.get("plan").and_then(|v| v.as_array()) {
                        let items: Vec<String> = arr
                            .iter()
                            .filter_map(|v| v.as_str().map(|s| s.to_string()))
                            .collect();
                        st.notebook.set_plan(items);
                    }
                    st.bump_notebook();
                    ev_summary = format!("初始化笔记本（{} 项清单）", st.notebook.checklist.len());
                }
                "set_plan" => {
                    let items: Vec<String> = args
                        .get("plan")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                .collect()
                        })
                        .unwrap_or_default();
                    let n = st.notebook.set_plan(items);
                    st.bump_notebook();
                    ev_summary = format!("更新任务清单（共 {n} 项）");
                }
                "check" => {
                    let id = args.get("id").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    let done = args.get("done").and_then(|v| v.as_bool()).unwrap_or(true);
                    let ok = st.notebook.set_checked(id, done);
                    st.bump_notebook();
                    let (d, tot) = st.notebook.completion_stats();
                    ev_summary = if ok {
                        format!("勾选清单 #{id}={}（进度 {d}/{tot}）", if done { "完成" } else { "待办" })
                    } else {
                        format!("未找到清单 #{id}")
                    };
                }
                "add_note" => {
                    let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
                    if text.trim().is_empty() {
                        return tool_err("add_note requires non-empty `text`");
                    }
                    let nid = st.notebook.add_note(None, text).unwrap_or(0);
                    st.bump_notebook();
                    ev_summary = format!("记录笔记 #{nid}: {}", truncate_chars(text, 56));
                }
                "get" => {
                    let (d, tot) = st.notebook.completion_stats();
                    ev_summary = format!("读取笔记本（清单 {d}/{tot} · 笔记 {} 条）", st.notebook.notes.len());
                }
                other => return tool_err(format!("Unsupported notebook action: {other}")),
            }
            let (done_n, total_n) = st.notebook.completion_stats();
            let resp = json!({
                "progress": format!("{done_n}/{total_n}"),
                "notebook": st.notebook,
            });
            st.push_event(
                "mcp",
                "cua_notebook",
                &ev_summary,
                true,
                t0.elapsed().as_millis() as u64,
                "",
            );
            tool_ok_text(serde_json::to_string_pretty(&resp).unwrap_or_default())
        }

        other => tool_err(format!("Unknown tool: {other}")),
    }
}

fn parse_mcp_action(item: &Value) -> Result<Action, String> {
    let ty = item
        .get("type")
        .and_then(|v| v.as_str())
        .ok_or("missing `type`")?;
    let x = item.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let y = item.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);

    Ok(match ty {
        "click" => Action::Click {
            x,
            y,
            button: MouseButton::Left,
            double: false,
        },
        "double_click" => Action::Click {
            x,
            y,
            button: MouseButton::Left,
            double: true,
        },
        "right_click" => Action::Click {
            x,
            y,
            button: MouseButton::Right,
            double: false,
        },
        "move" => Action::Move { x, y },
        "scroll" => Action::Scroll {
            x,
            y,
            dy: item
                .get("delta")
                .or_else(|| item.get("dy"))
                .and_then(|v| v.as_i64())
                .unwrap_or(-360) as i32,
        },
        "type" | "type_text" => Action::Type {
            text: item
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or("missing `text`")?
                .to_string(),
        },
        "paste" => Action::Paste {
            text: item
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or("missing `text`")?
                .to_string(),
        },
        "press" => Action::Press {
            keys: item
                .get("key")
                .or_else(|| item.get("keys"))
                .and_then(|v| v.as_str())
                .ok_or("missing `key`")?
                .to_string(),
        },
        "open_url" => Action::OpenUrl {
            url: item
                .get("url")
                .and_then(|v| v.as_str())
                .ok_or("missing `url`")?
                .to_string(),
            browser: item
                .get("browser")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
        },
        "open_app" => Action::OpenApp {
            name: item
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or("missing `name`")?
                .to_string(),
        },
        "focus_window" | "focus" => Action::FocusWindow {
            target: item
                .get("target")
                .or_else(|| item.get("name"))
                .and_then(|v| v.as_str())
                .ok_or("missing `target`")?
                .to_string(),
        },
        "wait" => Action::Wait {
            ms: item.get("ms").and_then(|v| v.as_u64()).unwrap_or(500),
        },
        "element_press" => Action::ElementPress {
            id: item
                .get("id")
                .and_then(|v| v.as_u64())
                .ok_or("missing `id`")? as usize,
        },
        "element_type" => Action::ElementType {
            id: item
                .get("id")
                .and_then(|v| v.as_u64())
                .ok_or("missing `id`")? as usize,
            text: item
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or("missing `text`")?
                .to_string(),
        },
        other => return Err(format!("unsupported action type `{other}`")),
    })
}

fn format_observe_text(obs: &crate::ObserveHttpResponse) -> String {
    let mut out = String::new();
    let scope_banner = if let Some(tb) = &obs.target {
        format!(
            "[WINDOW-SCOPED FRAME pid={}] All coordinates [x, y] in your NEXT cua_act call are relative to THIS {}x{} window image (screen region {:?}).",
            tb.pid, obs.width, obs.height, obs.region
        )
    } else {
        format!(
            "[FULL-SCREEN FRAME] Coordinates [x, y] are relative to this {}x{} full-screen image (screen region {:?}).",
            obs.width, obs.height, obs.region
        )
    };
    out.push_str(&scope_banner);
    out.push('\n');
    #[cfg(windows)]
    if let Some((_, fg_pid, fg_proc)) = win_cua_core::probe::foreground_window_identity() {
        out.push_str(&format!("[Foreground Window]: {fg_proc} (pid={fg_pid})\n"));
    }
    out.push_str(&format!(
        "frame_id={}, elapsed={}ms, foreground_elevated={}\n",
        obs.frame_id, obs.elapsed_ms, obs.foreground_elevated
    ));
    if let Some([mx, my]) = obs.click_marker {
        out.push_str(&format!(
            "[Visual Feedback] Red-white crosshair drawn at previous click ({mx}, {my}) — inspect whether it landed on the intended control.\n"
        ));
    }
    if !obs.elements.is_empty() {
        out.push_str("\n[UI / OmniParser Elements] (use #id or center [cx, cy]):\n");
        for el in obs.elements.iter().take(60) {
            let cx = el.rect[0] + el.rect[2] / 2;
            let cy = el.rect[1] + el.rect[3] / 2;
            out.push_str(&format!(
                "  #{} [{}] {:?} center=({},{}) rect={:?}\n",
                el.id, el.control_type, el.name, cx, cy, el.rect
            ));
        }
    }
    if !obs.ocr_lines.is_empty() {
        out.push_str("\n[OCR Text Lines] (center [cx, cy]):\n");
        for line in obs.ocr_lines.iter().take(80) {
            let cx = line.rect[0] + line.rect[2] / 2;
            let cy = line.rect[1] + line.rect[3] / 2;
            out.push_str(&format!("  ({},{}) {}\n", cx, cy, line.text));
        }
    }
    out
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}
