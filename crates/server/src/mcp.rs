//! Model Context Protocol (MCP) JSON-RPC 2.0 stdio transport for Step Code & MCP clients.
//!
//! IMPORTANT: In `--mcp` mode, `stdout` is exclusively reserved for newline-delimited
//! JSON-RPC messages. All diagnostic logs must go to `stderr`.

use std::io::{self, BufRead, Write};
use std::sync::{mpsc::Sender, Arc, Mutex};
use std::time::Instant;

use serde_json::{json, Value};
use win_cua_core::{Action, Mode, MouseButton, ObserveOptions};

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
            "description": "Capture the Windows desktop (or a specific window by hwnd), draw a 100px coordinate grid (960px wide JPEG), and fuse UIA accessibility + local ONNX OmniParser v2 + PP-OCRv5 Mobile detections. Returns the screenshot image AND structured element/OCR coordinates in frame space. Also updates the live OpenCUA Web Console.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "hwnd": {
                        "type": "integer",
                        "description": "Optional target window handle (from cua_list_windows). Omit for full primary screen."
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
                        "description": "Downscale width in pixels (default 960)."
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
            "description": "Execute one or more Windows GUI actions in sequence (click, double_click, right_click, move, scroll, type, paste, press, open_url, open_app, wait, element_press, element_type). Coordinates [x, y] are in the latest `cua_observe` frame space. Updates the live OpenCUA Web Console.",
            "inputSchema": {
                "type": "object",
                "required": ["actions"],
                "properties": {
                    "mode": {
                        "type": "string",
                        "enum": ["dry_run", "background", "drive"],
                        "description": "Optional per-call mode override; defaults to the current Console mode."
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
                                        "open_url", "open_app", "wait",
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
            let target = args
                .get("target")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| {
                    args.get("pid")
                        .and_then(|v| v.as_u64())
                        .map(|p| format!("pid:{p}"))
                });
            let draw_grid = args
                .get("draw_grid")
                .and_then(|v| v.as_bool())
                .unwrap_or(cfg.draw_grid);
            let include_ocr = args.get("include_ocr").and_then(|v| v.as_bool()).unwrap_or(true);
            let max_width = args
                .get("max_width")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32)
                .unwrap_or(cfg.max_width);

            let mut opts = ObserveOptions::default();
            opts.target = target;
            opts.max_width = max_width.clamp(480, 1920);
            opts.draw_grid = draw_grid;
            opts.draw_som = cfg.draw_som;
            opts.include_uia = true;
            opts.include_ocr = include_ocr;
            opts.force_ocr = include_ocr;
            opts.detect_icons = include_ocr && cfg.enable_onnx_vision;
            opts.jpeg_quality = cfg.jpeg_quality;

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
            let mode = args
                .get("mode")
                .and_then(|v| v.as_str())
                .and_then(parse_mode)
                .unwrap_or_else(|| state.lock().map(|s| s.mode).unwrap_or(Mode::Drive));

            let Some(arr) = args.get("actions").and_then(|v| v.as_array()) else {
                return tool_err("Missing `actions` array");
            };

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

            let action_summary = actions
                .iter()
                .map(|a| format!("{a:?}"))
                .collect::<Vec<_>>()
                .join(" ; ");

            let (rtx, rrx) = std::sync::mpsc::channel();
            let _ = tx.send(EngineCmd::ActBatch(mode, actions, rtx));
            match rrx.recv() {
                Ok(batch) => {
                    let elapsed = t0.elapsed().as_millis() as u64;
                    let all_ok = batch.results.iter().all(|r| r.ok);
                    let detail = serde_json::to_string_pretty(&batch).unwrap_or_default();
                    if let Ok(mut st) = state.lock() {
                        st.push_event(
                            "mcp",
                            "cua_act",
                            &format!("[{mode:?}] {}", truncate_chars(&action_summary, 72)),
                            all_ok,
                            elapsed,
                            &truncate_chars(&detail, 200),
                        );
                    }
                    json!({
                        "content": [{ "type": "text", "text": detail }],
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
    out.push_str(&format!(
        "Frame {}x{}px (screen region {:?}, frame_id={}, elapsed={}ms, foreground_elevated={})\n",
        obs.width, obs.height, obs.region, obs.frame_id, obs.elapsed_ms, obs.foreground_elevated
    ));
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
