//! Local HTTP API + Step Code MCP stdio server + embedded Web Console for `win-cua-core`.
//!
//! Modes:
//! - Standalone Web Console: `win-cua-server [127.0.0.1:18765]`
//! - Step Code / MCP Plugin: `win-cua-server --mcp [--port 18765]`
//!   Runs JSON-RPC 2.0 MCP over `stdio` while serving the live Web Console on
//!   `http://127.0.0.1:<port>` for embedding inside Step Code's right-hand Browser tab (`Ctrl+T`).

mod mcp;
mod trace;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
use win_cua_core::notebook::TaskNotebook;
use win_cua_core::{
    ActResult, Action, BatchActResult, DisplayInfo, Mode, ObserveOptions, ObserveResult, ObserveTimings, OcrLine,
    SafetyStatus, TargetBinding, UiElement, WindowInfo,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub click_marker: Option<[i32; 2]>,
    pub elapsed_ms: u64,
    pub timings: ObserveTimings,
    pub jpeg_base64: String,
}

impl ObserveHttpResponse {
    fn from_result(o: ObserveResult) -> Self {
        Self {
            width: o.width,
            height: o.height,
            region: o.region,
            frame_id: o.frame_id,
            changed: o.changed,
            target: o.target,
            foreground_elevated: o.foreground_elevated,
            elements: o.elements,
            ocr_lines: o.ocr_lines,
            click_marker: o.click_marker,
            elapsed_ms: o.elapsed_ms,
            timings: o.timings,
            jpeg_base64: base64::engine::general_purpose::STANDARD.encode(&o.jpeg),
        }
    }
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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct CuaSettings {
    pub default_mode: Mode,
    /// Release WGC capture immediately after each observe/inspect so the Windows yellow border disappears.
    pub auto_release_capture: bool,
    pub max_width: u32,
    pub jpeg_quality: f32,
    pub draw_grid: bool,
    pub draw_som: bool,
    /// Overlay a red-white crosshair on the post-action frame showing where the previous click landed.
    pub draw_last_click: bool,
    pub enable_onnx_vision: bool,
    /// When true, MCP `cua_act` waits for UI settle and returns the fresh screenshot atomically (halves round-trips).
    pub act_return_screenshot: bool,
    /// When true, automatically captures ONLY the focused target window (e.g. WeChat) for 4x sharper Chinese text
    /// and zero Step Code infinite-mirror distraction.
    pub auto_window_capture: bool,
    pub act_settle_ms: u64,
    pub poll_interval_ms: u64,
}

impl Default for CuaSettings {
    fn default() -> Self {
        Self {
            default_mode: Mode::Drive,
            auto_release_capture: true,
            max_width: 1280,
            jpeg_quality: 0.82,
            draw_grid: true,
            draw_som: false,
            draw_last_click: true,
            enable_onnx_vision: true,
            act_return_screenshot: true,
            auto_window_capture: true,
            act_settle_ms: 250,
            poll_interval_ms: 700,
        }
    }
}

impl CuaSettings {
    pub fn sanitized(mut self) -> Self {
        self.max_width = self.max_width.clamp(480, 1920);
        self.jpeg_quality = self.jpeg_quality.clamp(0.45, 0.95);
        self.act_settle_ms = self.act_settle_ms.min(3000);
        self.poll_interval_ms = self.poll_interval_ms.clamp(350, 5000);
        self
    }

    /// Single source of truth for building `ObserveOptions` from persisted `CuaSettings` with optional overrides.
    pub fn to_observe_options(
        &self,
        target: Option<String>,
        include_ocr: bool,
        draw_grid: Option<bool>,
        max_width: Option<u32>,
    ) -> ObserveOptions {
        let mut opts = ObserveOptions::default();
        opts.target = target;
        opts.max_width = max_width.unwrap_or(self.max_width).clamp(480, 1920);
        opts.draw_grid = draw_grid.unwrap_or(self.draw_grid);
        opts.draw_som = self.draw_som;
        opts.draw_last_click = self.draw_last_click;
        opts.include_uia = true;
        opts.include_ocr = include_ocr;
        opts.force_ocr = include_ocr;
        opts.detect_icons = include_ocr && self.enable_onnx_vision;
        opts.jpeg_quality = self.jpeg_quality;
        opts
    }

    pub fn config_path() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("WinCUA").join("server_settings.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(parsed) = serde_json::from_str::<CuaSettings>(&raw) {
                return parsed.sanitized();
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create config dir: {e}"))?;
        }
        let body = serde_json::to_string_pretty(self).map_err(|e| format!("serialize settings: {e}"))?;
        std::fs::write(&path, body).map_err(|e| format!("write settings: {e}"))
    }
}

pub fn notebook_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("WinCUA").join("plugin_notebook.json")
}

pub fn load_notebook() -> TaskNotebook {
    let p = notebook_path();
    if let Ok(raw) = std::fs::read_to_string(&p) {
        if let Ok(nb) = serde_json::from_str::<TaskNotebook>(&raw) {
            return nb;
        }
    }
    TaskNotebook::default()
}

pub fn save_notebook(nb: &TaskNotebook) {
    let p = notebook_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(body) = serde_json::to_string_pretty(nb) {
        let _ = std::fs::write(&p, body);
    }
}

pub struct ConsoleState {
    pub console_url: String,
    pub mode: Mode,
    pub settings: CuaSettings,
    pub notebook: TaskNotebook,
    pub notebook_rev: u64,
    pub tracer: trace::McpTracer,
    pub active_capture_target: Option<String>,
    pub cached_vision: Option<serde_json::Value>,
    pub started_at: Instant,
    pub total_mcp_calls: u64,
    pub mcp_connected: bool,
    pub client_name: String,
    pub latest_frame: Option<ObserveHttpResponse>,
    pub last_frame_updated_ms: u64,
    pub next_event_id: u64,
    pub events: VecDeque<ConsoleEvent>,
}

impl ConsoleState {
    fn new(console_url: String, cached_vision: Option<serde_json::Value>) -> Self {
        let settings = CuaSettings::load();
        let mode = settings.default_mode;
        let notebook = load_notebook();
        Self {
            console_url,
            mode,
            settings,
            notebook,
            notebook_rev: 1,
            tracer: trace::McpTracer::new(),
            active_capture_target: None,
            cached_vision,
            started_at: Instant::now(),
            total_mcp_calls: 0,
            mcp_connected: false,
            client_name: String::new(),
            latest_frame: None,
            last_frame_updated_ms: 0,
            next_event_id: 1,
            events: VecDeque::with_capacity(MAX_EVENTS),
        }
    }

    pub fn bump_notebook(&mut self) {
        self.notebook_rev = self.notebook_rev.saturating_add(1);
        save_notebook(&self.notebook);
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

#[derive(Deserialize)]
struct NotebookToggleReq {
    id: usize,
    done: bool,
}

#[derive(Deserialize)]
struct NotebookNoteReq {
    text: String,
}

pub enum EngineCmd {
    Status(Sender<SafetyStatus>),
    ResetStop(Sender<SafetyStatus>),
    ReleaseCapture(Sender<bool>),
    VisionStatus(Sender<serde_json::Value>),
    ReloadVision(Sender<serde_json::Value>),
    Displays(Sender<Vec<DisplayInfo>>),
    Windows(Sender<Vec<WindowInfo>>),
    Observe(ObserveOptions, Sender<Result<ObserveHttpResponse, String>>),
    InspectRegion([i32; 4], Sender<Result<ObserveHttpResponse, String>>),
    Act(Mode, Action, Sender<ActResult>),
    ActBatch(Mode, Vec<Action>, Sender<BatchActResult>),
    /// Atomic MCP Act + smart UI settle + post-action Observe (with click crosshair) + optional auto-release.
    ActAndObserve {
        mode: Mode,
        actions: Vec<Action>,
        observe_opts: Option<ObserveOptions>,
        settle_ms: u64,
        auto_release: bool,
        reply: Sender<(BatchActResult, Option<Result<ObserveHttpResponse, String>>)>,
    },
}

#[cfg(windows)]
fn spawn_engine(active_capture: Arc<AtomicBool>) -> Result<(Sender<EngineCmd>, serde_json::Value), String> {
    let (tx, rx) = mpsc::channel::<EngineCmd>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<serde_json::Value, String>>();

    std::thread::Builder::new()
        .name("win-cua-engine".into())
        .spawn(move || {
            let mut engine = match win_cua_core::WinCuaEngine::new() {
                Ok(e) => {
                    let initial_vis = serde_json::to_value(e.vision_status()).unwrap_or_default();
                    let _ = ready_tx.send(Ok(initial_vis));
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
                        active_capture.store(false, Ordering::Relaxed);
                        let _ = reply.send(true);
                    }
                    EngineCmd::VisionStatus(reply) => {
                        let v = serde_json::to_value(engine.vision_status()).unwrap_or_default();
                        let _ = reply.send(v);
                    }
                    EngineCmd::ReloadVision(reply) => {
                        let v = serde_json::to_value(engine.reload_vision_models()).unwrap_or_default();
                        let _ = reply.send(v);
                    }
                    EngineCmd::Displays(reply) => {
                        let _ = reply.send(engine.displays());
                    }
                    EngineCmd::Windows(reply) => {
                        let _ = reply.send(engine.windows());
                    }
                    EngineCmd::Observe(opts, reply) => {
                        let res = engine.observe(&opts).map(ObserveHttpResponse::from_result);
                        active_capture.store(engine.has_active_capture(), Ordering::Relaxed);
                        let _ = reply.send(res);
                    }
                    EngineCmd::InspectRegion(frame_rect, reply) => {
                        let screen_roi = engine.frame_rect_to_screen(frame_rect);
                        let mut opts = ObserveOptions::default();
                        opts.roi = Some(screen_roi);
                        opts.max_width = 1280;
                        opts.draw_grid = false;
                        opts.draw_som = false;
                        opts.draw_last_click = false;
                        opts.include_uia = false;
                        opts.include_ocr = true;
                        opts.force_ocr = true;
                        opts.jpeg_quality = 0.85;
                        let res = engine.observe(&opts).map(ObserveHttpResponse::from_result);
                        active_capture.store(engine.has_active_capture(), Ordering::Relaxed);
                        let _ = reply.send(res);
                    }
                    EngineCmd::Act(mode, action, reply) => {
                        let _ = reply.send(engine.act(mode, &action));
                    }
                    EngineCmd::ActBatch(mode, actions, reply) => {
                        let _ = reply.send(engine.act_batch(mode, &actions));
                    }
                    EngineCmd::ActAndObserve {
                        mode,
                        actions,
                        observe_opts,
                        settle_ms,
                        auto_release,
                        reply,
                    } => {
                        let batch = engine.act_batch(mode, &actions);
                        let obs_opt = if let Some(opts) = observe_opts {
                            if mode != Mode::DryRun && batch.completed > 0 {
                                let has_launch = actions
                                    .iter()
                                    .any(|a| matches!(a, Action::OpenUrl { .. } | Action::OpenApp { .. }));
                                let has_explicit_wait = actions.iter().any(|a| matches!(a, Action::Wait { .. }));
                                let wait_ms = if has_launch && !has_explicit_wait {
                                    settle_ms.max(850)
                                } else {
                                    settle_ms
                                };
                                if wait_ms > 0 {
                                    if engine.has_active_capture() {
                                        let _ = engine.wait_for_screen_change(wait_ms);
                                        // Brief extra settle for CSS/paint transitions after first frame diff
                                        std::thread::sleep(std::time::Duration::from_millis(80));
                                    } else {
                                        std::thread::sleep(std::time::Duration::from_millis(wait_ms));
                                    }
                                }
                                let obs_res = match engine.observe(&opts) {
                                    Ok(o) => Ok(ObserveHttpResponse::from_result(o)),
                                    Err(_) if opts.target.is_some() => {
                                        // Graceful fallback to full screen if window-scoped capture couldn't bind yet.
                                        let mut fallback_opts = opts.clone();
                                        fallback_opts.target = None;
                                        engine.observe(&fallback_opts).map(ObserveHttpResponse::from_result)
                                    }
                                    Err(e) => Err(e),
                                };
                                if auto_release {
                                    engine.release_capture();
                                }
                                active_capture.store(engine.has_active_capture(), Ordering::Relaxed);
                                Some(obs_res)
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        let _ = reply.send((batch, obs_opt));
                    }
                }
            }
        })
        .map_err(|e| format!("failed to spawn engine thread: {e}"))?;

    let initial_vision = ready_rx
        .recv()
        .map_err(|_| "engine thread exited during startup".to_string())??;
    Ok((tx, initial_vision))
}

#[cfg(not(windows))]
fn spawn_engine(_active_capture: Arc<AtomicBool>) -> Result<(Sender<EngineCmd>, serde_json::Value), String> {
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

fn handle(
    mut req: Request,
    tx: &Sender<EngineCmd>,
    state: &Arc<Mutex<ConsoleState>>,
    active_capture: &Arc<AtomicBool>,
) {
    let full_url = req.url().to_string();
    let url = full_url.split('?').next().unwrap_or("/").to_string();
    let method = req.method().clone();

    let resp = match (method, url.as_str()) {
        (Method::Get, "/") => Response::from_string(INDEX_HTML)
            .with_header(Header::from_bytes("Content-Type", "text/html; charset=utf-8").unwrap())
            .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap()),

        (Method::Get, "/api/state") => {
            // Lock-free / non-blocking telemetry: reads atomic safety & capture flags directly
            // without queueing behind long-running ONNX/WGC engine calls (<0.2ms latency!).
            let since_event = query_param(&full_url, "since").unwrap_or(0);
            let known_frame_ts = query_param(&full_url, "frame_ts").unwrap_or(0);
            let known_nb_rev = query_param(&full_url, "nb_rev").unwrap_or(0);

            #[cfg(windows)]
            let safety = Some(win_cua_core::monitor::safety_status());
            #[cfg(not(windows))]
            let safety: Option<SafetyStatus> = None;

            let is_capturing = active_capture.load(Ordering::Relaxed);

            let body = if let Ok(st) = state.lock() {
                let new_events: Vec<&ConsoleEvent> = st
                    .events
                    .iter()
                    .filter(|e| e.id > since_event)
                    .collect();
                let include_frame = st.last_frame_updated_ms > known_frame_ts;
                let include_nb = st.notebook_rev > known_nb_rev;
                serde_json::json!({
                    "version": "0.3.2-beta",
                    "pid": std::process::id(),
                    "uptime_s": st.started_at.elapsed().as_secs(),
                    "total_mcp_calls": st.total_mcp_calls,
                    "console_url": st.console_url,
                    "mode": st.mode,
                    "settings": st.settings,
                    "settings_path": CuaSettings::config_path().to_string_lossy(),
                    "trace_path": st.tracer.trace_path(),
                    "active_capture_target": st.active_capture_target,
                    "notebook_rev": st.notebook_rev,
                    "notebook": if include_nb { Some(&st.notebook) } else { None },
                    "mcp_connected": st.mcp_connected,
                    "client_name": st.client_name,
                    "safety": safety,
                    "active_capture": is_capturing,
                    "vision": st.cached_vision,
                    "frame_ts": st.last_frame_updated_ms,
                    "latest_frame": if include_frame { st.latest_frame.as_ref() } else { None },
                    "events": new_events,
                })
            } else {
                serde_json::json!({ "error": "state lock poisoned" })
            };
            json_response(200, &body)
        }

        (Method::Get, "/api/trace") => {
            let limit = query_param(&full_url, "limit").unwrap_or(40) as usize;
            if let Ok(st) = state.lock() {
                json_response(
                    200,
                    &serde_json::json!({
                        "trace_path": st.tracer.trace_path(),
                        "packets": st.tracer.recent(limit),
                    }),
                )
            } else {
                err_response(500, "state lock poisoned")
            }
        }

        (Method::Post, "/api/trace/clear") => {
            if let Ok(mut st) = state.lock() {
                st.tracer.clear();
                json_response(200, &serde_json::json!({ "ok": true }))
            } else {
                err_response(500, "state lock poisoned")
            }
        }

        (Method::Post, "/api/events/clear") => {
            if let Ok(mut st) = state.lock() {
                st.events.clear();
                json_response(200, &serde_json::json!({ "ok": true }))
            } else {
                err_response(500, "state lock poisoned")
            }
        }

        (Method::Post, "/api/reload_vision") => {
            let (vtx, vrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::ReloadVision(vtx));
            match vrx.recv() {
                Ok(vis) => {
                    if let Ok(mut st) = state.lock() {
                        st.cached_vision = Some(vis.clone());
                        let ready = vis.get("ready_all").and_then(|v| v.as_bool()).unwrap_or(false);
                        st.push_event(
                            "ui",
                            "reload_vision",
                            if ready { "已重载端侧 ONNX 模型（全部就绪）" } else { "已检查端侧视觉（WinRT OCR）" },
                            true,
                            0,
                            "",
                        );
                    }
                    json_response(200, &serde_json::json!({ "ok": true, "vision": vis }))
                }
                Err(_) => err_response(500, "engine channel closed"),
            }
        }

        (Method::Post, "/api/notebook/clear") => {
            if let Ok(mut st) = state.lock() {
                st.notebook.reset("");
                st.bump_notebook();
                st.push_event("ui", "notebook", "已清空任务清单与笔记", true, 0, "");
                json_response(200, &serde_json::json!({ "ok": true, "notebook": st.notebook }))
            } else {
                err_response(500, "state lock poisoned")
            }
        }

        (Method::Post, "/api/notebook/toggle") => {
            let body = read_body(&mut req).unwrap_or_default();
            match serde_json::from_str::<NotebookToggleReq>(&body) {
                Ok(parsed) => {
                    if let Ok(mut st) = state.lock() {
                        let ok = st.notebook.set_checked(parsed.id, parsed.done);
                        st.bump_notebook();
                        json_response(200, &serde_json::json!({ "ok": ok, "notebook": st.notebook }))
                    } else {
                        err_response(500, "state lock poisoned")
                    }
                }
                Err(e) => err_response(400, format!("invalid json: {e}")),
            }
        }

        (Method::Post, "/api/notebook/note") => {
            let body = read_body(&mut req).unwrap_or_default();
            match serde_json::from_str::<NotebookNoteReq>(&body) {
                Ok(parsed) => {
                    if let Ok(mut st) = state.lock() {
                        if let Some(id) = st.notebook.add_note(None, &parsed.text) {
                            st.bump_notebook();
                            st.push_event("ui", "notebook", &format!("手动添加笔记 #{id}"), true, 0, "");
                        }
                        json_response(200, &serde_json::json!({ "ok": true, "notebook": st.notebook }))
                    } else {
                        err_response(500, "state lock poisoned")
                    }
                }
                Err(e) => err_response(400, format!("invalid json: {e}")),
            }
        }

        (Method::Get, "/api/settings") => {
            if let Ok(st) = state.lock() {
                json_response(
                    200,
                    &serde_json::json!({
                        "settings": st.settings,
                        "settings_path": CuaSettings::config_path().to_string_lossy(),
                    }),
                )
            } else {
                err_response(500, "state lock poisoned")
            }
        }

        (Method::Post, "/api/settings") => {
            let body = read_body(&mut req).unwrap_or_default();
            match serde_json::from_str::<CuaSettings>(&body) {
                Ok(parsed) => {
                    let clean = parsed.sanitized();
                    let save_res = clean.save();
                    let auto_rel = clean.auto_release_capture;
                    if let Ok(mut st) = state.lock() {
                        st.settings = clean.clone();
                        st.mode = clean.default_mode;
                        st.push_event(
                            "ui",
                            "settings",
                            &format!(
                                "已保存设置（自动释放黄框={}, {}px, 网格={}, 端侧视觉={}）",
                                clean.auto_release_capture,
                                clean.max_width,
                                clean.draw_grid,
                                clean.enable_onnx_vision
                            ),
                            save_res.is_ok(),
                            0,
                            save_res.as_ref().err().map(|s| s.as_str()).unwrap_or(""),
                        );
                    }
                    if auto_rel {
                        let (rtx, rrx) = mpsc::channel();
                        let _ = tx.send(EngineCmd::ReleaseCapture(rtx));
                        let _ = rrx.recv();
                    }
                    match save_res {
                        Ok(()) => json_response(200, &serde_json::json!({ "ok": true, "settings": clean })),
                        Err(e) => err_response(500, e),
                    }
                }
                Err(e) => err_response(400, format!("invalid settings json: {e}")),
            }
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
            let auto_rel = state
                .lock()
                .map(|s| s.settings.auto_release_capture)
                .unwrap_or(true);
            let (rtx, rrx) = mpsc::channel();
            let _ = tx.send(EngineCmd::Observe(opts, rtx));
            match rrx.recv() {
                Ok(Ok(res)) => {
                    if auto_rel {
                        let (rel_tx, rel_rx) = mpsc::channel();
                        let _ = tx.send(EngineCmd::ReleaseCapture(rel_tx));
                        let _ = rel_rx.recv();
                    }
                    if let Ok(mut st) = state.lock() {
                        st.latest_frame = Some(res.clone());
                        st.last_frame_updated_ms = now_ms();
                        st.push_event(
                            "ui",
                            "observe",
                            &format!(
                                "手动采屏 · {} 控件 / {} OCR{}",
                                res.elements.len(),
                                res.ocr_lines.len(),
                                if auto_rel { " · 已自动释放黄框" } else { "" }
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

    let active_capture = Arc::new(AtomicBool::new(false));
    let (tx, initial_vision) = match spawn_engine(Arc::clone(&active_capture)) {
        Ok(pair) => pair,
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
                let state = Arc::new(Mutex::new(ConsoleState::new(String::new(), Some(initial_vision))));
                mcp::run_mcp_stdio(tx, state);
                return;
            }
        };

        eprintln!("[opencua-mcp] Web Console ready at {console_url}");
        let state = Arc::new(Mutex::new(ConsoleState::new(console_url, Some(initial_vision))));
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
        let http_cap = Arc::clone(&active_capture);
        std::thread::Builder::new()
            .name("win-cua-console-http".into())
            .spawn(move || {
                for req in server.incoming_requests() {
                    handle(req, &http_tx, &http_state, &http_cap);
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
    let state = Arc::new(Mutex::new(ConsoleState::new(
        format!("http://{addr}"),
        Some(initial_vision),
    )));
    println!("win-cua-server listening on http://{addr}");
    println!("Press Esc twice anywhere to trigger emergency stop.");

    for req in server.incoming_requests() {
        handle(req, &tx, &state, &active_capture);
    }
}
