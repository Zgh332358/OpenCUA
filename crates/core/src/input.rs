//! Windows input execution:
//! - Background mode: PostMessageW to the bound target window (pointer never moves).
//! - Drive mode: SendInput tagged with `EVENT_TAG`, modifier guard, Unicode typing with
//!   human-takeover check between characters.

use std::time::Duration;

use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE,
    VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_F10, VK_F11,
    VK_F12, VK_HOME, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RCONTROL,
    VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetGUIThreadInfo, GetSystemMetrics, GetWindowThreadProcessId, PostMessageW, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WM_CHAR, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WindowFromPoint,
};

use crate::monitor::{self, EVENT_TAG};
use crate::probe;
use crate::types::{MouseButton, TargetBinding};

const MODIFIER_VKS: [VIRTUAL_KEY; 8] = [
    VK_LSHIFT,
    VK_RSHIFT,
    VK_LCONTROL,
    VK_RCONTROL,
    VK_LMENU,
    VK_RMENU,
    VK_LWIN,
    VK_RWIN,
];

fn send_inputs(inputs: &[INPUT]) -> Result<(), String> {
    if inputs.is_empty() {
        return Ok(());
    }
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) } as usize;
    if sent < inputs.len() {
        return Err(format!(
            "SendInput blocked by Windows (sent {sent}/{}; foreground window may be elevated)",
            inputs.len()
        ));
    }
    Ok(())
}

fn check_modifier_guard() -> Result<(), String> {
    for vk in MODIFIER_VKS {
        if unsafe { GetAsyncKeyState(vk.0 as i32) } < 0 {
            return Err("user is holding a modifier key; refusing Drive input".into());
        }
    }
    Ok(())
}

fn norm_abs(x: f64, y: f64) -> (i32, i32) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN) as f64;
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN) as f64;
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1) as f64;
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1) as f64;
        let dx = (((x - vx) * 65535.0) / (vw - 1.0).max(1.0))
            .round()
            .clamp(0.0, 65535.0) as i32;
        let dy = (((y - vy) * 65535.0) / (vh - 1.0).max(1.0))
            .round()
            .clamp(0.0, 65535.0) as i32;
        (dx, dy)
    }
}

fn mouse_input(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: EVENT_TAG,
            },
        },
    }
}

fn key_input(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: EVENT_TAG,
            },
        },
    }
}

pub fn drive_move(screen_x: f64, screen_y: f64) -> Result<&'static str, String> {
    check_modifier_guard()?;
    let (dx, dy) = norm_abs(screen_x, screen_y);
    send_inputs(&[mouse_input(
        dx,
        dy,
        0,
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
    )])?;
    Ok("sendinput-move")
}

pub fn drive_click(screen_x: f64, screen_y: f64, button: MouseButton, double: bool) -> Result<&'static str, String> {
    check_modifier_guard()?;
    let (dx, dy) = norm_abs(screen_x, screen_y);
    let (down, up) = match button {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };
    let move_flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    let count = if double { 2 } else { 1 };
    for i in 0..count {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(40));
        }
        send_inputs(&[
            mouse_input(dx, dy, 0, move_flags),
            mouse_input(dx, dy, 0, down),
            mouse_input(dx, dy, 0, up),
        ])?;
    }
    Ok("sendinput-click")
}

pub fn drive_scroll(screen_x: f64, screen_y: f64, dy_notches: i32) -> Result<&'static str, String> {
    check_modifier_guard()?;
    let (dx, dy) = norm_abs(screen_x, screen_y);
    let delta = dy_notches.saturating_mul(120);
    send_inputs(&[
        mouse_input(dx, dy, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK),
        mouse_input(0, 0, delta, MOUSEEVENTF_WHEEL),
    ])?;
    Ok("sendinput-scroll")
}

const CF_UNICODETEXT: u32 = 13;

fn read_clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(None).is_err() {
            return None;
        }
        let result = (|| {
            let h = GetClipboardData(CF_UNICODETEXT).ok()?;
            let ptr = GlobalLock(HGLOBAL(h.0)) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *ptr.add(len) != 0 && len < 1_000_000 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let s = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(HGLOBAL(h.0));
            Some(s)
        })();
        let _ = CloseClipboard();
        result
    }
}

fn write_clipboard_text(text: &str) -> Result<(), String> {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let byte_len = wide.len() * 2;
    unsafe {
        OpenClipboard(None).map_err(|e| format!("OpenClipboard failed: {e}"))?;
        let res = (|| -> Result<(), String> {
            EmptyClipboard().map_err(|e| format!("EmptyClipboard failed: {e}"))?;
            let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len).map_err(|e| format!("GlobalAlloc failed: {e}"))?;
            let dst = GlobalLock(hmem) as *mut u16;
            if dst.is_null() {
                return Err("GlobalLock returned null".into());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            let _ = GlobalUnlock(hmem);
            SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0)))
                .map_err(|e| format!("SetClipboardData failed: {e}"))?;
            Ok(())
        })();
        let _ = CloseClipboard();
        res
    }
}

/// Fast, IME-safe text entry: backup clipboard -> write UTF-16 -> Ctrl+V -> restore clipboard.
pub fn drive_paste(text: &str) -> Result<&'static str, String> {
    check_modifier_guard()?;
    let backup = read_clipboard_text();
    write_clipboard_text(text)?;
    std::thread::sleep(Duration::from_millis(25));
    let paste_res = drive_press("ctrl+v");
    // Give Chromium/Electron/React inputs enough time to asynchronously read CF_UNICODETEXT before restoring.
    std::thread::sleep(Duration::from_millis(180));
    if let Some(prev) = backup {
        let _ = write_clipboard_text(&prev);
    }
    paste_res?;
    Ok("clipboard-paste")
}

pub fn drive_type(text: &str) -> Result<&'static str, String> {
    check_modifier_guard()?;
    // Auto-route long, multiline, or non-ASCII (e.g. Chinese) text via clipboard paste to avoid IME issues.
    if text.chars().count() > 16 || text.contains('\n') || !text.is_ascii() {
        return drive_paste(text);
    }
    let start_user = monitor::user_input_count();
    let units: Vec<u16> = text.encode_utf16().collect();
    for (idx, &u) in units.iter().enumerate() {
        if idx > 0 {
            std::thread::sleep(Duration::from_millis(12));
            if monitor::is_emergency_stopped() || monitor::user_input_count() != start_user {
                return Err("typing aborted by user input or emergency stop".into());
            }
        }
        send_inputs(&[
            key_input(0, u, KEYEVENTF_UNICODE),
            key_input(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
        ])?;
    }
    Ok("sendinput-type")
}

fn parse_vk(token: &str) -> Result<u16, String> {
    let t = token.trim().to_ascii_lowercase();
    let vk = match t.as_str() {
        "ctrl" | "control" => VK_CONTROL.0,
        "shift" => VK_SHIFT.0,
        "alt" | "opt" | "option" => VK_MENU.0,
        "win" | "super" | "meta" | "lwin" => VK_LWIN.0,
        "cmd" | "command" => VK_LWIN.0,
        "enter" | "return" => VK_RETURN.0,
        "tab" => VK_TAB.0,
        "space" | "spacebar" => VK_SPACE.0,
        "esc" | "escape" => VK_ESCAPE.0,
        "backspace" | "back" | "bksp" => VK_BACK.0,
        "delete" | "del" | "forwarddelete" => VK_DELETE.0,
        "up" | "arrowup" => VK_UP.0,
        "down" | "arrowdown" => VK_DOWN.0,
        "left" | "arrowleft" => VK_LEFT.0,
        "right" | "arrowright" => VK_RIGHT.0,
        "home" => VK_HOME.0,
        "end" => VK_END.0,
        "pageup" | "pgup" => VK_PRIOR.0,
        "pagedown" | "pgdn" => VK_NEXT.0,
        "f1" => VK_F1.0,
        "f2" => VK_F2.0,
        "f3" => VK_F3.0,
        "f4" => VK_F4.0,
        "f5" => VK_F5.0,
        "f6" => VK_F6.0,
        "f7" => VK_F7.0,
        "f8" => VK_F8.0,
        "f9" => VK_F9.0,
        "f10" => VK_F10.0,
        "f11" => VK_F11.0,
        "f12" => VK_F12.0,
        s if s.len() == 1 => {
            let b = s.as_bytes()[0].to_ascii_uppercase();
            if b.is_ascii_alphanumeric() {
                b as u16
            } else {
                return Err(format!("unsupported key: {token}"));
            }
        }
        _ => return Err(format!("unknown key: {token}")),
    };
    Ok(vk)
}

/// Normalize cross-platform hotkey chords for Windows:
/// When an LLM emits macOS-style `cmd+c`, `cmd+l`, `cmd+v`, `cmd+shift+t`, translate `cmd`/`command`
/// to `ctrl` so `cmd+l` focuses the browser address bar instead of locking Windows (`Win+L`)!
pub fn normalize_chord_vks(keys_spec: &str) -> Result<Vec<u16>, String> {
    let raw_tokens: Vec<String> = keys_spec
        .split('+')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if raw_tokens.is_empty() {
        return Err("empty key specification".into());
    }
    let is_chord = raw_tokens.len() > 1;
    let mut vks = Vec::with_capacity(raw_tokens.len());
    for (idx, tok) in raw_tokens.iter().enumerate() {
        let mapped = if is_chord && idx + 1 < raw_tokens.len() && (tok == "cmd" || tok == "command") {
            "ctrl"
        } else {
            tok.as_str()
        };
        vks.push(parse_vk(mapped)?);
    }
    Ok(vks)
}

pub fn drive_press(keys_spec: &str) -> Result<&'static str, String> {
    check_modifier_guard()?;
    let vks = normalize_chord_vks(keys_spec)?;
    if vks.len() == 1 {
        send_inputs(&[
            key_input(vks[0], 0, KEYBD_EVENT_FLAGS(0)),
            key_input(vks[0], 0, KEYEVENTF_KEYUP),
        ])?;
    } else {
        // Stagger modifier-down -> primary key -> modifier-up so Chromium/Electron reliably register Ctrl+V / Ctrl+A.
        // Always release modifiers even if the primary key send fails so Ctrl/Shift/Alt never get stuck.
        let mods = &vks[..vks.len() - 1];
        let main_vk = vks[vks.len() - 1];
        let mod_downs: Vec<INPUT> = mods
            .iter()
            .map(|&vk| key_input(vk, 0, KEYBD_EVENT_FLAGS(0)))
            .collect();
        let mod_ups: Vec<INPUT> = mods
            .iter()
            .rev()
            .map(|&vk| key_input(vk, 0, KEYEVENTF_KEYUP))
            .collect();

        send_inputs(&mod_downs)?;
        std::thread::sleep(Duration::from_millis(15));
        let main_res = (|| -> Result<(), String> {
            send_inputs(&[key_input(main_vk, 0, KEYBD_EVENT_FLAGS(0))])?;
            std::thread::sleep(Duration::from_millis(12));
            send_inputs(&[key_input(main_vk, 0, KEYEVENTF_KEYUP)])?;
            Ok(())
        })();
        std::thread::sleep(Duration::from_millis(15));
        let up_res = send_inputs(&mod_ups);
        main_res?;
        up_res?;
    }
    Ok("sendinput-press")
}

// --- Background mode (PostMessageW to bound target window, never moves pointer) ---

fn point_lparam(x: i32, y: i32) -> isize {
    (((y as i16) as u16 as usize) << 16 | ((x as i16) as u16 as usize)) as isize
}

pub fn background_click(
    screen_x: f64,
    screen_y: f64,
    button: MouseButton,
    target: TargetBinding,
) -> Result<&'static str, String> {
    let pt = POINT {
        x: screen_x.floor() as i32,
        y: screen_y.floor() as i32,
    };
    let h = unsafe { WindowFromPoint(pt) };
    if !probe::owned_by(h, target) {
        return Err("point is not over the bound target window".into());
    }
    let mut client = pt;
    unsafe {
        let _ = ScreenToClient(h, &mut client);
    }
    let lp = LPARAM(point_lparam(client.x, client.y));
    let (down, up, wparam) = match button {
        MouseButton::Left => (WM_LBUTTONDOWN, WM_LBUTTONUP, 0x0001usize),
        MouseButton::Right => (WM_RBUTTONDOWN, WM_RBUTTONUP, 0x0002usize),
        MouseButton::Middle => (WM_MBUTTONDOWN, WM_MBUTTONUP, 0x0010usize),
    };
    unsafe {
        PostMessageW(Some(h), down, WPARAM(wparam), lp).map_err(|e| format!("post down: {e}"))?;
        PostMessageW(Some(h), up, WPARAM(0), lp).map_err(|e| format!("post up: {e}"))?;
    }
    Ok("postmessage-click")
}

pub fn background_scroll(
    screen_x: f64,
    screen_y: f64,
    dy_notches: i32,
    target: TargetBinding,
) -> Result<&'static str, String> {
    let pt = POINT {
        x: screen_x.floor() as i32,
        y: screen_y.floor() as i32,
    };
    let h = unsafe { WindowFromPoint(pt) };
    if !probe::owned_by(h, target) {
        return Err("point is not over the bound target window".into());
    }
    let delta = dy_notches.saturating_mul(120) as i16 as u16 as usize;
    let wp = WPARAM(delta << 16);
    let lp = LPARAM(point_lparam(pt.x, pt.y));
    unsafe {
        PostMessageW(Some(h), WM_MOUSEWHEEL, wp, lp).map_err(|e| format!("post wheel: {e}"))?;
    }
    Ok("postmessage-scroll")
}

fn target_focus_hwnd(target: TargetBinding, fallback: HWND) -> Result<HWND, String> {
    unsafe {
        let tid = GetWindowThreadProcessId(fallback, None);
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(tid, &mut gui).is_ok() {
            for candidate in [gui.hwndFocus, gui.hwndCaret, gui.hwndActive] {
                if probe::owned_by(candidate, target) {
                    return Ok(candidate);
                }
            }
        }
    }
    if probe::owned_by(fallback, target) {
        Ok(fallback)
    } else {
        Err("target window is no longer owned by bound process".into())
    }
}

pub fn background_type(text: &str, target: TargetBinding, fallback_hwnd: HWND) -> Result<&'static str, String> {
    let h = target_focus_hwnd(target, fallback_hwnd)?;
    for u in text.encode_utf16() {
        unsafe {
            PostMessageW(Some(h), WM_CHAR, WPARAM(u as usize), LPARAM(1))
                .map_err(|e| format!("post char: {e}"))?;
        }
    }
    Ok("postmessage-type")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_macos_cmd_chords_to_ctrl_and_keeps_standalone_win() {
        // cmd+l must map to Ctrl+L (browser address bar), NOT Win+L (lock screen!)
        assert_eq!(normalize_chord_vks("cmd+l").unwrap(), vec![VK_CONTROL.0, b'L' as u16]);
        assert_eq!(
            normalize_chord_vks("command+shift+t").unwrap(),
            vec![VK_CONTROL.0, VK_SHIFT.0, b'T' as u16]
        );
        // Standalone win key still presses LWIN
        assert_eq!(normalize_chord_vks("win").unwrap(), vec![VK_LWIN.0]);
        // Aliases
        assert_eq!(normalize_chord_vks("opt+f4").unwrap(), vec![VK_MENU.0, VK_F4.0]);
        assert_eq!(normalize_chord_vks("bksp").unwrap(), vec![VK_BACK.0]);
    }
}
