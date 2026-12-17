//! Local HTTP API + embedded Web Debug Console for `win-cua-core`.
//!
//! Architecture:
//! - One dedicated OS thread owns `WinCuaEngine` (COM MTA + WGC + UIA).
//! - `tiny_http` serves `127.0.0.1:18765` and dispatches commands over `mpsc::channel`.

use std::sync::mpsc::{self, Sender};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
use win_cua_core::{
    ActResult, Action, BatchActResult, DisplayInfo, Mode, ObserveOptions, ObserveTimings, OcrLine, SafetyStatus,
    TargetBinding, UiElement, WindowInfo,
};

const INDEX_HTML: &str = include_str!("index.html");
const DEFAULT_ADDR: &str = "127.0.0.1:18765";

#[derive(Serialize)]
struct ObserveHttpResponse {
    width: u32,
    height: u32,
    region: [i32; 4],
    frame_id: u64,
    changed: bool,
    target: Option<TargetBinding>,
    foreground_elevated: bool,
    elements: Vec<UiElement>,
    ocr_lines: Vec<OcrLine>,
    elapsed_ms: u64,
    timings: ObserveTimings,
    jpeg_base64: String,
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
    mode: Mode,
    action: Action,
}

#[derive(Deserialize)]
struct BatchActHttpRequest {
    #[serde(default)]
    mode: Mode,
    actions: Vec<Action>,
}

enum EngineCmd {
    Status(Sender<SafetyStatus>),
    ResetStop(Sender<SafetyStatus>),
    Displays(Sender<Vec<DisplayInfo>>),
    Windows(Sender<Vec<WindowInfo>>),
    Observe(ObserveOptions, Sender<Result<ObserveHttpResponse, String>>),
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

fn handle(mut req: Request, tx: &Sender<EngineCmd>) {
    let url = req.url().split('?').next().unwrap_or("/").to_string();
    let method = req.method().clone();

    let resp = match (method, url.as_str()) {
        (Method::Get, "/") => Response::from_string(INDEX_HTML)
            .with_header(Header::from_bytes("Content-Type", "text/html; charset=utf-8").unwrap()),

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
                Ok(s) => json_response(200, &s),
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
                Ok(Ok(res)) => json_response(200, &res),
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
            let (rtx, rrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::Act(parsed.mode, parsed.action, rtx));
            match rrx.recv() {
                Ok(res) => json_response(200, &res),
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
            let (rtx, rrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::ActBatch(parsed.mode, parsed.actions, rtx));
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

fn main() {
    let addr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| DEFAULT_ADDR.to_string());

    let tx = match spawn_engine() {
        Ok(tx) => tx,
        Err(e) => {
            eprintln!("Failed to initialize win-cua engine: {e}");
            std::process::exit(1);
        }
    };

    let server = match Server::http(&addr) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Failed to bind http://{addr}: {e}");
            std::process::exit(1);
        }
    };

    println!("win-cua-server listening on http://{addr}");
    println!("Press Esc twice anywhere to trigger emergency stop.");

    for req in server.incoming_requests() {
        handle(req, &tx);
    }
}
