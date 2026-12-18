//! Local HTTP API + Step Code MCP stdio server + embedded Web Console for `win-cua-core`.
//!
//! Modes:
//! - Standalone Web Console: `win-cua-server [127.0.0.1:18765]`
//! - Step Code / MCP Plugin: `win-cua-server --mcp [--port 18765]`
//!   Runs JSON-RPC 2.0 MCP over `stdio` while serving the live Web Console on
//!   `http://127.0.0.1:<port>` for embedding inside Step Code's right-hand Browser tab (`Ctrl+T`).

mod mcp;

use std::collections::VecDeque;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
use win_cua_core::{
    ActResult, Action, BatchActResult, DisplayInfo, Mode, ObserveOptions, ObserveTimings, OcrLine, SafetyStatus,
    TargetBinding, UiElement, WindowInfo,
};

const INDEX_HTML: &str = include_str!("index.html");
const DEFAULT_PORT: u16 = 18765;
const MAX_EVENTS: usize = 120;

#[derive(Clone, Serialize)]
pub struct ObserveHttpResponse {
    pub width: u32,
    pub height: u32,
    pub region: [i32; 4],
    pub frame_id: u64,
    pub changed: bool,
    pub target: Option<TargetBinding>,
    pub foreground_elevated: bool,
    pub elements: Vec<UiElement>,
    pub ocr_lines: Vec<OcrLine>,
    pub elapsed_ms: u64,
    pub timings: ObserveTimings,
    pub jpeg_base64: String,
}

#[derive(Clone, Serialize)]
pub struct ConsoleEvent {
    pub id: u64,
    pub ts_ms: u64,
    pub source: String,
    pub tool: String,
    pub summary: String,
    pub ok: bool,
    pub elapsed_ms: u64,
    pub detail: String,
}

pub struct ConsoleState {
    pub console_url: String,
    pub mode: Mode,
    pub mcp_connected: bool,
    pub client_name: String,
    pub latest_frame: Option<ObserveHttpResponse>,
    pub last_frame_updated_ms: u64,
    pub next_event_id: u64,
    pub events: VecDeque<ConsoleEvent>,
}

impl ConsoleState {
    fn new(console_url: String) -> Self {
        Self {
            console_url,
            mode: Mode::Drive,
            mcp_connected: false,
            client_name: String::new(),
            latest_frame: None,
            last_frame_updated_ms: 0,
            next_event_id: 1,
            events: VecDeque::with_capacity(MAX_EVENTS),
        }
    }

    pub fn push_event(
        &mut self,
        source: &str,
        tool: &str,
        summary: &str,
        ok: bool,
        elapsed_ms: u64,
        detail: &str,
    ) {
        let id = self.next_event_id;
        self.next_event_id += 1;
        if self.events.len() >= MAX_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(ConsoleEvent {
            id,
            ts_ms: now_ms(),
            source: source.to_string(),
            tool: tool.to_string(),
            summary: summary.to_string(),
            ok,
            elapsed_ms,
            detail: detail.to_string(),
        });
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Deserialize)]
struct InstantHttpRequest {
    task: String,
    #[serde(default)]
    mode: Mode,
}

#[derive(Serialize)]
struct InstantHttpResponse {
    matched: bool,
    label: String,
    elapsed_ms: u64,
    batch: Option<BatchActResult>,
}

#[derive(Deserialize)]
struct ActHttpRequest {
    #[serde(default)]
    mode: Option<Mode>,
    action: Action,
}

#[derive(Deserialize)]
struct BatchActHttpRequest {
    #[serde(default)]
    mode: Option<Mode>,
    actions: Vec<Action>,
}

#[derive(Deserialize)]
struct ModeHttpRequest {
    mode: Mode,
}

pub enum EngineCmd {
    Status(Sender<SafetyStatus>),
    ResetStop(Sender<SafetyStatus>),
    ReleaseCapture(Sender<bool>),
    HasActiveCapture(Sender<bool>),
    VisionStatus(Sender<serde_json::Value>),
    Displays(Sender<Vec<DisplayInfo>>),
    Windows(Sender<Vec<WindowInfo>>),
    Observe(ObserveOptions, Sender<Result<ObserveHttpResponse, String>>),
    InspectRegion([i32; 4], Sender<Result<ObserveHttpResponse, String>>),
    Act(Mode, Action, Sender<ActResult>),
    ActBatch(Mode, Vec<Action>, Sender<BatchActResult>),
}

#[cfg(windows)]
fn spawn_engine() -> Result<Sender<EngineCmd>, String> {
    let (tx, rx) = mpsc::channel::<EngineCmd>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();

    std::thread::Builder::new()
        .name("win-cua-engine".into())
        .spawn(move || {
            let mut engine = match win_cua_core::WinCuaEngine::new() {
                Ok(e) => {
                    let _ = ready_tx.send(Ok(()));
                    e
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };

            while let Ok(cmd) = rx.recv() {
                match cmd {
                    EngineCmd::Status(reply) => {
                        let _ = reply.send(engine.safety_status());
                    }
                    EngineCmd::ResetStop(reply) => {
                        engine.reset_emergency_stop();
                        let _ = reply.send(engine.safety_status());
                    }
                    EngineCmd::ReleaseCapture(reply) => {
                        engine.release_capture();
                        let _ = reply.send(true);
                    }
                    EngineCmd::HasActiveCapture(reply) => {
                        let _ = reply.send(engine.has_active_capture());
                    }
                    EngineCmd::VisionStatus(reply) => {
                        let v = serde_json::to_value(engine.vision_status()).unwrap_or_default();
                        let _ = reply.send(v);
                    }
                    EngineCmd::Displays(reply) => {
                        let _ = reply.send(engine.displays());
                    }
                    EngineCmd::Windows(reply) => {
                        let _ = reply.send(engine.windows());
                    }
                    EngineCmd::Observe(opts, reply) => {
                        let res = engine.observe(&opts).map(|o| ObserveHttpResponse {
                            width: o.width,
                            height: o.height,
                            region: o.region,
                            frame_id: o.frame_id,
                            changed: o.changed,
                            target: o.target,
                            foreground_elevated: o.foreground_elevated,
                            elements: o.elements,
                            ocr_lines: o.ocr_lines,
                            elapsed_ms: o.elapsed_ms,
                            timings: o.timings,
                            jpeg_base64: base64::engine::general_purpose::STANDARD.encode(&o.jpeg),
                        });
                        let _ = reply.send(res);
                    }
                    EngineCmd::InspectRegion(frame_rect, reply) => {
                        let screen_roi = engine.frame_rect_to_screen(frame_rect);
                        let mut opts = ObserveOptions::default();
                        opts.roi = Some(screen_roi);
                        opts.max_width = 1280;
                        opts.draw_grid = false;
                        opts.draw_som = false;
                        opts.include_uia = false;
                        opts.include_ocr = true;
                        opts.force_ocr = true;
                        opts.jpeg_quality = 0.85;
                        let res = engine.observe(&opts).map(|o| ObserveHttpResponse {
                            width: o.width,
                            height: o.height,
                            region: o.region,
                            frame_id: o.frame_id,
                            changed: o.changed,
                            target: o.target,
                            foreground_elevated: o.foreground_elevated,
                            elements: o.elements,
                            ocr_lines: o.ocr_lines,
                            elapsed_ms: o.elapsed_ms,
                            timings: o.timings,
                            jpeg_base64: base64::engine::general_purpose::STANDARD.encode(&o.jpeg),
                        });
                        let _ = reply.send(res);
                    }
                    EngineCmd::Act(mode, action, reply) => {
                        let _ = reply.send(engine.act(mode, &action));
                    }
                    EngineCmd::ActBatch(mode, actions, reply) => {
                        let _ = reply.send(engine.act_batch(mode, &actions));
                    }
                }
            }
        })
        .map_err(|e| format!("failed to spawn engine thread: {e}"))?;

    ready_rx
        .recv()
        .map_err(|_| "engine thread exited during startup".to_string())??;
    Ok(tx)
}

#[cfg(not(windows))]
fn spawn_engine() -> Result<Sender<EngineCmd>, String> {
    Err("win-cua-server requires Windows".into())
}

fn json_response<T: Serialize>(status: u16, body: &T) -> Response<std::io::Cursor<Vec<u8>>> {
    let data = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    Response::from_data(data)
        .with_status_code(StatusCode(status))
        .with_header(Header::from_bytes("Content-Type", "application/json; charset=utf-8").unwrap())
        .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap())
}

fn err_response(status: u16, msg: impl Into<String>) -> Response<std::io::Cursor<Vec<u8>>> {
    json_response(status, &serde_json::json!({ "error": msg.into() }))
}

fn read_body(req: &mut Request) -> Result<String, String> {
    let mut s = String::new();
    req.as_reader()
        .read_to_string(&mut s)
        .map_err(|e| format!("read body: {e}"))?;
    Ok(s)
}

fn query_param(url: &str, key: &str) -> Option<u64> {
    let qs = url.split('?').nth(1)?;
    for pair in qs.split('&') {
        let mut it = pair.splitn(2, '=');
        if it.next()? == key {
            return it.next()?.parse::<u64>().ok();
        }
    }
    None
}

fn handle(mut req: Request, tx: &Sender<EngineCmd>, state: &Arc<Mutex<ConsoleState>>) {
    let full_url = req.url().to_string();
    let url = full_url.split('?').next().unwrap_or("/").to_string();
    let method = req.method().clone();

    let resp = match (method, url.as_str()) {
        (Method::Get, "/") => Response::from_string(INDEX_HTML)
            .with_header(Header::from_bytes("Content-Type", "text/html; charset=utf-8").unwrap())
            .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap()),

        (Method::Get, "/api/state") => {
            let since_event = query_param(&full_url, "since").unwrap_or(0);
            let known_frame_ts = query_param(&full_url, "frame_ts").unwrap_or(0);

            let (rtx, rrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::Status(rtx));
            let safety = rrx.recv().ok();

            let (ctx, crx) = mpsc::channel();
            let _ = tx.send(EngineCmd::HasActiveCapture(ctx));
            let active_capture = crx.recv().unwrap_or(false);

            let (vtx, vrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::VisionStatus(vtx));
            let vision = vrx.recv().ok();

            let body = if let Ok(st) = state.lock() {
                let new_events: Vec<&ConsoleEvent> = st
                    .events
                    .iter()
                    .filter(|e| e.id > since_event)
                    .collect();
                let include_frame = st.last_frame_updated_ms > known_frame_ts;
                serde_json::json!({
                    "console_url": st.console_url,
                    "mode": st.mode,
                    "mcp_connected": st.mcp_connected,
                    "client_name": st.client_name,
                    "safety": safety,
                    "active_capture": active_capture,
                    "vision": vision,
                    "frame_ts": st.last_frame_updated_ms,
                    "latest_frame": if include_frame { st.latest_frame.as_ref() } else { None },
                    "events": new_events,
                })
            } else {
                serde_json::json!({ "error": "state lock poisoned" })
            };
            json_response(200, &body)
        }

        (Method::Post, "/api/mode") => {
            let body = read_body(&mut req).unwrap_or_default();
            match serde_json::from_str::<ModeHttpRequest>(&body) {
                Ok(parsed) => {
                    if let Ok(mut st) = state.lock() {
                        st.mode = parsed.mode;
                        st.push_event(
                            "ui",
                            "set_mode",
                            &format!("控制台切换模式 -> {:?}", parsed.mode),
                            true,
                            0,
                            "",
                        );
                    }
                    json_response(200, &serde_json::json!({ "ok": true, "mode": parsed.mode }))
                }
                Err(e) => err_response(400, format!("invalid json: {e}")),
            }
        }

        (Method::Post, "/api/release_capture") => {
            let (rtx, rrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::ReleaseCapture(rtx));
            let _ = rrx.recv();
            if let Ok(mut st) = state.lock() {
                st.push_event("ui", "release_capture", "手动释放采屏会话", true, 0, "");
            }
            json_response(200, &serde_json::json!({ "ok": true }))
        }

        (Method::Get, "/api/status") => {
            let (rtx, rrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::Status(rtx));
            match rrx.recv() {
                Ok(s) => json_response(200, &s),
                Err(_) => err_response(500, "engine channel closed"),
            }
        }

        (Method::Post, "/api/reset_stop") => {
            let (rtx, rrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::ResetStop(rtx));
            match rrx.recv() {
                Ok(s) => {
                    if let Ok(mut st) = state.lock() {
                        st.push_event("ui", "reset_stop", "解除 Esc×2 急停锁定", true, 0, "");
                    }
                    json_response(200, &s)
                }
                Err(_) => err_response(500, "engine channel closed"),
            }
        }

        (Method::Get, "/api/displays") => {
            let (rtx, rrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::Displays(rtx));
            match rrx.recv() {
                Ok(d) => json_response(200, &d),
                Err(_) => err_response(500, "engine channel closed"),
            }
        }

        (Method::Get, "/api/windows") => {
            let (rtx, rrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::Windows(rtx));
            match rrx.recv() {
                Ok(w) => json_response(200, &w),
                Err(_) => err_response(500, "engine channel closed"),
            }
        }

        (Method::Post, "/api/observe") => {
            let body = read_body(&mut req).unwrap_or_default();
            let opts: ObserveOptions = if body.trim().is_empty() {
                ObserveOptions::default()
            } else {
                match serde_json::from_str(&body) {
                    Ok(o) => o,
                    Err(e) => {
                        let _ = req.respond(err_response(400, format!("invalid json: {e}")));
                        return;
                    }
                }
            };
            let (rtx, rrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::Observe(opts, rtx));
            match rrx.recv() {
                Ok(Ok(res)) => {
                    if let Ok(mut st) = state.lock() {
                        st.latest_frame = Some(res.clone());
                        st.last_frame_updated_ms = now_ms();
                        st.push_event(
                            "ui",
                            "observe",
                            &format!(
                                "手动采屏 · {} 控件 / {} OCR",
                                res.elements.len(),
                                res.ocr_lines.len()
                            ),
                            true,
                            res.elapsed_ms,
                            "",
                        );
                    }
                    json_response(200, &res)
                }
                Ok(Err(e)) => err_response(500, e),
                Err(_) => err_response(500, "engine channel closed"),
            }
        }

        (Method::Post, "/api/act") => {
            let body = match read_body(&mut req) {
                Ok(b) => b,
                Err(e) => {
                    let _ = req.respond(err_response(400, e));
                    return;
                }
            };
            let parsed: ActHttpRequest = match serde_json::from_str(&body) {
                Ok(p) => p,
                Err(e) => {
                    let _ = req.respond(err_response(400, format!("invalid json: {e}")));
                    return;
                }
            };
            let mode = parsed
                .mode
                .unwrap_or_else(|| state.lock().map(|s| s.mode).unwrap_or(Mode::Drive));
            let label = format!("[{mode:?}] {:?}", parsed.action);
            let t0 = std::time::Instant::now();
            let (rtx, rrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::Act(mode, parsed.action, rtx));
            match rrx.recv() {
                Ok(res) => {
                    if let Ok(mut st) = state.lock() {
                        st.push_event(
                            "ui",
                            "act",
                            &label,
                            res.ok,
                            t0.elapsed().as_millis() as u64,
                            &res.message,
                        );
                    }
                    json_response(200, &res)
                }
                Err(_) => err_response(500, "engine channel closed"),
            }
        }

        (Method::Post, "/api/act_batch") => {
            let body = match read_body(&mut req) {
                Ok(b) => b,
                Err(e) => {
                    let _ = req.respond(err_response(400, e));
                    return;
                }
            };
            let parsed: BatchActHttpRequest = match serde_json::from_str(&body) {
                Ok(p) => p,
                Err(e) => {
                    let _ = req.respond(err_response(400, format!("invalid json: {e}")));
                    return;
                }
            };
            let mode = parsed
                .mode
                .unwrap_or_else(|| state.lock().map(|s| s.mode).unwrap_or(Mode::Drive));
            let (rtx, rrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::ActBatch(mode, parsed.actions, rtx));
            match rrx.recv() {
                Ok(res) => json_response(200, &res),
                Err(_) => err_response(500, "engine channel closed"),
            }
        }

        (Method::Post, "/api/instant") => {
            let t0 = std::time::Instant::now();
            let body = match read_body(&mut req) {
                Ok(b) => b,
                Err(e) => {
                    let _ = req.respond(err_response(400, e));
                    return;
                }
            };
            let parsed: InstantHttpRequest = match serde_json::from_str(&body) {
                Ok(p) => p,
                Err(e) => {
                    let _ = req.respond(err_response(400, format!("invalid json: {e}")));
                    return;
                }
            };
            let Some(plan) = win_cua_core::instant::match_instant(&parsed.task) else {
                let _ = req.respond(json_response(
                    200,
                    &InstantHttpResponse {
                        matched: false,
                        label: String::new(),
                        elapsed_ms: t0.elapsed().as_millis() as u64,
                        batch: None,
                    },
                ));
                return;
            };
            let (rtx, rrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::ActBatch(parsed.mode, plan.actions, rtx));
            match rrx.recv() {
                Ok(batch) => json_response(
                    200,
                    &InstantHttpResponse {
                        matched: true,
                        label: plan.label,
                        elapsed_ms: t0.elapsed().as_millis() as u64,
                        batch: Some(batch),
                    },
                ),
                Err(_) => err_response(500, "engine channel closed"),
            }
        }

        _ => err_response(404, "not found"),
    };

    let _ = req.respond(resp);
}

fn bind_http_with_fallback(preferred_port: u16) -> Result<(Server, String), String> {
    for offset in 0..16u16 {
        let port = preferred_port.saturating_add(offset);
        let addr = format!("127.0.0.1:{port}");
        if let Ok(srv) = Server::http(&addr) {
            return Ok((srv, format!("http://{addr}")));
        }
    }
    Err(format!(
        "failed to bind any port in {preferred_port}..{}",
        preferred_port.saturating_add(16)
    ))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut mcp_mode = false;
    let mut port = DEFAULT_PORT;
    let mut explicit_addr: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--mcp" => mcp_mode = true,
            "--port" => {
                if let Some(p) = args.get(i + 1).and_then(|s| s.parse::<u16>().ok()) {
                    port = p;
                    i += 1;
                }
            }
            other if !other.starts_with('-') => {
                explicit_addr = Some(other.to_string());
            }
            _ => {}
        }
        i += 1;
    }

    let tx = match spawn_engine() {
        Ok(tx) => tx,
        Err(e) => {
            eprintln!("Failed to initialize win-cua engine: {e}");
            std::process::exit(1);
        }
    };

    if mcp_mode {
        let (server, console_url) = match bind_http_with_fallback(port) {
            Ok(pair) => pair,
            Err(e) => {
                eprintln!("[opencua-mcp] warning: Web Console unavailable ({e})");
                let state = Arc::new(Mutex::new(ConsoleState::new(String::new())));
                mcp::run_mcp_stdio(tx, state);
                return;
            }
        };

        eprintln!("[opencua-mcp] Web Console ready at {console_url}");
        let state = Arc::new(Mutex::new(ConsoleState::new(console_url)));
        if let Ok(mut st) = state.lock() {
            let url = st.console_url.clone();
            st.push_event(
                "sys",
                "startup",
                "OpenCUA MCP 服务与右侧控制台已启动",
                true,
                0,
                &url,
            );
        }

        let http_tx = tx.clone();
        let http_state = Arc::clone(&state);
        std::thread::Builder::new()
            .name("win-cua-console-http".into())
            .spawn(move || {
                for req in server.incoming_requests() {
                    handle(req, &http_tx, &http_state);
                }
            })
            .expect("spawn http console thread");

        // Blocking MCP stdio loop on main thread.
        mcp::run_mcp_stdio(tx, state);
        return;
    }

    // Legacy standalone HTTP console mode
    let addr = explicit_addr.unwrap_or_else(|| format!("127.0.0.1:{port}"));
    let server = match Server::http(&addr) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Failed to bind http://{addr}: {e}");
            std::process::exit(1);
        }
    };
    let state = Arc::new(Mutex::new(ConsoleState::new(format!("http://{addr}"))));
    println!("win-cua-server listening on http://{addr}");
    println!("Press Esc twice anywhere to trigger emergency stop.");

    for req in server.incoming_requests() {
        handle(req, &tx, &state);
    }
}
