use serde::{Deserialize, Serialize};

/// Operating mode for action execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Plan / inspect only, post nothing to the OS.
    #[default]
    DryRun,
    /// Act through UIA patterns, native OS tools, or PostMessageW without moving the cursor.
    Background,
    /// Act with real SendInput mouse & keyboard events (interruptible by user input).
    Drive,
}

/// Process identity: pid + creation FILETIME ticks (prevents PID reuse bugs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TargetBinding {
    pub pid: u32,
    pub start_time: u64,
}

/// Physical display monitor geometry (Per-Monitor DPI v2 -> physical pixels).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub id: u32,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub primary: bool,
}

/// Visible top-level window descriptor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub start_time: u64,
    pub title: String,
    pub process_name: String,
    pub class_name: String,
    /// `[left, top, width, height]` in physical screen pixels.
    pub rect: [i32; 4],
    /// Whether this window belongs to an elevated (Administrator) process (UIPI restricted).
    pub elevated: bool,
}

/// Flattened interactive UI Automation element exposed to the LLM / caller.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiElement {
    /// 1-based element index (`#1`, `#2`, ...) valid for the latest `observe` call.
    pub id: usize,
    pub control_type: String,
    pub name: String,
    pub automation_id: String,
    pub value: Option<String>,
    pub enabled: bool,
    /// `[x, y, w, h]` in **frame pixel coordinates** (matches the returned JPEG).
    pub rect: [i32; 4],
    /// `[x, y, w, h]` in **physical screen pixels**.
    pub screen_rect: [i32; 4],
}

/// One recognized text line from Windows native WinRT OCR.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrLine {
    pub text: String,
    /// `[x, y, w, h]` in **frame pixel coordinates**.
    pub rect: [i32; 4],
}

/// Per-stage micro-timings for one `observe` cycle (6-clock telemetry).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ObserveTimings {
    pub capture_ms: u64,
    pub scale_ms: u64,
    pub uia_ms: u64,
    pub ocr_ms: u64,
    #[serde(default)]
    pub icon_ms: u64,
    pub jpeg_ms: u64,
    pub total_ms: u64,
    pub jpeg_bytes: usize,
    pub cache_hit: bool,
    #[serde(default)]
    pub vision_provider: String,
}

/// Parameters for `observe`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObserveOptions {
    /// 1-based display index (default: 1 = primary monitor).
    #[serde(default = "default_display")]
    pub display: u32,
    /// Optional target process name (e.g. `"notepad"`) or `"pid:1234"`.
    pub target: Option<String>,
    /// Optional ROI crop `[left, top, width, height]` in physical screen pixels.
    pub roi: Option<[i32; 4]>,
    /// Whether to also read the UIA element tree (default: true).
    #[serde(default = "default_true")]
    pub include_uia: bool,
    /// Whether to allow Windows native WinRT OCR (default: false).
    #[serde(default)]
    pub include_ocr: bool,
    /// When true (default), `include_ocr` only runs if UIA returned < 8 elements (saves ~140ms!).
    /// Set `force_ocr: true` for text-only LLMs or explicit OCR inspection.
    #[serde(default)]
    pub force_ocr: bool,
    /// Whether to bake Set-of-Mark (`#id` boxes) directly onto the returned JPEG (default: false).
    #[serde(default)]
    pub draw_som: bool,
    /// Whether to overlay a lightweight 100px coordinate ruler grid onto the JPEG for accurate VLM clicking.
    #[serde(default)]
    pub draw_grid: bool,
    /// Whether to draw a red-white crosshair showing where the previous click landed (closed-loop drift feedback).
    #[serde(default)]
    pub draw_last_click: bool,
    /// Whether to run on-device OmniParser v2 YOLO icon/input-box detection and fuse into `elements`.
    #[serde(default)]
    pub detect_icons: bool,
    /// Maximum JPEG output width in pixels (default: 1280).
    #[serde(default = "default_max_width")]
    pub max_width: u32,
    /// JPEG quality 0.3..=0.95 (default: 0.62 — crisp UI text at ~45% smaller payload).
    #[serde(default = "default_jpeg_quality")]
    pub jpeg_quality: f32,
}

impl Default for ObserveOptions {
    fn default() -> Self {
        Self {
            display: default_display(),
            target: None,
            roi: None,
            include_uia: true,
            include_ocr: false,
            force_ocr: false,
            draw_som: false,
            draw_grid: false,
            draw_last_click: false,
            detect_icons: false,
            max_width: default_max_width(),
            jpeg_quality: default_jpeg_quality(),
        }
    }
}

fn default_display() -> u32 {
    1
}
fn default_true() -> bool {
    true
}
fn default_max_width() -> u32 {
    1280
}
fn default_jpeg_quality() -> f32 {
    0.62
}

/// Result of one `observe` cycle.
#[derive(Debug, Clone)]
pub struct ObserveResult {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Capture region in physical screen pixels: `[left, top, width, height]`.
    pub region: [i32; 4],
    /// Monotonic capture frame version; unchanged means screen pixels did not update.
    pub frame_id: u64,
    pub changed: bool,
    pub target: Option<TargetBinding>,
    pub foreground_elevated: bool,
    pub elements: Vec<UiElement>,
    pub ocr_lines: Vec<OcrLine>,
    /// Frame coordinates `[x, y]` of the red-white previous-click crosshair if one was drawn on this frame.
    pub click_marker: Option<[i32; 2]>,
    pub elapsed_ms: u64,
    pub timings: ObserveTimings,
}

/// Mouse button selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

/// High-level actions supported by the optimized engine.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// Fast native OS tool: focus an already-running app or launch it via Start Menu / ShellExecuteW (<20ms).
    OpenApp { name: String },
    /// Fast native OS tool: open a URL in the default browser or specified browser (`browser`: e.g. "chrome", "edge").
    OpenUrl {
        url: String,
        #[serde(default)]
        browser: Option<String>,
    },
    /// Fast native OS tool: restore & bring a running window to the foreground (<3ms).
    FocusWindow { target: String },
    /// L1 fast web search (no browser screenshot loop needed).
    WebSearch { query: String },
    /// L1 SSRF-safe web page text fetch.
    WebFetch { url: String },
    /// Path-A restricted PowerShell/CLI execution (mutating commands require Approval Gate).
    RunCli { command: String },
    /// On-demand desktop observation (captures 960px coordinate-grid screenshot + UIA + OCR for next turn).
    ObserveScreen {
        #[serde(default)]
        roi: Option<[i32; 4]>,
    },
    /// Foveated Vision Escape Hatch: request a high-resolution crop of `[x, y, w, h]` (frame coords)
    /// on the next turn when compressed spatial text lacks visual clarity.
    InspectRegion { x: i32, y: i32, w: i32, h: i32 },
    /// Click at frame pixel coordinates `(x, y)`.
    Click {
        x: f64,
        y: f64,
        #[serde(default)]
        button: MouseButton,
        #[serde(default)]
        double: bool,
    },
    /// Move pointer to frame pixel coordinates `(x, y)`.
    Move { x: f64, y: f64 },
    /// Scroll wheel at frame pixel coordinates `(x, y)`. `dy > 0` scrolls up, `dy < 0` scrolls down.
    Scroll { x: f64, y: f64, dy: i32 },
    /// Type UTF-8 text (auto-uses fast clipboard paste for Chinese/long/multiline text in Drive mode).
    Type { text: String },
    /// Explicitly paste UTF-8 text via clipboard (backup -> set -> Ctrl+V -> restore).
    Paste { text: String },
    /// Press a key or hotkey combo like `"enter"`, `"ctrl+c"`, `"alt+f4"`, `"ctrl+shift+s"`.
    Press { keys: String },
    /// Press / invoke a UIA element by its `#id` from the latest `observe` (no mouse movement).
    ElementPress { id: usize },
    /// Focus a UIA element by its `#id`.
    ElementFocus { id: usize },
    /// Set/insert text into a UIA element by its `#id` via `ValuePattern` (no mouse movement).
    ElementType { id: usize, text: String },
    /// Sleep for `ms` milliseconds.
    Wait { ms: u64 },
}

/// Result of executing one action.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActResult {
    pub ok: bool,
    pub via: String,
    pub message: String,
}

/// Result of executing a batch of actions sequentially (stops on first failure or Esc×2).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchActResult {
    pub ok: bool,
    pub completed: usize,
    pub total: usize,
    pub results: Vec<ActResult>,
}

/// Current safety monitor state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SafetyStatus {
    pub emergency_stopped: bool,
    pub user_input_count: u64,
    pub hooks_alive: bool,
    pub foreground_elevated: bool,
}
