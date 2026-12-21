#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod config;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agent::{AgentRunRequest, PingResult};
use base64::Engine as _;
use config::{ApprovalPolicy, HarnessConfig, ModelConfig, RunRecord, StepRecord};
use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use win_cua_core::attention::{self, ScreenSnapshot};
use win_cua_core::command_dsl::ParsedLine;
use win_cua_core::notebook::TaskNotebook;
use win_cua_core::step_governor::{HARD_MAX_STEPS, ObservationVerdict, StepGovernor, StepTransition};
use win_cua_core::vision_onnx::VisionModelStatus;
use win_cua_core::{
    ActResult, Action, BatchActResult, DisplayInfo, Mode, ObserveOptions, ObserveTimings, OcrLine, SafetyStatus,
    TargetBinding, UiElement, WindowInfo,
};

#[derive(Serialize, Clone)]
struct ObserveDto {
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

#[derive(Serialize, Clone)]
struct DoctorReport {
    hooks_alive: bool,
    emergency_stopped: bool,
    foreground_elevated: bool,
    displays: Vec<DisplayInfo>,
    window_count: usize,
    config_path: String,
    model_configured: bool,
    allow_drive: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ApprovalDecision {
    ApproveOnce,
    ApproveRun,
    Reject,
    Abort,
}

#[derive(Debug, Clone)]
struct ApprovalReply {
    decision: ApprovalDecision,
    note: Option<String>,
}

struct PendingApproval {
    id: String,
    tx: Sender<ApprovalReply>,
}

enum EngineCmd {
    Status(Sender<SafetyStatus>),
    ResetStop(Sender<SafetyStatus>),
    Displays(Sender<Vec<DisplayInfo>>),
    Windows(Sender<Vec<WindowInfo>>),
    Observe(ObserveOptions, Sender<Result<ObserveDto, String>>),
    FrameRectToScreen([i32; 4], Sender<[i32; 4]>),
    Act(Mode, Action, Sender<ActResult>),
    ActBatch(Mode, Vec<Action>, Sender<BatchActResult>),
    WaitChange(u64, Sender<bool>),
    VisionStatus(Sender<VisionModelStatus>),
    ReloadVision(Sender<VisionModelStatus>),
    ReleaseCapture,
}

struct EngineState {
    tx: Mutex<Sender<EngineCmd>>,
}

impl EngineState {
    fn clone_tx(&self) -> Result<Sender<EngineCmd>, String> {
        self.tx
            .lock()
            .map(|g| g.clone())
            .map_err(|_| "engine lock poisoned".to_string())
    }
}

struct HarnessState {
    config: Mutex<HarnessConfig>,
    running: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    steering_queue: Arc<Mutex<Vec<String>>>,
    pending_approval: Arc<Mutex<Option<PendingApproval>>>,
}

fn needs_initial_screen_observation(task: &str, target: Option<&str>) -> bool {
    if target.is_some() {
        return true;
    }
    const SCREEN_CUES: &[&str] = &[
        "屏幕上",
        "当前页面",
        "当前窗口",
        "当前画面",
        "页面上",
        "帮我点",
        "点一下",
        "看一下屏幕",
        "这里",
    ];
    SCREEN_CUES.iter().any(|c| task.contains(c))
}

fn extract_task_hints(task: &str) -> Vec<String> {
    let mut hints: Vec<String> = vec!["搜索".into(), "发送".into(), "确定".into(), "登录".into()];
    for token in task.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-') {
        let t = token.trim();
        if t.chars().count() >= 2 && t.chars().count() <= 24 && !hints.iter().any(|h| h == t) {
            hints.push(t.to_string());
        }
        if hints.len() >= 12 {
            break;
        }
    }
    hints
}

fn is_gui_interaction_action(a: &Action) -> bool {
    matches!(
        a,
        Action::Click { .. }
            | Action::Move { .. }
            | Action::Scroll { .. }
            | Action::Type { .. }
            | Action::Paste { .. }
            | Action::Press { .. }
            | Action::ElementPress { .. }
            | Action::ElementFocus { .. }
            | Action::ElementType { .. }
    )
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Automatically releases WGC capture sessions after 3 seconds of idle time so the Windows
/// yellow screen-capture border disappears whenever the agent is not actively observing!
const CAPTURE_IDLE_RELEASE: Duration = Duration::from_secs(3);

#[cfg(windows)]
fn spawn_engine() -> Result<Sender<EngineCmd>, String> {
    let (tx, rx) = mpsc::channel::<EngineCmd>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();

    std::thread::Builder::new()
        .name("win-cua-tauri-engine".into())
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

            let mut last_capture_at = Instant::now();

            loop {
                let cmd = match rx.recv_timeout(Duration::from_secs(1)) {
                    Ok(c) => c,
                    Err(RecvTimeoutError::Timeout) => {
                        if engine.has_active_capture() && last_capture_at.elapsed() >= CAPTURE_IDLE_RELEASE {
                            engine.release_capture();
                        }
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                };

                match cmd {
                    EngineCmd::Status(r) => {
                        if engine.has_active_capture() && last_capture_at.elapsed() >= CAPTURE_IDLE_RELEASE {
                            engine.release_capture();
                        }
                        let _ = r.send(engine.safety_status());
                    }
                    EngineCmd::ResetStop(r) => {
                        engine.reset_emergency_stop();
                        let _ = r.send(engine.safety_status());
                    }
                    EngineCmd::Displays(r) => {
                        let _ = r.send(engine.displays());
                    }
                    EngineCmd::Windows(r) => {
                        let _ = r.send(engine.windows());
                    }
                    EngineCmd::Observe(opts, r) => {
                        last_capture_at = Instant::now();
                        let res = engine.observe(&opts).map(|o| ObserveDto {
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
                        let _ = r.send(res);
                    }
                    EngineCmd::FrameRectToScreen(rect, r) => {
                        let _ = r.send(engine.frame_rect_to_screen(rect));
                    }
                    EngineCmd::Act(mode, action, r) => {
                        let _ = r.send(engine.act(mode, &action));
                    }
                    EngineCmd::ActBatch(mode, actions, r) => {
                        let _ = r.send(engine.act_batch(mode, &actions));
                    }
                    EngineCmd::WaitChange(max_ms, r) => {
                        last_capture_at = Instant::now();
                        let _ = r.send(engine.wait_for_screen_change(max_ms));
                    }
                    EngineCmd::VisionStatus(r) => {
                        let _ = r.send(engine.vision_status());
                    }
                    EngineCmd::ReloadVision(r) => {
                        let _ = r.send(engine.reload_vision_models());
                    }
                    EngineCmd::ReleaseCapture => {
                        engine.release_capture();
                    }
                }
            }
            engine.release_capture();
        })
        .map_err(|e| format!("spawn engine: {e}"))?;

    ready_rx
        .recv()
        .map_err(|_| "engine thread exited during startup".to_string())??;
    Ok(tx)
}

#[cfg(not(windows))]
fn spawn_engine() -> Result<Sender<EngineCmd>, String> {
    Err("WinCUA desktop requires Windows".into())
}

// --- Settings & Diagnostics Commands ---

#[tauri::command]
fn get_config(harness: State<'_, HarnessState>) -> Result<HarnessConfig, String> {
    harness
        .config
        .lock()
        .map(|c| c.clone())
        .map_err(|_| "config lock poisoned".into())
}

#[tauri::command]
fn save_config(harness: State<'_, HarnessState>, cfg: HarnessConfig) -> Result<HarnessConfig, String> {
    config::save_config(&cfg)?;
    let mut guard = harness.config.lock().map_err(|_| "config lock poisoned")?;
    *guard = cfg.clone();
    Ok(cfg)
}

#[tauri::command]
async fn test_llm_connection(model_cfg: ModelConfig) -> Result<PingResult, String> {
    tauri::async_runtime::spawn_blocking(move || agent::ping_llm(&model_cfg))
        .await
        .map_err(|e| format!("task join: {e}"))
}

#[tauri::command]
async fn run_doctor(
    state: State<'_, EngineState>,
    harness: State<'_, HarnessState>,
) -> Result<DoctorReport, String> {
    let eng = state.clone_tx()?;
    let cfg = harness
        .config
        .lock()
        .map(|c| c.clone())
        .map_err(|_| "config lock poisoned")?;

    tauri::async_runtime::spawn_blocking(move || {
        let (stx, srx) = mpsc::channel();
        let _ = eng.send(EngineCmd::Status(stx));
        let st = srx.recv().map_err(|_| "engine dropped status")?;

        let (dtx, drx) = mpsc::channel();
        let _ = eng.send(EngineCmd::Displays(dtx));
        let displays = drx.recv().unwrap_or_default();

        let (wtx, wrx) = mpsc::channel();
        let _ = eng.send(EngineCmd::Windows(wtx));
        let wins = wrx.recv().unwrap_or_default();

        let model_configured = !cfg.model.base_url.trim().is_empty()
            && !cfg.model.model.trim().is_empty()
            && (cfg.model.provider == "ollama" || !cfg.model.api_key.trim().is_empty());

        Ok(DoctorReport {
            hooks_alive: st.hooks_alive,
            emergency_stopped: st.emergency_stopped,
            foreground_elevated: st.foreground_elevated,
            displays,
            window_count: wins.len(),
            config_path: config::config_path().display().to_string(),
            model_configured,
            allow_drive: cfg.safety.allow_drive,
        })
    })
    .await
    .map_err(|e| format!("task join: {e}"))?
}

#[tauri::command]
fn list_runs() -> Vec<RunRecord> {
    config::load_history()
}

#[tauri::command]
fn clear_runs() -> Result<(), String> {
    config::clear_history()
}

// --- Core Engine Commands ---

#[tauri::command]
async fn get_status(state: State<'_, EngineState>) -> Result<SafetyStatus, String> {
    let eng = state.clone_tx()?;
    tauri::async_runtime::spawn_blocking(move || {
        let (tx, rx) = mpsc::channel();
        eng.send(EngineCmd::Status(tx)).map_err(|_| "engine channel closed")?;
        rx.recv().map_err(|_| "engine dropped reply".to_string())
    })
    .await
    .map_err(|e| format!("task join: {e}"))?
}

#[tauri::command]
async fn reset_stop(app: AppHandle, state: State<'_, EngineState>) -> Result<SafetyStatus, String> {
    let eng = state.clone_tx()?;
    let status = tauri::async_runtime::spawn_blocking(move || {
        let (tx, rx) = mpsc::channel();
        eng.send(EngineCmd::ResetStop(tx)).map_err(|_| "engine channel closed")?;
        rx.recv().map_err(|_| "engine dropped reply".to_string())
    })
    .await
    .map_err(|e| format!("task join: {e}"))??;
    let _ = app.emit(
        "overlay-status",
        serde_json::json!({ "text": "已解除急停", "stop": false }),
    );
    Ok(status)
}

#[tauri::command]
async fn list_windows(state: State<'_, EngineState>) -> Result<Vec<WindowInfo>, String> {
    let eng = state.clone_tx()?;
    tauri::async_runtime::spawn_blocking(move || {
        let (tx, rx) = mpsc::channel();
        eng.send(EngineCmd::Windows(tx)).map_err(|_| "engine channel closed")?;
        rx.recv().map_err(|_| "engine dropped reply".to_string())
    })
    .await
    .map_err(|e| format!("task join: {e}"))?
}

#[tauri::command]
async fn observe(state: State<'_, EngineState>, opts: ObserveOptions) -> Result<ObserveDto, String> {
    let eng = state.clone_tx()?;
    tauri::async_runtime::spawn_blocking(move || {
        let (tx, rx) = mpsc::channel();
        eng.send(EngineCmd::Observe(opts, tx))
            .map_err(|_| "engine channel closed")?;
        let res = rx.recv().map_err(|_| "engine dropped reply".to_string())?;
        // Release WGC capture immediately after single manual observe so yellow border vanishes!
        let _ = eng.send(EngineCmd::ReleaseCapture);
        res
    })
    .await
    .map_err(|e| format!("task join: {e}"))?
}

#[tauri::command]
async fn act(
    app: AppHandle,
    state: State<'_, EngineState>,
    harness: State<'_, HarnessState>,
    mode: Mode,
    action: Action,
) -> Result<ActResult, String> {
    if mode == Mode::Drive {
        let allow_drive = harness
            .config
            .lock()
            .map(|c| c.safety.allow_drive)
            .unwrap_or(false);
        if !allow_drive {
            return Ok(ActResult {
                ok: false,
                via: "policy-denied".into(),
                message: "Drive 模式尚未在「设置 → 安全与审批门」中启用".into(),
            });
        }
    }
    let _ = app.emit(
        "overlay-status",
        serde_json::json!({ "text": format!("执行中 ({mode:?})"), "stop": false }),
    );
    let eng = state.clone_tx()?;
    let res = tauri::async_runtime::spawn_blocking(move || {
        let (tx, rx) = mpsc::channel();
        eng.send(EngineCmd::Act(mode, action, tx))
            .map_err(|_| "engine channel closed")?;
        rx.recv().map_err(|_| "engine dropped reply".to_string())
    })
    .await
    .map_err(|e| format!("task join: {e}"))??;
    let _ = app.emit(
        "overlay-status",
        serde_json::json!({
            "text": if res.ok { format!("完成 [{}]", res.via) } else { res.message.clone() },
            "stop": res.via == "safety-stop"
        }),
    );
    Ok(res)
}

#[tauri::command]
async fn act_batch(
    state: State<'_, EngineState>,
    mode: Mode,
    actions: Vec<Action>,
) -> Result<BatchActResult, String> {
    let eng = state.clone_tx()?;
    tauri::async_runtime::spawn_blocking(move || {
        let (tx, rx) = mpsc::channel();
        eng.send(EngineCmd::ActBatch(mode, actions, tx))
            .map_err(|_| "engine channel closed")?;
        rx.recv().map_err(|_| "engine dropped reply".to_string())
    })
    .await
    .map_err(|e| format!("task join: {e}"))?
}

// --- Harness Autonomous Agent Lifecycle Commands ---

#[tauri::command]
fn stop_agent(harness: State<'_, HarnessState>) -> bool {
    harness.cancel.store(true, Ordering::SeqCst);
    harness.paused.store(false, Ordering::SeqCst);
    if let Ok(mut pending) = harness.pending_approval.lock() {
        if let Some(p) = pending.take() {
            let _ = p.tx.send(ApprovalReply {
                decision: ApprovalDecision::Abort,
                note: None,
            });
        }
    }
    harness.running.load(Ordering::SeqCst)
}

#[tauri::command]
fn pause_agent(app: AppHandle, harness: State<'_, HarnessState>) -> bool {
    harness.paused.store(true, Ordering::SeqCst);
    let _ = app.emit(
        "overlay-status",
        serde_json::json!({ "text": "任务已暂停", "stop": false }),
    );
    let _ = app.emit("agent-paused", serde_json::json!({ "paused": true }));
    true
}

#[tauri::command]
fn resume_agent(app: AppHandle, harness: State<'_, HarnessState>) -> bool {
    harness.paused.store(false, Ordering::SeqCst);
    let _ = app.emit(
        "overlay-status",
        serde_json::json!({ "text": "继续执行中...", "stop": false }),
    );
    let _ = app.emit("agent-paused", serde_json::json!({ "paused": false }));
    false
}

#[tauri::command]
fn steer_agent(app: AppHandle, harness: State<'_, HarnessState>, note: String) -> Result<(), String> {
    let trimmed = note.trim().to_string();
    if trimmed.is_empty() {
        return Err("纠偏指令不能为空".into());
    }
    harness
        .steering_queue
        .lock()
        .map_err(|_| "steering lock poisoned")?
        .push(trimmed.clone());
    let _ = app.emit(
        "agent-event",
        serde_json::json!({ "kind": "steer", "message": format!("已注入人工纠偏：{trimmed}") }),
    );
    Ok(())
}

#[tauri::command]
fn resolve_approval(
    harness: State<'_, HarnessState>,
    id: String,
    decision: ApprovalDecision,
    note: Option<String>,
) -> Result<(), String> {
    let mut guard = harness
        .pending_approval
        .lock()
        .map_err(|_| "approval lock poisoned")?;
    let Some(pending) = guard.take() else {
        return Err("当前没有待审批的动作".into());
    };
    if pending.id != id {
        *guard = Some(pending);
        return Err("审批请求 ID 不匹配".into());
    }
    let _ = pending.tx.send(ApprovalReply { decision, note });
    Ok(())
}

fn find_app_note(cfg: &HarnessConfig, target_label: &str) -> Option<String> {
    let lower = target_label.to_ascii_lowercase();
    for (app_key, note) in &cfg.perception.app_notes {
        if !app_key.trim().is_empty() && lower.contains(&app_key.trim().to_ascii_lowercase()) {
            return Some(note.clone());
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn request_approval_sync(
    app: &AppHandle,
    pending_approval: &Arc<Mutex<Option<PendingApproval>>>,
    step: usize,
    risk_level: &str,
    risk_reason: &str,
    thought: &str,
    actions: &[Action],
    jpeg_base64: &str,
    timeout_secs: u64,
) -> ApprovalReply {
    if let Some(main_w) = app.get_webview_window("main") {
        let _ = main_w.unminimize();
        let _ = main_w.set_focus();
    }
    let req_id = format!("apr_{step}_{}", unix_now());
    let (ap_tx, ap_rx) = mpsc::channel::<ApprovalReply>();
    if let Ok(mut guard) = pending_approval.lock() {
        *guard = Some(PendingApproval {
            id: req_id.clone(),
            tx: ap_tx,
        });
    }
    let _ = app.emit(
        "overlay-status",
        serde_json::json!({ "text": "等待人工审批确认...", "stop": true }),
    );
    let _ = app.emit(
        "agent-approval-requested",
        serde_json::json!({
            "id": req_id,
            "step": step,
            "risk_level": risk_level,
            "risk_reason": risk_reason,
            "thought": thought,
            "actions": actions,
            "jpeg_base64": jpeg_base64,
            "timeout_secs": timeout_secs,
        }),
    );

    let timeout = Duration::from_secs(timeout_secs.clamp(10, 600));
    let reply = ap_rx.recv_timeout(timeout).unwrap_or(ApprovalReply {
        decision: ApprovalDecision::Abort,
        note: Some("审批超时，自动安全拒绝".into()),
    });
    if let Ok(mut guard) = pending_approval.lock() {
        *guard = None;
    }
    reply
}

#[tauri::command]
fn start_agent(
    app: AppHandle,
    state: State<'_, EngineState>,
    harness: State<'_, HarnessState>,
    req: AgentRunRequest,
) -> Result<String, String> {
    if req.task.trim().is_empty() {
        return Err("请输入自然语言任务".into());
    }

    let cfg = harness
        .config
        .lock()
        .map(|c| c.clone())
        .map_err(|_| "config lock poisoned")?;

    if req.mode == Mode::Drive && !cfg.safety.allow_drive {
        return Err("Drive 模式尚未启用，请先在「设置 → 安全与审批门」开启允许 Drive 模式".into());
    }

    if let Some(target_spec) = &req.target {
        let lower = target_spec.to_ascii_lowercase();
        for blocked in &cfg.safety.blocked_apps {
            if !blocked.trim().is_empty() && lower.contains(&blocked.trim().to_ascii_lowercase()) {
                return Err(format!("安全策略禁止操作受保护应用：{blocked}"));
            }
        }
    }

    if harness
        .running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("已有任务正在运行，请先停止".into());
    }

    harness.cancel.store(false, Ordering::SeqCst);
    harness.paused.store(false, Ordering::SeqCst);
    if let Ok(mut q) = harness.steering_queue.lock() {
        q.clear();
    }

    let eng = state.clone_tx()?;
    let running = harness.running.clone();
    let paused = harness.paused.clone();
    let cancel = harness.cancel.clone();
    let steering_queue = harness.steering_queue.clone();
    let pending_approval = harness.pending_approval.clone();

    let run_id = format!("run_{}", unix_now());
    let ret_id = run_id.clone();

    std::thread::Builder::new()
        .name("win-cua-agent-loop".into())
        .spawn(move || {
            let initial_steps = req.max_steps.unwrap_or(cfg.model.max_steps).clamp(1, HARD_MAX_STEPS);
            let adaptive_steps = req.adaptive_steps.unwrap_or(cfg.model.adaptive_steps);
            let mut governor = StepGovernor::new(initial_steps, adaptive_steps);
            let mut notebook = TaskNotebook::new(&req.task);
            let mut history: Vec<String> = Vec::new();
            let mut step_records: Vec<StepRecord> = Vec::new();
            let mut approve_all_run = false;
            let mut final_status = "done".to_string();
            let mut final_summary = String::new();
            let mut final_answer: Option<String> = None;
            let mut intent_json: Option<serde_json::Value> = None;
            let started_at = unix_now();

            let emit_event = |kind: &str, msg: String| {
                let _ = app.emit("agent-event", serde_json::json!({ "kind": kind, "message": msg }));
            };

            emit_event(
                "start",
                format!(
                    "开始任务「{}」({} / {}, 模式: {:?})",
                    req.task, cfg.model.provider, cfg.model.model, req.mode
                ),
            );

            // =========================================================================
            // 0) STRICT SINGLE-INTENT INSTANT FAST-PATH (pure actions only, 0ms LLM!)
            // =========================================================================
            let mut handled_early = false;
            if let Some(plan) = win_cua_core::instant::match_instant(&req.task) {
                let t_act = Instant::now();
                let (atx, arx) = mpsc::channel();
                let _ = eng.send(EngineCmd::ActBatch(req.mode, plan.actions.clone(), atx));
                if let Ok(batch) = arx.recv() {
                    let act_ms = t_act.elapsed().as_millis() as u64;
                    let res_summary: Vec<String> = batch
                        .results
                        .iter()
                        .map(|r| format!("{}[{}]:{}", if r.ok { "OK" } else { "FAIL" }, r.via, r.message))
                        .collect();
                    let rec = StepRecord {
                        step: 1,
                        observe_ms: 0,
                        llm_ms: 0,
                        act_ms,
                        thought: plan.label.clone(),
                        reply: format!("{}（耗时 {}ms，0 次大模型调用）", plan.label, act_ms),
                        risk_level: "low".into(),
                        risk_reason: "纯单动作快速通道".into(),
                        approved: None,
                        compression_pct: None,
                        tier1_count: None,
                        actions: plan.actions.clone(),
                        results: res_summary.clone(),
                    };
                    config::append_telemetry(&serde_json::json!({
                        "ts": unix_now(), "run_id": run_id, "task": req.task, "step": 1,
                        "mode": req.mode, "fast_path": true, "ok": batch.ok, "act_ms": act_ms, "results": res_summary,
                    }));
                    let _ = app.emit("agent-step", &rec);
                    step_records.push(rec);
                    if batch.ok {
                        final_status = "done".into();
                        final_summary = format!("{} ({}ms)", plan.label, act_ms);
                        emit_event("done", final_summary.clone());
                        handled_early = true;
                    } else {
                        emit_event("info", format!("快速通道未找到本机目标，转入意图拆解: {}", res_summary.join("; ")));
                    }
                }
            }

            // =========================================================================
            // 1) UNIFIED AUTONOMOUS ReAct COMPUTER-USE LOOP (WinCUA v3)
            //    - No rigid dead-end router branches
            //    - Full unified toolbox (L1 Web/OS/CLI + L2 Drive Macro Batch + L3 960px Grid Vision)
            //    - Single-frame visual sliding window + Stagnation Guard + Approval Gate
            // =========================================================================
            let mut hid_main = false;
            let mut overlay_shown = false;
            if !handled_early && !cancel.load(Ordering::SeqCst) {
                let app_note = req.target.as_deref().and_then(|t| find_app_note(&cfg, t));
                let attention_hints = extract_task_hints(&req.task);

                let mut prev_snapshot: Option<ScreenSnapshot> = None;
                let mut need_visual = needs_initial_screen_observation(&req.task, req.target.as_deref());
                let mut pending_roi: Option<[i32; 4]> = None;
                let mut last_step_was_gui = false;
                let mut last_obs_changed = true;
                let mut stagnation_warning: Option<String> = None;
                let mut last_elements: Vec<UiElement> = Vec::new();
                let mut last_jpeg_b64 = String::new();

                // Emit a lightweight unified mode header card so the UI shows ReAct mode cleanly
                let unified_plan = serde_json::json!({
                    "goal": req.task.clone(),
                    "route": "unified_react",
                    "deliverable": "read_and_summarize",
                    "attention_hints": attention_hints.iter().take(6).cloned().collect::<Vec<_>>(),
                });
                intent_json = Some(unified_plan.clone());
                let _ = app.emit("agent-intent", &unified_plan);

                let mut step: usize = 0;
                loop {
                    step += 1;
                    let cur_budget = governor.current_budget();
                    while paused.load(Ordering::SeqCst) && !cancel.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(120));
                    }

                    if cancel.load(Ordering::SeqCst) {
                        final_status = "stopped".into();
                        final_summary = "用户手动停止了任务".into();
                        emit_event("stopped", final_summary.clone());
                        break;
                    }

                    // 1) Check Esc×2 safety status
                    let (stx, srx) = mpsc::channel();
                    if eng.send(EngineCmd::Status(stx)).is_err() {
                        final_status = "error".into();
                        final_summary = "引擎通道已断开".into();
                        break;
                    }
                    if let Ok(st) = srx.recv() {
                        if st.emergency_stopped {
                            final_status = "stopped".into();
                            final_summary = "检测到 Esc×2 全局急停，任务已中止".into();
                            emit_event("stopped", final_summary.clone());
                            let _ = app.emit("overlay-status", serde_json::json!({ "text": "Esc×2 急停", "stop": true }));
                            break;
                        }
                    }

                    // 2) On-Demand Visual Observation (ONLY when needed -> 0 screenshots on pure L1 tool turns!)
                    let mut observe_ms = 0u64;
                    let mut obs_timings: Option<ObserveTimings> = None;
                    let mut compressed_opt: Option<attention::CompressedScreen> = None;
                    let mut frame_dims = (0u32, 0u32);
                    let mut attached_b64: Option<String> = None;
                    let mut vis_note = String::new();

                    if need_visual || pending_roi.is_some() {
                        if !overlay_shown && cfg.ui.show_overlay_on_run {
                            if let Some(ov) = app.get_webview_window("overlay") {
                                let _ = ov.set_ignore_cursor_events(true);
                                let _ = ov.show();
                                overlay_shown = true;
                            }
                        }
                        if !hid_main && cfg.ui.auto_hide_on_drive && req.mode == Mode::Drive {
                            if let Some(main_w) = app.get_webview_window("main") {
                                let _ = main_w.minimize();
                            }
                            hid_main = true;
                            std::thread::sleep(Duration::from_millis(260));
                        }

                        let _ = app.emit(
                            "overlay-status",
                            serde_json::json!({ "text": format!("第 {step}/{cur_budget} 步：960p 坐标标尺采屏"), "stop": false }),
                        );

                        let obs_opts = ObserveOptions {
                            display: 1,
                            target: req.target.clone(),
                            roi: None,
                            include_uia: cfg.perception.include_uia,
                            include_ocr: true,
                            force_ocr: true,
                            draw_som: cfg.perception.draw_som,
                            draw_grid: true,
                            draw_last_click: true,
                            detect_icons: true,
                            max_width: cfg.perception.max_width.clamp(640, 960),
                            jpeg_quality: 0.60,
                        };
                        let (otx, orx) = mpsc::channel();
                        let _ = eng.send(EngineCmd::Observe(obs_opts.clone(), otx));
                        let mut obs = match orx.recv() {
                            Ok(Ok(o)) => o,
                            Ok(Err(e)) => {
                                final_status = "error".into();
                                final_summary = format!("第 {step} 步采屏失败: {e}");
                                emit_event("error", final_summary.clone());
                                break;
                            }
                            Err(_) => {
                                final_status = "error".into();
                                final_summary = "引擎采屏无响应".into();
                                break;
                            }
                        };

                        // Smart StepGovernor Stagnation Guard: if previous step executed GUI click/type and
                        // frame didn't change, give slow SPA pages one brief 350ms grace re-check before counting stagnation.
                        if last_step_was_gui && !obs.changed && req.mode != Mode::DryRun {
                            std::thread::sleep(Duration::from_millis(350));
                            let (otx_r, orx_r) = mpsc::channel();
                            let _ = eng.send(EngineCmd::Observe(obs_opts, otx_r));
                            if let Ok(Ok(obs2)) = orx_r.recv() {
                                obs = obs2;
                            }
                        }
                        last_obs_changed = obs.changed;
                        match governor.on_screen_observation(last_step_was_gui, obs.changed, req.mode == Mode::DryRun) {
                            ObservationVerdict::Ok => {
                                stagnation_warning = None;
                            }
                            ObservationVerdict::Warn(warn) => {
                                stagnation_warning = Some(warn);
                            }
                            ObservationVerdict::CircuitBreak(reason) => {
                                final_status = "stopped".into();
                                final_summary = reason;
                                final_answer = Some(format!(
                                    "### 任务已由智能步数调控自动熔断\n\n- 原因：{}\n- 建议：检查目标页面是否弹出登录框或验证码，处理后可重新运行。",
                                    final_summary
                                ));
                                emit_event("stopped", final_summary.clone());
                                break;
                            }
                        }

                        observe_ms = obs.elapsed_ms;
                        frame_dims = (obs.width, obs.height);
                        obs_timings = Some(obs.timings.clone());
                        last_elements = obs.elements.clone();
                        last_jpeg_b64 = obs.jpeg_base64.clone();
                        let _ = app.emit("agent-frame", &obs);

                        let compressed = attention::compress_screen(
                            &obs.elements,
                            &obs.ocr_lines,
                            obs.width,
                            obs.height,
                            &attention_hints,
                            prev_snapshot.as_ref(),
                        );
                        prev_snapshot = Some(compressed.snapshot.clone());

                        // Attach high-res ROI crop if requested, otherwise attach 960px coordinate-grid screenshot
                        if let Some(roi_frame) = pending_roi.take() {
                            let (rtx, rrx) = mpsc::channel();
                            let _ = eng.send(EngineCmd::FrameRectToScreen(roi_frame, rtx));
                            if let Ok(screen_roi) = rrx.recv() {
                                let (otx2, orx2) = mpsc::channel();
                                let _ = eng.send(EngineCmd::Observe(
                                    ObserveOptions {
                                        display: 1,
                                        target: req.target.clone(),
                                        roi: Some(screen_roi),
                                        include_uia: false,
                                        include_ocr: false,
                                        force_ocr: false,
                                        draw_som: false,
                                        draw_grid: true,
                                        draw_last_click: false,
                                        detect_icons: false,
                                        max_width: 800,
                                        jpeg_quality: 0.72,
                                    },
                                    otx2,
                                ));
                                if let Ok(Ok(roi_obs)) = orx2.recv() {
                                    attached_b64 = Some(roi_obs.jpeg_base64);
                                    vis_note = format!(
                                        "High-res ROI crop of frame rect {:?} ({}x{})",
                                        roi_frame, roi_obs.width, roi_obs.height
                                    );
                                }
                            }
                            if attached_b64.is_none() && cfg.model.send_image {
                                attached_b64 = Some(obs.jpeg_base64);
                                vis_note = "Full 960px coordinate-grid screenshot attached".into();
                            }
                        } else if cfg.model.send_image {
                            attached_b64 = Some(obs.jpeg_base64);
                            vis_note = "Full 960px coordinate-grid screenshot attached (single-frame sliding window)".into();
                        } else {
                            vis_note = "Image disabled by model config; using OCR+UIA compressed text only".into();
                        }

                        compressed_opt = Some(compressed);
                    }

                    if cancel.load(Ordering::SeqCst) {
                        final_status = "stopped".into();
                        final_summary = "任务已取消".into();
                        break;
                    }

                    let steering_notes = steering_queue
                        .lock()
                        .map(|mut q| std::mem::take(&mut *q))
                        .unwrap_or_default();

                    // 3) Freefall-style Line-by-Line Streaming ReAct (executes each line the moment `\n` arrives!)
                    let _ = app.emit(
                        "overlay-status",
                        serde_json::json!({ "text": format!("第 {step}/{cur_budget} 步：流式决策与实时执行..."), "stop": false }),
                    );
                    emit_event(
                        "thinking",
                        if attached_b64.is_some() {
                            format!("第 {step} 步：结合 960p 坐标图与端侧视觉流式决策...")
                        } else {
                            format!("第 {step} 步：纯文本流式工具规划中（0 视觉 Token）...")
                        },
                    );

                    let visual_arg = compressed_opt
                        .as_ref()
                        .map(|c| (frame_dims.0, frame_dims.1, c, attached_b64.as_deref(), vis_note.as_str()));

                    let mut step_actions: Vec<Action> = Vec::new();
                    let mut ui_results: Vec<String> = Vec::new();
                    let mut history_results: Vec<String> = Vec::new();
                    let mut step_thought = String::new();
                    let mut highest_risk_level = "low".to_string();
                    let mut highest_risk_reason = "低风险操作".to_string();
                    let mut approved_flag: Option<bool> = None;
                    let mut has_gui_act = false;
                    let mut has_observe_req = false;
                    let mut step_act_ms: u64 = 0;
                    let mut step_aborted_reason: Option<String> = None;
                    let mut hit_safety_stop = false;
                    let mut batch_ok = true;
                    let mut prev_action_kind: u8 = 0; // 1 = focus trigger, 2 = text entry

                    let budget_prompt_line = governor.prompt_budget_line(step);
                    let notebook_anchor = notebook.format_prompt_anchor(8);
                    let mut notebook_updated = false;
                    let stream_outcome = match agent::stream_unified_react(
                        &cfg.model,
                        &req.task,
                        req.mode,
                        step,
                        cur_budget,
                        Some(&budget_prompt_line),
                        Some(&notebook_anchor),
                        visual_arg,
                        &history,
                        stagnation_warning.as_deref(),
                        app_note.as_deref(),
                        &steering_notes,
                        &cancel,
                        |line| {
                            match line {
                                ParsedLine::Thought(th) => {
                                    if step_thought.is_empty() {
                                        step_thought = th;
                                    }
                                    true
                                }
                                ParsedLine::Plan(items) => {
                                    let count = notebook.set_plan(items);
                                    notebook_updated = true;
                                    let msg = format!("OK[notebook]:已建立任务清单（共 {count} 项）");
                                    ui_results.push(msg.clone());
                                    history_results.push(msg);
                                    true
                                }
                                ParsedLine::Check(id) => {
                                    let ok = notebook.set_checked(id, true);
                                    notebook_updated = true;
                                    let (done_n, total_n) = notebook.completion_stats();
                                    let msg = if ok {
                                        format!("OK[notebook]:已完成检查项 #{id}（进度 {done_n}/{total_n}）")
                                    } else {
                                        format!("WARN[notebook]:未找到检查项 #{id}")
                                    };
                                    ui_results.push(msg.clone());
                                    history_results.push(msg);
                                    true
                                }
                                ParsedLine::Note(text) => {
                                    if let Some(nid) = notebook.add_note(Some(step), &text) {
                                        notebook_updated = true;
                                        let preview: String = text.chars().take(64).collect();
                                        let msg = format!("OK[notebook]:已永久记录笔记 #{nid}: {preview}");
                                        ui_results.push(msg.clone());
                                        history_results.push(msg);
                                    }
                                    true
                                }
                                ParsedLine::Done(_) => true,
                                ParsedLine::Action(act) => {
                                    // 1) Per-line Risk Classification (Floor + Newline + Zero-Width sanitized)
                                    let risk = agent::classify_risk(
                                        std::slice::from_ref(&act),
                                        &last_elements,
                                        &step_thought,
                                        &cfg.safety,
                                    );
                                    if risk.level == "high" || (risk.level == "medium" && highest_risk_level == "low") {
                                        highest_risk_level = risk.level.clone();
                                        highest_risk_reason = risk.reason.clone();
                                    }

                                    let need_approval = req.mode != Mode::DryRun
                                        && !approve_all_run
                                        && match cfg.safety.approval_policy {
                                            ApprovalPolicy::Always => true,
                                            ApprovalPolicy::HighRisk => risk.level == "high",
                                            ApprovalPolicy::Never => false,
                                        };

                                    if need_approval {
                                        #[cfg(windows)]
                                        let pre_fg = win_cua_core::probe::foreground_window_identity();
                                        let reply = request_approval_sync(
                                            &app,
                                            &pending_approval,
                                            step,
                                            &risk.level,
                                            &risk.reason,
                                            &step_thought,
                                            std::slice::from_ref(&act),
                                            &last_jpeg_b64,
                                            cfg.safety.approval_timeout_secs,
                                        );
                                        match reply.decision {
                                            ApprovalDecision::ApproveOnce => {
                                                approved_flag = Some(true);
                                            }
                                            ApprovalDecision::ApproveRun => {
                                                approved_flag = Some(true);
                                                approve_all_run = true;
                                            }
                                            ApprovalDecision::Reject => {
                                                approved_flag = Some(false);
                                                let reason = reply.note.unwrap_or_else(|| "用户拒绝了该动作".into());
                                                step_actions.push(act);
                                                ui_results.push(format!("REJECTED: {reason}"));
                                                history_results.push(format!("REJECTED: {reason}"));
                                                batch_ok = false;
                                                return false;
                                            }
                                            ApprovalDecision::Abort => {
                                                approved_flag = Some(false);
                                                step_aborted_reason =
                                                    Some(reply.note.unwrap_or_else(|| "用户拒绝审批并中止任务".into()));
                                                return false;
                                            }
                                        }

                                        if hid_main {
                                            if let Some(w) = app.get_webview_window("main") {
                                                let _ = w.minimize();
                                            }
                                            std::thread::sleep(Duration::from_millis(180));
                                        }

                                        // Freefall TARGET_NOT_IN_FRONT defense: verify original target window
                                        // actually regained focus before injecting approved keyboard input!
                                        #[cfg(windows)]
                                        if matches!(act, Action::Type { .. } | Action::Paste { .. } | Action::Press { .. }) {
                                            if let Some((fh, fpid, _)) = pre_fg {
                                                if fpid != std::process::id()
                                                    && !win_cua_core::probe::ensure_window_in_front(fh, fpid, 500)
                                                {
                                                    let msg = "TARGET_NOT_IN_FRONT: 审批后目标窗口未能切回前台，已拒绝输入以防误打到其他窗口".to_string();
                                                    step_actions.push(act);
                                                    ui_results.push(format!("FAIL[focus-guard]:{msg}"));
                                                    history_results.push(format!("FAIL[focus-guard]:{msg}"));
                                                    batch_ok = false;
                                                    return false;
                                                }
                                            }
                                        }
                                    }

                                    // 2) Track visual/GUI needs & auto-minimize main window on Drive
                                    let is_gui = is_gui_interaction_action(&act);
                                    if is_gui {
                                        has_gui_act = true;
                                        if !overlay_shown && cfg.ui.show_overlay_on_run {
                                            if let Some(ov) = app.get_webview_window("overlay") {
                                                let _ = ov.set_ignore_cursor_events(true);
                                                let _ = ov.show();
                                                overlay_shown = true;
                                            }
                                        }
                                        if !hid_main && cfg.ui.auto_hide_on_drive && req.mode == Mode::Drive {
                                            if let Some(main_w) = app.get_webview_window("main") {
                                                let _ = main_w.minimize();
                                            }
                                            hid_main = true;
                                            std::thread::sleep(Duration::from_millis(260));
                                        }
                                        if req.mode == Mode::Background && req.target.is_none() {
                                            emit_event(
                                                "error",
                                                "提示：当前为「后台 (Background)」模式且未绑定传统窗口，无法直接点击/打字，请切到「接管 (Drive)」模式".into(),
                                            );
                                        }
                                    }
                                    match &act {
                                        Action::ObserveScreen { roi } => {
                                            has_observe_req = true;
                                            if let Some(r) = roi {
                                                pending_roi = Some(*r);
                                            }
                                        }
                                        Action::InspectRegion { x, y, w, h } => {
                                            has_observe_req = true;
                                            pending_roi = Some([*x, *y, *w, *h]);
                                        }
                                        _ => {}
                                    }

                                    // 3) Smart inter-line focus settle (160ms after click/focus, 80ms after type before press)
                                    let is_kb = matches!(act, Action::Type { .. } | Action::Paste { .. } | Action::Press { .. });
                                    if req.mode != Mode::DryRun {
                                        if prev_action_kind == 1 && is_kb {
                                            std::thread::sleep(Duration::from_millis(160));
                                        } else if prev_action_kind == 2 && matches!(act, Action::Press { .. }) {
                                            std::thread::sleep(Duration::from_millis(80));
                                        }
                                    }

                                    // 4) Execute single streamed line IMMEDIATELY!
                                    let t_a = Instant::now();
                                    let (atx, arx) = mpsc::channel();
                                    let _ = eng.send(EngineCmd::Act(req.mode, act.clone(), atx));
                                    let res = arx.recv().unwrap_or(ActResult {
                                        ok: false,
                                        via: "error".into(),
                                        message: "引擎执行无响应".into(),
                                    });
                                    step_act_ms += t_a.elapsed().as_millis() as u64;

                                    prev_action_kind = match &act {
                                        Action::Click { .. } | Action::ElementPress { .. } | Action::ElementFocus { .. } => 1,
                                        Action::Type { .. } | Action::Paste { .. } => 2,
                                        _ => 0,
                                    };

                                    let short: String = res.message.chars().take(400).collect();
                                    let detail: String = res.message.chars().take(2200).collect();
                                    ui_results.push(format!("{}[{}]:{}", if res.ok { "OK" } else { "FAIL" }, res.via, short));
                                    history_results.push(format!("{}[{}]:{}", if res.ok { "OK" } else { "FAIL" }, res.via, detail));
                                    step_actions.push(act);

                                    if res.via == "safety-stop" {
                                        hit_safety_stop = true;
                                        batch_ok = false;
                                        return false;
                                    }
                                    if !res.ok {
                                        batch_ok = false;
                                        // Stop remaining streamed actions on stale_target / execution error so model re-observes!
                                        return false;
                                    }
                                    true
                                }
                            }
                        },
                    ) {
                        Ok(o) => o,
                        Err(e) => {
                            final_status = "error".into();
                            final_summary = format!("第 {step} 步 LLM 调用失败: {e}");
                            emit_event("error", final_summary.clone());
                            break;
                        }
                    };

                    if step_thought.is_empty() {
                        step_thought = stream_outcome.thought.clone();
                    }
                    let llm_ms = stream_outcome.total_ms;

                    if let Some(abort_msg) = step_aborted_reason {
                        final_status = "stopped".into();
                        final_summary = abort_msg;
                        emit_event("stopped", final_summary.clone());
                        break;
                    }
                    if let Some(div_reason) = stream_outcome.diverged {
                        emit_event("info", format!("StreamGuard 检测到流分叉（{div_reason}），下一拍重新观察画面"));
                        has_observe_req = true;
                    }

                    // 4) Done check -> final deliverable report!
                    if stream_outcome.done && (step_actions.is_empty() || !stream_outcome.reply.trim().is_empty()) {
                        let msg = if !stream_outcome.reply.trim().is_empty() {
                            stream_outcome.reply.clone()
                        } else if !step_thought.trim().is_empty() {
                            step_thought.clone()
                        } else {
                            "任务已完成".into()
                        };
                        let mut final_res = ui_results.clone();
                        final_res.push("OK[deliverable]:已交付最终结论".into());
                        let rec = StepRecord {
                            step,
                            observe_ms,
                            llm_ms,
                            act_ms: step_act_ms,
                            thought: step_thought.clone(),
                            reply: msg.clone(),
                            risk_level: highest_risk_level,
                            risk_reason: "自主完成交付".into(),
                            approved: approved_flag,
                            compression_pct: compressed_opt.as_ref().map(|c| c.stats.compression_pct),
                            tier1_count: compressed_opt.as_ref().map(|c| c.stats.tier1_lossless),
                            actions: step_actions,
                            results: final_res,
                        };
                        let _ = app.emit("agent-step", &rec);
                        step_records.push(rec);
                        final_answer = Some(msg);
                        final_status = "done".into();
                        final_summary = format!("自主完成任务（共 {step} 步）");
                        emit_event("done", final_summary.clone());
                        break;
                    }

                    config::append_telemetry(&serde_json::json!({
                        "ts": unix_now(), "run_id": run_id, "task": req.task, "step": step,
                        "mode": req.mode, "fast_path": false, "unified_react": true, "streaming_dsl": true,
                        "ok": batch_ok,
                        "observe": obs_timings,
                        "attention": compressed_opt.as_ref().map(|c| &c.stats),
                        "sent_image": attached_b64.is_some(),
                        "ttft_ms": stream_outcome.ttft_ms, "llm_ms": llm_ms,
                        "prompt_chars": stream_outcome.prompt_chars, "act_ms": step_act_ms,
                    }));

                    let comp_pct = compressed_opt
                        .as_ref()
                        .map(|c| c.stats.compression_pct)
                        .or_else(|| if attached_b64.is_none() { Some(98) } else { None });

                    let rec = StepRecord {
                        step,
                        observe_ms,
                        llm_ms,
                        act_ms: step_act_ms,
                        thought: step_thought.clone(),
                        reply: stream_outcome.reply.clone(),
                        risk_level: highest_risk_level,
                        risk_reason: highest_risk_reason,
                        approved: approved_flag,
                        compression_pct: comp_pct,
                        tier1_count: compressed_opt.as_ref().map(|c| c.stats.tier1_lossless),
                        actions: step_actions.clone(),
                        results: ui_results,
                    };
                    let _ = app.emit("agent-step", &rec);
                    step_records.push(rec);

                    let act_json = serde_json::to_string(&step_actions).unwrap_or_default();
                    if step_actions.is_empty() && !notebook_updated {
                        history_results.push(
                            "FORMAT_REMINDER: No valid DSL command was parsed from your previous output. Emit plain DSL lines (e.g. `inspect 480 60 480 250`, `click 500 300`, `note \"...\"`, or `done` followed by your complete Markdown summary). NEVER emit XML <tool_call> or DSML tags.".into()
                        );
                        has_observe_req = true;
                    }
                    history.push(format!(
                        "Step {step}: thought={:?}, actions={act_json} ->\n{}",
                        step_thought,
                        history_results.join("\n")
                    ));
                    let short_th: String = step_thought.chars().take(64).collect();
                    notebook.add_step_summary(format!(
                        "Step {step}: {} [{}]",
                        if short_th.is_empty() { "(no thought)" } else { &short_th },
                        if batch_ok { "OK" } else { "FAIL" }
                    ));

                    if hit_safety_stop {
                        final_status = "stopped".into();
                        final_summary = "触发 Esc×2 急停，任务中止".into();
                        break;
                    }

                    // Determine whether next turn needs a live screen observation
                    need_visual = has_observe_req || has_gui_act || !batch_ok;
                    last_step_was_gui = has_gui_act;

                    let made_progress = batch_ok
                        && (!step_actions.is_empty() || notebook_updated)
                        && (!has_gui_act || last_obs_changed);
                    let gov_sig = if step_actions.is_empty() && notebook_updated {
                        format!("notebook-step-{step}")
                    } else {
                        act_json
                    };
                    match governor.record_step_outcome(step, &gov_sig, batch_ok, made_progress) {
                        StepTransition::Continue => {}
                        StepTransition::Warn(warn) => {
                            stagnation_warning = Some(warn);
                        }
                        StepTransition::Extended {
                            new_budget,
                            hard_cap,
                            extensions,
                        } => {
                            emit_event(
                                "info",
                                format!(
                                    "智能步数调控（第 {extensions} 次续步）：任务仍在有效推进，步数上限自动扩展至 {new_budget} 步（硬上限 {hard_cap}）"
                                ),
                            );
                        }
                        StepTransition::CircuitBreak(reason) => {
                            final_status = "stopped".into();
                            final_summary = reason;
                            final_answer = Some(format!(
                                "### 任务已由智能步数调控自动熔断\n\n- 原因：{}\n- 最后一步进展：{}\n",
                                final_summary,
                                if step_thought.trim().is_empty() { "无" } else { step_thought.trim() }
                            ));
                            emit_event("stopped", final_summary.clone());
                            break;
                        }
                        StepTransition::BudgetReached { final_budget } => {
                            final_status = "done".into();
                            final_summary = format!("已达到最大步数 ({final_budget})，任务结束");
                            if final_answer.is_none() {
                                let notes_md = notebook.format_notes_markdown();
                                let last_prog = if step_thought.trim().is_empty() {
                                    "无".into()
                                } else {
                                    step_thought.clone()
                                };
                                final_answer = Some(format!(
                                    "### 已达到最大步数（{final_budget} 步）\n\n最后一步进展：{last_prog}\n\n{notes_md}\n可在设置中调大步数上限（最高 {HARD_MAX_STEPS} 步）或开启「智能步数调控」。"
                                ));
                            }
                            break;
                        }
                    }

                    if has_gui_act && req.mode != Mode::DryRun {
                        let (wtx, wrx) = mpsc::channel();
                        let _ = eng.send(EngineCmd::WaitChange(cfg.safety.step_delay_ms.clamp(150, 2500), wtx));
                        if wrx.recv().unwrap_or(false) {
                            std::thread::sleep(Duration::from_millis(120));
                        }
                    }
                }
            }

            if overlay_shown {
                if let Some(ov) = app.get_webview_window("overlay") {
                    let _ = ov.hide();
                }
            }

            // ALWAYS release WGC screen capture session right when task finishes -> yellow border vanishes!
            let _ = eng.send(EngineCmd::ReleaseCapture);

            if hid_main {
                if let Some(main_w) = app.get_webview_window("main") {
                    let _ = main_w.unminimize();
                }
            }

            let intent_goal_str = intent_json
                .as_ref()
                .and_then(|v| v.get("goal"))
                .and_then(|g| g.as_str());
            let (report_path, report_url) = match final_answer.as_deref() {
                Some(ans) if !ans.trim().is_empty() => {
                    match config::write_deliverable_report(
                        &run_id,
                        &req.task,
                        intent_goal_str,
                        ans,
                        &cfg.model.model,
                        step_records.len(),
                    ) {
                        Some((p, u)) => (Some(p), Some(u)),
                        None => (None, None),
                    }
                }
                _ => (None, None),
            };

            let run_record = RunRecord {
                id: run_id.clone(),
                task: req.task.clone(),
                started_at,
                finished_at: Some(unix_now()),
                status: final_status,
                summary: final_summary,
                final_answer,
                report_path,
                report_url,
                intent_plan: intent_json,
                mode: req.mode,
                provider: cfg.model.provider.clone(),
                model: cfg.model.model.clone(),
                target: req.target.clone(),
                steps: step_records,
            };
            config::append_run(run_record.clone());

            running.store(false, Ordering::SeqCst);
            paused.store(false, Ordering::SeqCst);
            let _ = app.emit("agent-finished", &run_record);
        })
        .map_err(|e| {
            harness.running.store(false, Ordering::SeqCst);
            format!("无法启动 Agent 线程: {e}")
        })?;

    Ok(ret_id)
}

#[tauri::command]
async fn get_vision_status(engine: State<'_, EngineState>) -> Result<VisionModelStatus, String> {
    let tx = engine.clone_tx()?;
    tauri::async_runtime::spawn_blocking(move || {
        let (rtx, rrx) = mpsc::channel();
        tx.send(EngineCmd::VisionStatus(rtx)).map_err(|_| "engine closed".to_string())?;
        rrx.recv().map_err(|_| "no reply".to_string())
    })
    .await
    .map_err(|e| format!("task join: {e}"))?
}

#[tauri::command]
async fn download_vision_models(engine: State<'_, EngineState>) -> Result<VisionModelStatus, String> {
    let tx = engine.clone_tx()?;
    tauri::async_runtime::spawn_blocking(move || {
        win_cua_core::vision_onnx::download_vision_models()?;
        let (rtx, rrx) = mpsc::channel();
        tx.send(EngineCmd::ReloadVision(rtx)).map_err(|_| "engine closed".to_string())?;
        rrx.recv().map_err(|_| "no reply".to_string())
    })
    .await
    .map_err(|e| format!("task join: {e}"))?
}

#[tauri::command]
fn open_external(target: String) -> Result<(), String> {
    win_cua_core::tools::open_external(&target)
}

#[tauri::command]
fn reveal_path(path: String) -> Result<(), String> {
    win_cua_core::tools::reveal_in_explorer(&path)
}

#[tauri::command]
fn toggle_overlay(app: AppHandle) -> Result<bool, String> {
    let win = app
        .get_webview_window("overlay")
        .ok_or("overlay window not found")?;
    let visible = win.is_visible().unwrap_or(false);
    if visible {
        win.hide().map_err(|e| e.to_string())?;
        Ok(false)
    } else {
        let _ = win.set_ignore_cursor_events(true);
        win.show().map_err(|e| e.to_string())?;
        Ok(true)
    }
}

fn main() {
    // Enforce single desktop instance so duplicate processes never linger with yellow borders.
    #[cfg(windows)]
    if !win_cua_core::probe::acquire_single_instance("Local\\WinCUA_Desktop_SingleInstance") {
        eprintln!("WinCUA Desktop is already running.");
        std::process::exit(0);
    }

    let engine_tx = spawn_engine().expect("failed to initialize WinCuaEngine");
    let engine_tx_for_close = engine_tx.clone();
    let initial_cfg = config::load_config();

    tauri::Builder::default()
        .manage(EngineState {
            tx: Mutex::new(engine_tx),
        })
        .manage(HarnessState {
            config: Mutex::new(initial_cfg),
            running: Arc::new(AtomicBool::new(false)),
            paused: Arc::new(AtomicBool::new(false)),
            cancel: Arc::new(AtomicBool::new(false)),
            steering_queue: Arc::new(Mutex::new(Vec::new())),
            pending_approval: Arc::new(Mutex::new(None)),
        })
        .on_window_event(move |window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { .. } = event {
                    let _ = engine_tx_for_close.send(EngineCmd::ReleaseCapture);
                    window.app_handle().exit(0);
                }
            }
        })
        .setup(|app| {
            if let Some(overlay) = app.get_webview_window("overlay") {
                let _ = overlay.set_ignore_cursor_events(true);
            }

            let show_item = MenuItem::with_id(app, "show", "显示主控台", true, None::<&str>)?;
            let overlay_item = MenuItem::with_id(app, "overlay", "切换透明状态胶囊", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "退出 WinCUA", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &overlay_item, &quit_item])?;

            let _tray = TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .tooltip("WinCUA v2 (双击 Esc 急停)")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.unminimize();
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "overlay" => {
                        let _ = toggle_overlay(app.clone());
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .build(app)?;

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            test_llm_connection,
            run_doctor,
            list_runs,
            clear_runs,
            get_status,
            reset_stop,
            list_windows,
            observe,
            act,
            act_batch,
            start_agent,
            stop_agent,
            pause_agent,
            resume_agent,
            steer_agent,
            resolve_approval,
            get_vision_status,
            download_vision_models,
            open_external,
            reveal_path,
            toggle_overlay
        ])
        .run(tauri::generate_context!())
        .expect("error while running WinCUA Tauri application");
}

#[cfg(test)]
mod react_tests {
    use super::{extract_task_hints, needs_initial_screen_observation};

    #[test]
    fn initial_screen_observation_only_when_needed() {
        assert!(!needs_initial_screen_observation("帮我在浏览器上搜索stepfun新模型并查AA分数", None));
        assert!(needs_initial_screen_observation("帮我点一下当前页面的搜索框", None));
        assert!(needs_initial_screen_observation("任意任务", Some("pid:1234")));
        let hints = extract_task_hints("在小红书搜索 stepfun");
        assert!(hints.iter().any(|h| h == "stepfun"));
    }
}
