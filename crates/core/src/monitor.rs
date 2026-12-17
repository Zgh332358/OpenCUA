//! Low-level keyboard & mouse monitor (WH_KEYBOARD_LL / WH_MOUSE_LL) on a dedicated thread.
//!
//! - Never swallows input (always calls `CallNextHookEx`).
//! - Ignores events tagged with `EVENT_TAG` (injected by our own `SendInput`).
//! - Double-Esc within 1.0s latches `EMERGENCY_STOPPED`.
//! - Increments `USER_INPUT` counter on human key/button/wheel events so Drive typing aborts immediately.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::time::Instant;

use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT,
    PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN,
    WM_SYSKEYDOWN,
};

use crate::types::SafetyStatus;

/// Tag written into `dwExtraInfo` by our own `SendInput` calls so our hooks ignore them.
pub const EVENT_TAG: usize = 0x5749_4E43_5541_0001; // "WINCUA\x00\x01"

const DOUBLE_ESC_WINDOW_MS: u64 = 1000;

static CLOCK: OnceLock<Instant> = OnceLock::new();
static LAST_ESC_MS: AtomicU64 = AtomicU64::new(0);
static EMERGENCY_STOPPED: AtomicBool = AtomicBool::new(false);
static HOOKS_ALIVE: AtomicBool = AtomicBool::new(false);
static USER_INPUT: AtomicU64 = AtomicU64::new(0);

fn elapsed_ms() -> u64 {
    CLOCK.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

pub fn is_emergency_stopped() -> bool {
    EMERGENCY_STOPPED.load(Ordering::SeqCst)
}

pub fn reset_emergency_stop() {
    EMERGENCY_STOPPED.store(false, Ordering::SeqCst);
    LAST_ESC_MS.store(0, Ordering::SeqCst);
}

pub fn user_input_count() -> u64 {
    if !HOOKS_ALIVE.load(Ordering::SeqCst) {
        return u64::MAX;
    }
    USER_INPUT.load(Ordering::SeqCst)
}

pub fn safety_status() -> SafetyStatus {
    SafetyStatus {
        emergency_stopped: is_emergency_stopped(),
        user_input_count: USER_INPUT.load(Ordering::SeqCst),
        hooks_alive: HOOKS_ALIVE.load(Ordering::SeqCst),
        foreground_elevated: crate::probe::is_foreground_elevated(),
    }
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if k.dwExtraInfo != EVENT_TAG {
            let msg = wparam.0 as u32;
            if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                USER_INPUT.fetch_add(1, Ordering::SeqCst);
                if k.vkCode == VK_ESCAPE.0 as u32 {
                    let now = elapsed_ms();
                    let prev = LAST_ESC_MS.swap(now, Ordering::SeqCst);
                    if prev > 0 && now.saturating_sub(prev) <= DOUBLE_ESC_WINDOW_MS {
                        EMERGENCY_STOPPED.store(true, Ordering::SeqCst);
                    }
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let m = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        if m.dwExtraInfo != EVENT_TAG {
            let msg = wparam.0 as u32;
            if matches!(
                msg,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL
            ) {
                USER_INPUT.fetch_add(1, Ordering::SeqCst);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Handle owning the background hook thread. Dropping it unhooks cleanly.
pub struct SafetyMonitor {
    thread_id: u32,
}

impl SafetyMonitor {
    pub fn start() -> Result<Self, String> {
        let _ = elapsed_ms();
        let (tx, rx) = channel::<Result<u32, String>>();
        std::thread::Builder::new()
            .name("win-cua-monitor".into())
            .spawn(move || unsafe {
                let module = GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
                let kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), module, 0);
                let ms = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), module, 0);
                let (kb, ms) = match (kb, ms) {
                    (Ok(kb), Ok(ms)) => (kb, ms),
                    (kb, ms) => {
                        if let Ok(h) = kb {
                            let _ = UnhookWindowsHookEx(h);
                        }
                        if let Ok(h) = ms {
                            let _ = UnhookWindowsHookEx(h);
                        }
                        let _ = tx.send(Err("failed to install WH_KEYBOARD_LL / WH_MOUSE_LL hooks".into()));
                        return;
                    }
                };
                HOOKS_ALIVE.store(true, Ordering::SeqCst);
                let _ = tx.send(Ok(GetCurrentThreadId()));

                let mut msg = MSG::default();
                loop {
                    let r = GetMessageW(&mut msg, None, 0, 0).0;
                    if r <= 0 {
                        break;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                HOOKS_ALIVE.store(false, Ordering::SeqCst);
                let _ = UnhookWindowsHookEx(kb);
                let _ = UnhookWindowsHookEx(ms);
            })
            .map_err(|e| format!("failed to spawn monitor thread: {e}"))?;

        let thread_id = rx
            .recv()
            .map_err(|_| "monitor thread exited unexpectedly".to_string())??;
        Ok(Self { thread_id })
    }
}

impl Drop for SafetyMonitor {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}
