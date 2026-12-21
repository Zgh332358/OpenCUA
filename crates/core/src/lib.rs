//! `win-cua-core`: High-Performance Windows Computer-Use Engine.
//!
//! Optimized software pipeline:
//! 1. Per-Monitor DPI v2 + COM MTA init
//! 2. `Windows.Graphics.Capture` + cached D3D11 Staging + zero-copy fused crop/downscale + JPEG cache (`capture`)
//! 3. `IUIAutomation` offscreen-pruned CacheRequest tree & pointer-free actions (`ax`)
//! 4. Zero-dependency Set-of-Mark (`#id` visual overlay) (`som`)
//! 5. Adaptive Windows WinRT OCR fallback (`ocr`)
//! 6. Native Windows OS tools: `open_app`, `open_url`, `focus_window` (`tools`) + 0-LLM instant fast-path (`instant`)
//! 7. Background (`PostMessageW`) & Drive (`SendInput` + IME-safe Clipboard paste) (`input`)
//! 8. Low-level `WH_KEYBOARD_LL` / `WH_MOUSE_LL` Esc×2 emergency stop + UIPI elevation check (`monitor`, `probe`)

pub mod attention;
pub mod cli_sandbox;
pub mod command_dsl;
pub mod instant;
pub mod notebook;
pub mod sim_harness;
pub mod step_governor;
pub mod types;
pub mod web_tools;

#[cfg(windows)]
pub mod ax;
#[cfg(windows)]
pub mod capture;
#[cfg(windows)]
pub mod input;
#[cfg(windows)]
pub mod monitor;
#[cfg(windows)]
pub mod ocr;
#[cfg(windows)]
pub mod probe;
#[cfg(windows)]
pub mod som;
#[cfg(windows)]
pub mod tools;
#[cfg(windows)]
pub mod vision_onnx;

pub use types::*;

#[cfg(windows)]
#[derive(PartialEq, Eq)]
struct JpegCacheKey {
    stream_key: isize,
    frame_id: u64,
    roi: Option<[i32; 4]>,
    max_width: u32,
    draw_som: bool,
    draw_grid: bool,
    click_marker: Option<[i32; 2]>,
    quality_bits: u32,
    uia_count: usize,
}

/// Normalize frame coordinates: if a VLM emits fractional `[0.0, 1.0]` coordinates
/// (e.g. `(0.52, 0.38)` or `(0.0, 0.5)`), scale them cleanly into `[0..frame_w, 0..frame_h]`.
/// Integer pixel coordinates (including `(0, 0)` and `(1, 1)`) pass through untouched.
pub fn normalize_frame_coord(fx: f64, fy: f64, frame_w: u32, frame_h: u32) -> (f64, f64) {
    let in_unit = (0.0..=1.0).contains(&fx) && (0.0..=1.0).contains(&fy);
    let has_fraction = (fx > 0.0 && fx < 1.0) || (fy > 0.0 && fy < 1.0);
    if in_unit && has_fraction {
        (fx * frame_w.max(1) as f64, fy * frame_h.max(1) as f64)
    } else {
        (fx, fy)
    }
}

#[cfg(windows)]
pub struct WinCuaEngine {
    capturer: capture::ScreenCapturer,
    uia: ax::UiaBackend,
    ocr: Option<ocr::WinOcr>,
    vision: vision_onnx::OnnxVisionEngine,
    _monitor: monitor::SafetyMonitor,
    last_region: [i32; 4],
    last_frame_size: [u32; 2],
    last_stream_key: isize,
    last_target: Option<(TargetBinding, isize)>,
    /// Physical screen coordinates `(sx, sy)` of the most recent click, used once to draw a
    /// red-white crosshair on the next observed frame for closed-loop drift feedback.
    last_click_screen: Option<(f64, f64)>,
    jpeg_cache: Option<(JpegCacheKey, Vec<u8>)>,
}

#[cfg(windows)]
impl WinCuaEngine {
    /// Initialize DPI awareness, COM MTA, WGC capturer, UIA client, WinRT OCR, and Esc×2 safety hooks.
    pub fn new() -> Result<Self, String> {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            if hr.is_err() {
                return Err(format!("CoInitializeEx failed: {}", windows::core::Error::from(hr)));
            }
        }

        let capturer = capture::ScreenCapturer::new()?;
        let uia = ax::UiaBackend::new()?;
        let ocr = ocr::WinOcr::new().ok();
        let vision = vision_onnx::OnnxVisionEngine::try_load();
        let monitor = monitor::SafetyMonitor::start()?;

        Ok(Self {
            capturer,
            uia,
            ocr,
            vision,
            _monitor: monitor,
            last_region: [0, 0, 1920, 1080],
            last_frame_size: [1920, 1080],
            last_stream_key: -1,
            last_target: None,
            last_click_screen: None,
            jpeg_cache: None,
        })
    }

    pub fn displays(&mut self) -> Vec<DisplayInfo> {
        self.capturer.displays()
    }

    pub fn windows(&self) -> Vec<WindowInfo> {
        probe::visible_windows()
    }

    pub fn safety_status(&self) -> SafetyStatus {
        monitor::safety_status()
    }

    pub fn reset_emergency_stop(&self) {
        monitor::reset_emergency_stop();
    }

    /// Event-driven smart settle: waits up to `max_wait_ms` for the screen to actually change.
    pub fn wait_for_screen_change(&mut self, max_wait_ms: u64) -> bool {
        self.capturer.wait_for_change(self.last_stream_key, max_wait_ms)
    }

    /// Close all Windows.Graphics.Capture sessions immediately so the Windows yellow border disappears.
    pub fn release_capture(&mut self) {
        self.capturer.close_all();
        self.jpeg_cache = None;
    }

    pub fn has_active_capture(&self) -> bool {
        self.capturer.has_active_streams()
    }

    /// Return current status of on-device ONNX vision models (`OmniParser v2` + `PP-OCRv5 Mobile`).
    pub fn vision_status(&self) -> vision_onnx::VisionModelStatus {
        self.vision.status()
    }

    /// Reload on-device ONNX vision sessions (e.g. after downloading models).
    pub fn reload_vision_models(&mut self) -> vision_onnx::VisionModelStatus {
        self.vision = vision_onnx::OnnxVisionEngine::try_load();
        self.vision.status()
    }

    /// Map a frame-space ROI `[x, y, w, h]` into physical screen pixel coordinates `[left, top, w, h]`.
    pub fn frame_rect_to_screen(&self, rect: [i32; 4]) -> [i32; 4] {
        let sx = self.last_region[2] as f64 / self.last_frame_size[0].max(1) as f64;
        let sy = self.last_region[3] as f64 / self.last_frame_size[1].max(1) as f64;
        [
            self.last_region[0] + (rect[0] as f64 * sx).round() as i32,
            self.last_region[1] + (rect[1] as f64 * sy).round() as i32,
            ((rect[2] as f64 * sx).round() as i32).max(64),
            ((rect[3] as f64 * sy).round() as i32).max(64),
        ]
    }

    /// Capture screen (or target window, or ROI crop), read offscreen-pruned UIA tree,
    /// run adaptive WinRT OCR (auto-skipped when UIA is rich unless `force_ocr` is set),
    /// bake optional SoM overlay, and encode JPEG with static-frame caching.
    pub fn observe(&mut self, opts: &ObserveOptions) -> Result<ObserveResult, String> {
        let t0 = std::time::Instant::now();
        let max_w = if opts.max_width == 0 { 1280 } else { opts.max_width };
        let quality = if opts.jpeg_quality <= 0.0 { 0.62 } else { opts.jpeg_quality.clamp(0.3, 0.95) };

        let (mut bgra, region, frame_id, changed, stream_key, capture_ms, mut scale_ms, target_binding, uia_hwnd) =
            if let Some(spec) = &opts.target {
                let (binding, win) = probe::find_target(spec)?;
                let (img, reg, fid, chg, skey, cap_ms, sc_ms) =
                    self.capturer.capture_window_bgra(win.hwnd, win.rect, opts.roi, max_w)?;
                (img, reg, fid, chg, skey, cap_ms, sc_ms, Some(binding), Some(win.hwnd))
            } else {
                let (img, reg, fid, chg, skey, cap_ms, sc_ms) =
                    self.capturer.capture_monitor_bgra(opts.display.max(1), opts.roi, max_w)?;
                let fg = probe::foreground_hwnd();
                let my_pid = std::process::id();
                let uia_raw = if !fg.0.is_null() && probe::pid_of(fg) != my_pid {
                    Some(fg.0 as isize)
                } else {
                    probe::visible_windows()
                        .into_iter()
                        .find(|w| w.pid != my_pid)
                        .map(|w| w.hwnd)
                };
                (img, reg, fid, chg, skey, cap_ms, sc_ms, None, uia_raw)
            };

        let width = bgra.width;
        let height = bgra.height;
        self.last_region = region;
        self.last_frame_size = [width.max(1), height.max(1)];
        self.last_stream_key = stream_key;
        self.last_target = target_binding.and_then(|b| uia_hwnd.map(|h| (b, h)));

        let t_uia = std::time::Instant::now();
        let mut elements = if opts.include_uia {
            if let Some(h) = uia_hwnd {
                self.uia
                    .read_window(probe::hwnd(h), region, [width, height])
                    .unwrap_or_default()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        let uia_ms = t_uia.elapsed().as_millis() as u64;

        // On-device ONNX Vision (OmniParser v2 YOLO + PP-OCRv5 Mobile + 8x4 dirty-tile cache)
        // with automatic fallback to Windows native WinRT OCR when local ONNX weights are absent.
        let should_run_ocr = opts.include_ocr && (opts.force_ocr || elements.len() < 8);
        let want_icons = opts.detect_icons && self.vision.has_icon_detect();
        let want_onnx_ocr = should_run_ocr && self.vision.has_ocr();

        let (ocr_lines, ocr_ms, icon_ms, vision_provider) = if want_icons || want_onnx_ocr {
            let vout = self.vision.analyze(&bgra, want_icons, want_onnx_ocr);
            let mut ocr_res = vout.ocr_lines;
            let mut o_ms = vout.ocr_ms;
            if should_run_ocr && !want_onnx_ocr {
                let t_ocr = std::time::Instant::now();
                ocr_res = self
                    .ocr
                    .as_ref()
                    .and_then(|o| o.recognize(&bgra).ok())
                    .unwrap_or_default();
                o_ms = t_ocr.elapsed().as_millis() as u64;
            }
            if want_icons && !vout.icons.is_empty() {
                vision_onnx::fuse_icons_into_elements(&mut elements, &vout.icons, &ocr_res, region, [width, height]);
            }
            let prov = if vout.cache_hit {
                format!("{}(cache)", self.vision.status().provider)
            } else if vout.partial_roi {
                format!("{}(dirty-roi)", self.vision.status().provider)
            } else {
                self.vision.status().provider
            };
            (ocr_res, o_ms, vout.icon_ms, prov)
        } else {
            let t_ocr = std::time::Instant::now();
            let lines = if should_run_ocr {
                self.ocr
                    .as_ref()
                    .and_then(|o| o.recognize(&bgra).ok())
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let o_ms = if should_run_ocr {
                t_ocr.elapsed().as_millis() as u64
            } else {
                0
            };
            let prov = if should_run_ocr {
                "WinRT".to_string()
            } else {
                "none".to_string()
            };
            (lines, o_ms, 0u64, prov)
        };

        // Project last click (if requested and inside this frame's screen region) into frame space.
        let click_marker = if opts.draw_last_click {
            self.last_click_screen.take().and_then(|(sx, sy)| {
                let rx = sx - region[0] as f64;
                let ry = sy - region[1] as f64;
                if rx >= 0.0 && ry >= 0.0 && rx <= region[2] as f64 && ry <= region[3] as f64 {
                    let fx = (rx * width.max(1) as f64 / region[2].max(1) as f64).round() as i32;
                    let fy = (ry * height.max(1) as f64 / region[3].max(1) as f64).round() as i32;
                    Some([fx.clamp(0, width.saturating_sub(1) as i32), fy.clamp(0, height.saturating_sub(1) as i32)])
                } else {
                    None
                }
            })
        } else {
            None
        };

        let cache_key = JpegCacheKey {
            stream_key,
            frame_id,
            roi: opts.roi,
            max_width: max_w,
            draw_som: opts.draw_som,
            draw_grid: opts.draw_grid,
            click_marker,
            quality_bits: quality.to_bits(),
            uia_count: if opts.draw_som { elements.len() } else { 0 },
        };

        // Single unified overlay + JPEG cache path (ensures draw_grid, draw_som, and click_marker
        // are applied consistently on both fresh and cache-missed frames).
        let cached_hit = if !changed {
            self.jpeg_cache
                .as_ref()
                .and_then(|(k, cached)| (*k == cache_key).then(|| cached.clone()))
        } else {
            None
        };

        let (jpeg, jpeg_ms, cache_hit) = if let Some(cached) = cached_hit {
            (cached, 0u64, true)
        } else {
            let t_som = std::time::Instant::now();
            if opts.draw_grid {
                som::draw_coord_grid(&mut bgra, 100);
            }
            if opts.draw_som && !elements.is_empty() {
                som::draw_som_overlay(&mut bgra, &elements);
            }
            if let Some([mx, my]) = click_marker {
                som::draw_click_marker(&mut bgra, mx, my);
            }
            scale_ms += t_som.elapsed().as_millis() as u64;
            let t_jpg = std::time::Instant::now();
            let encoded = self.capturer.encode_jpeg(&bgra, quality)?;
            let jms = t_jpg.elapsed().as_millis() as u64;
            self.jpeg_cache = Some((cache_key, encoded.clone()));
            (encoded, jms, false)
        };

        let total_ms = t0.elapsed().as_millis() as u64;
        let jpeg_bytes = jpeg.len();

        Ok(ObserveResult {
            jpeg,
            width,
            height,
            region,
            frame_id,
            changed,
            target: target_binding,
            foreground_elevated: probe::is_foreground_elevated(),
            elements,
            ocr_lines,
            click_marker,
            elapsed_ms: total_ms,
            timings: ObserveTimings {
                capture_ms,
                scale_ms,
                uia_ms,
                ocr_ms,
                icon_ms,
                jpeg_ms,
                total_ms,
                jpeg_bytes,
                cache_hit,
                vision_provider,
            },
        })
    }

    fn frame_to_screen(&self, fx: f64, fy: f64) -> (f64, f64) {
        let (nfx, nfy) = normalize_frame_coord(fx, fy, self.last_frame_size[0], self.last_frame_size[1]);
        let sx = self.last_region[0] as f64 + nfx * (self.last_region[2] as f64 / self.last_frame_size[0].max(1) as f64);
        let sy = self.last_region[1] as f64 + nfy * (self.last_region[3] as f64 / self.last_frame_size[1].max(1) as f64);
        (sx, sy)
    }

    /// Execute one action under the specified mode (`dry-run`, `background`, or `drive`).
    pub fn act(&mut self, mode: Mode, action: &Action) -> ActResult {
        if monitor::is_emergency_stopped() {
            return ActResult {
                ok: false,
                via: "safety-stop".into(),
                message: "Emergency stop active (Esc pressed twice). Call reset_stop to resume.".into(),
            };
        }

        if mode == Mode::DryRun {
            return ActResult {
                ok: true,
                via: "dry-run".into(),
                message: format!("dry-run planned: {action:?}"),
            };
        }

        // Fast native OS tools work in BOTH Background and Drive modes without moving the mouse!
        match action {
            Action::OpenApp { name } => {
                self.last_click_screen = None;
                return match tools::open_app(name) {
                    Ok((via, msg)) => ActResult {
                        ok: true,
                        via: via.into(),
                        message: msg,
                    },
                    Err(e) => ActResult {
                        ok: false,
                        via: "error".into(),
                        message: e,
                    },
                };
            }
            Action::OpenUrl { url, browser } => {
                self.last_click_screen = None;
                return match tools::open_url(url, browser.as_deref()) {
                    Ok((via, msg)) => ActResult {
                        ok: true,
                        via: via.into(),
                        message: msg,
                    },
                    Err(e) => ActResult {
                        ok: false,
                        via: "error".into(),
                        message: e,
                    },
                };
            }
            Action::FocusWindow { target } => {
                self.last_click_screen = None;
                return match tools::focus_window(target) {
                    Ok(msg) => ActResult {
                        ok: true,
                        via: "os-focus".into(),
                        message: msg,
                    },
                    Err(e) => ActResult {
                        ok: false,
                        via: "error".into(),
                        message: e,
                    },
                };
            }
            Action::WebSearch { query } => {
                return match web_tools::web_search(query, 5) {
                    Ok(hits) => {
                        let summary = hits
                            .iter()
                            .enumerate()
                            .map(|(i, h)| format!("{}. {} ({})\n   {}", i + 1, h.title, h.url, h.snippet))
                            .collect::<Vec<_>>()
                            .join("\n");
                        ActResult {
                            ok: true,
                            via: "l1-web-search".into(),
                            message: summary,
                        }
                    }
                    Err(e) => ActResult {
                        ok: false,
                        via: "error".into(),
                        message: e,
                    },
                };
            }
            Action::WebFetch { url } => {
                return match web_tools::web_fetch(url, 3500) {
                    Ok(page) => ActResult {
                        ok: true,
                        via: "l1-web-fetch".into(),
                        message: format!("[{}] ({}ms)\n{}", page.title, page.elapsed_ms, page.text),
                    },
                    Err(e) => ActResult {
                        ok: false,
                        via: "error".into(),
                        message: e,
                    },
                };
            }
            Action::RunCli { command } => {
                return match cli_sandbox::run_restricted_cli(command, None) {
                    Ok(out) => {
                        let combined = if out.stderr.is_empty() {
                            out.stdout
                        } else if out.stdout.is_empty() {
                            format!("stderr: {}", out.stderr)
                        } else {
                            format!("{}\nstderr: {}", out.stdout, out.stderr)
                        };
                        ActResult {
                            ok: out.ok,
                            via: if out.readonly { "l1-cli-ro" } else { "l1-cli" }.into(),
                            message: format!("(exit={}, {}ms)\n{}", out.exit_code, out.elapsed_ms, combined),
                        }
                    }
                    Err(e) => ActResult {
                        ok: false,
                        via: "cli-blocked".into(),
                        message: e,
                    },
                };
            }
            Action::ObserveScreen { roi } => {
                return ActResult {
                    ok: true,
                    via: "observe-screen".into(),
                    message: format!("queued live screen observation (roi={roi:?})"),
                };
            }
            Action::InspectRegion { x, y, w, h } => {
                return ActResult {
                    ok: true,
                    via: "foveated-roi".into(),
                    message: format!("queued high-res ROI inspection [{x},{y},{w},{h}]"),
                };
            }
            _ => {}
        }

        if mode == Mode::Drive && probe::is_foreground_elevated() {
            return ActResult {
                ok: false,
                via: "uipi-blocked".into(),
                message: "Foreground window is running as Administrator (UIPI blocks non-elevated SendInput).".into(),
            };
        }

        let res: Result<&'static str, String> = match action {
            Action::Wait { ms } => {
                std::thread::sleep(std::time::Duration::from_millis((*ms).min(10_000)));
                Ok("wait")
            }
            Action::ElementPress { id } => self.uia.press(*id),
            Action::ElementFocus { id } => self.uia.focus(*id),
            Action::ElementType { id, text } => self.uia.set_value(*id, text),
            Action::Move { x, y } => {
                let (sx, sy) = self.frame_to_screen(*x, *y);
                match mode {
                    Mode::Drive => input::drive_move(sx, sy),
                    Mode::Background => Err("move requires drive mode".into()),
                    Mode::DryRun => unreachable!(),
                }
            }
            Action::Click { x, y, button, double } => {
                let (sx, sy) = self.frame_to_screen(*x, *y);
                let out = match mode {
                    Mode::Drive => input::drive_click(sx, sy, *button, *double),
                    Mode::Background => match self.last_target {
                        Some((binding, _)) => input::background_click(sx, sy, *button, binding),
                        None => Err("background click requires observing with a bound target app".into()),
                    },
                    Mode::DryRun => unreachable!(),
                };
                if out.is_ok() {
                    self.last_click_screen = Some((sx, sy));
                }
                out
            }
            Action::Scroll { x, y, dy } => {
                let (sx, sy) = self.frame_to_screen(*x, *y);
                self.last_click_screen = None;
                match mode {
                    Mode::Drive => input::drive_scroll(sx, sy, *dy),
                    Mode::Background => match self.last_target {
                        Some((binding, _)) => input::background_scroll(sx, sy, *dy, binding),
                        None => Err("background scroll requires observing with a bound target app".into()),
                    },
                    Mode::DryRun => unreachable!(),
                }
            }
            Action::Type { text } => match mode {
                Mode::Drive => input::drive_type(text),
                Mode::Background => match self.last_target {
                    Some((binding, hwnd)) => input::background_type(text, binding, probe::hwnd(hwnd)),
                    None => Err("background type requires observing with a bound target app".into()),
                },
                Mode::DryRun => unreachable!(),
            },
            Action::Paste { text } => match mode {
                Mode::Drive => input::drive_paste(text),
                Mode::Background => match self.last_target {
                    Some((binding, hwnd)) => input::background_type(text, binding, probe::hwnd(hwnd)),
                    None => Err("background paste requires observing with a bound target app".into()),
                },
                Mode::DryRun => unreachable!(),
            },
            Action::Press { keys } => match mode {
                Mode::Drive => input::drive_press(keys),
                Mode::Background => Err("hotkey press requires drive mode".into()),
                Mode::DryRun => unreachable!(),
            },
            Action::OpenApp { .. }
            | Action::OpenUrl { .. }
            | Action::FocusWindow { .. }
            | Action::WebSearch { .. }
            | Action::WebFetch { .. }
            | Action::RunCli { .. }
            | Action::ObserveScreen { .. }
            | Action::InspectRegion { .. } => unreachable!(),
        };

        match res {
            Ok(via) => ActResult {
                ok: true,
                via: via.into(),
                message: "ok".into(),
            },
            Err(e) => ActResult {
                ok: false,
                via: "error".into(),
                message: e,
            },
        }
    }

    /// Execute a sequence of actions atomically, stopping on the first failure or Esc×2.
    pub fn act_batch(&mut self, mode: Mode, actions: &[Action]) -> BatchActResult {
        let mut results = Vec::with_capacity(actions.len());
        let mut all_ok = true;
        for (idx, action) in actions.iter().enumerate() {
            let r = self.act(mode, action);
            let ok = r.ok;
            results.push(r);
            if !ok {
                all_ok = false;
                break;
            }
            // Brief focus settle between clicking/focusing an input box and typing/pasting/pressing keys.
            if mode != Mode::DryRun {
                if let Some(next) = actions.get(idx + 1) {
                    let is_window_switch = matches!(
                        action,
                        Action::FocusWindow { .. } | Action::OpenApp { .. }
                    );
                    let is_focus_trigger = matches!(
                        action,
                        Action::Click { .. } | Action::ElementPress { .. } | Action::ElementFocus { .. }
                    );
                    let next_is_keyboard = matches!(
                        next,
                        Action::Type { .. } | Action::Paste { .. } | Action::Press { .. }
                    );
                    if is_window_switch && !matches!(next, Action::Wait { .. }) {
                        std::thread::sleep(std::time::Duration::from_millis(240));
                    } else if is_focus_trigger && next_is_keyboard {
                        std::thread::sleep(std::time::Duration::from_millis(160));
                    } else if matches!(action, Action::Type { .. } | Action::Paste { .. })
                        && matches!(next, Action::Press { .. })
                    {
                        std::thread::sleep(std::time::Duration::from_millis(80));
                    }
                }
            }
        }
        BatchActResult {
            ok: all_ok,
            completed: results.len(),
            total: actions.len(),
            results,
        }
    }
}

#[cfg(test)]
mod coord_tests {
    use super::normalize_frame_coord;

    #[test]
    fn scales_fractional_unit_coords_and_preserves_pixel_coords() {
        assert_eq!(normalize_frame_coord(0.5, 0.25, 960, 540), (480.0, 135.0));
        assert_eq!(normalize_frame_coord(0.0, 0.5, 960, 540), (0.0, 270.0));
        assert_eq!(normalize_frame_coord(480.0, 220.0, 960, 540), (480.0, 220.0));
        assert_eq!(normalize_frame_coord(0.0, 0.0, 960, 540), (0.0, 0.0));
        assert_eq!(normalize_frame_coord(1.0, 1.0, 960, 540), (1.0, 1.0));
    }
}
