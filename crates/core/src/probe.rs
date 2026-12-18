//! Process identity (PID + creation FILETIME) and visible top-level window enumeration.

use std::ffi::c_void;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, FILETIME, GetLastError, HANDLE, HWND, LPARAM, RECT, WAIT_TIMEOUT,
};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    CreateMutexW, GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_RESTORE, SetForegroundWindow,
    ShowWindow, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, PCWSTR, PWSTR};

/// Acquire a named per-session Windows mutex so duplicate desktop instances cannot run concurrently.
/// Returns `true` if this process is the sole owner, `false` if another instance already holds it.
pub fn acquire_single_instance(mutex_name: &str) -> bool {
    let wide: Vec<u16> = mutex_name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if CreateMutexW(None, false, PCWSTR(wide.as_ptr())).is_err() {
            return true;
        }
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

use crate::types::{TargetBinding, WindowInfo};

struct ProcessHandle(HANDLE);

impl Drop for ProcessHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn open_process(pid: u32) -> Option<ProcessHandle> {
    if pid == 0 {
        return None;
    }
    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) }
        .ok()
        .map(ProcessHandle)
}

pub fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut c_void)
}

pub fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
    }
    pid
}

/// Process creation time in FILETIME ticks; `None` if exited or inaccessible.
pub fn start_time(pid: u32) -> Option<u64> {
    let p = open_process(pid)?;
    // Signalled means the process has already exited.
    if unsafe { WaitForSingleObject(p.0, 0) } != WAIT_TIMEOUT {
        return None;
    }
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    unsafe { GetProcessTimes(p.0, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    let ticks = ((created.dwHighDateTime as u64) << 32) | (created.dwLowDateTime as u64);
    (ticks != 0).then_some(ticks)
}

pub fn image_path(pid: u32) -> Option<String> {
    let p = open_process(pid)?;
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    unsafe { QueryFullProcessImageNameW(p.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.ok()?;
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

pub fn process_name(pid: u32) -> String {
    image_path(pid)
        .and_then(|p| {
            std::path::Path::new(&p)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
        })
        .unwrap_or_default()
}

pub fn owned_by(h: HWND, target: TargetBinding) -> bool {
    !h.0.is_null() && pid_of(h) == target.pid && start_time(target.pid) == Some(target.start_time)
}

pub fn foreground_hwnd() -> HWND {
    unsafe { GetForegroundWindow() }
}

/// Returns `true` if the given PID is running elevated (Administrator) or inaccessible due to UIPI.
/// Returns `true` for Windows security/credential/UAC system processes that must NEVER receive automated typing.
pub fn is_protected_system_process(proc_name: &str) -> bool {
    let lower = proc_name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "consent.exe" | "credentialuibroker.exe" | "lockapp.exe" | "logonui.exe" | "pickerhost.exe"
    )
}

/// Returns `(hwnd, pid, process_name)` of the current foreground window.
pub fn foreground_window_identity() -> Option<(isize, u32, String)> {
    let h = unsafe { GetForegroundWindow() };
    if h.0.is_null() {
        return None;
    }
    let pid = pid_of(h);
    if pid == 0 {
        return None;
    }
    Some((h.0 as isize, pid, process_name(pid)))
}

/// Bring `(hwnd_raw, expected_pid)` back to the foreground after an Approval Gate modal and verify
/// it actually holds focus (Freefall `TARGET_NOT_IN_FRONT` defense).
pub fn ensure_window_in_front(hwnd_raw: isize, expected_pid: u32, max_wait_ms: u64) -> bool {
    if hwnd_raw == 0 || expected_pid == 0 {
        return true;
    }
    let target = hwnd(hwnd_raw);
    unsafe {
        if IsIconic(target).as_bool() {
            let _ = ShowWindow(target, SW_RESTORE);
        }
        let _ = SetForegroundWindow(target);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(max_wait_ms);
    while std::time::Instant::now() <= deadline {
        if let Some((_, fg_pid, fg_proc)) = foreground_window_identity() {
            if is_protected_system_process(&fg_proc) {
                return false;
            }
            if fg_pid == expected_pid {
                return true;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    false
}

pub fn is_elevated(pid: u32) -> bool {
    let Some(proc_h) = open_process(pid) else {
        return false;
    };
    let mut token = HANDLE::default();
    if unsafe { OpenProcessToken(proc_h.0, TOKEN_QUERY, &mut token) }.is_err() {
        // Access denied on OpenProcessToken for a live process strongly indicates elevation/UIPI.
        return true;
    }
    let mut elev = TOKEN_ELEVATION::default();
    let mut ret_len = 0u32;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elev as *mut _ as *mut c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(token);
    }
    ok && elev.TokenIsElevated != 0
}

pub fn is_foreground_elevated() -> bool {
    let fg = foreground_hwnd();
    if fg.0.is_null() {
        return false;
    }
    let pid = pid_of(fg);
    pid != 0 && pid != std::process::id() && is_elevated(pid)
}

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn window_title(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

unsafe extern "system" fn collect_hwnd(h: HWND, lparam: LPARAM) -> BOOL {
    let out = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    out.push(h);
    BOOL(1)
}

/// Visible, non-cloaked, non-minimized top-level windows in Z-order (topmost first).
pub fn visible_windows() -> Vec<WindowInfo> {
    let mut hwnds: Vec<HWND> = Vec::new();
    if unsafe { EnumWindows(Some(collect_hwnd), LPARAM(&mut hwnds as *mut Vec<HWND> as isize)) }.is_err() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for h in hwnds {
        unsafe {
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                continue;
            }
            let mut cloaked = 0u32;
            let is_cloaked =
                DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4).is_ok()
                    && cloaked != 0;
            if is_cloaked {
                continue;
            }
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            let is_tool = (ex & WS_EX_TOOLWINDOW.0 != 0) && (ex & WS_EX_APPWINDOW.0 == 0);
            if is_tool {
                continue;
            }
            let mut r = RECT::default();
            if DwmGetWindowAttribute(
                h,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut r as *mut RECT as *mut c_void,
                size_of::<RECT>() as u32,
            )
            .is_err()
            {
                let _ = GetWindowRect(h, &mut r);
            }
            let w = r.right - r.left;
            let hh = r.bottom - r.top;
            if w <= 1 || hh <= 1 {
                continue;
            }
            let pid = pid_of(h);
            let Some(st) = start_time(pid) else {
                continue;
            };
            out.push(WindowInfo {
                hwnd: h.0 as isize,
                pid,
                start_time: st,
                title: window_title(h),
                process_name: process_name(pid),
                class_name: class_name(h),
                rect: [r.left, r.top, w, hh],
                elevated: pid != std::process::id() && is_elevated(pid),
            });
        }
    }
    out
}

/// Resolve a target string (`"pid:1234"` or process/title substring like `"notepad"`).
pub fn find_target(spec: &str) -> Result<(TargetBinding, WindowInfo), String> {
    let wins = visible_windows();
    if let Some(pid_str) = spec.strip_prefix("pid:") {
        let pid: u32 = pid_str
            .trim()
            .parse()
            .map_err(|_| format!("invalid pid spec: {spec}"))?;
        let win = wins
            .into_iter()
            .find(|w| w.pid == pid)
            .ok_or_else(|| format!("no visible window found for pid {pid}"))?;
        return Ok((
            TargetBinding {
                pid: win.pid,
                start_time: win.start_time,
            },
            win,
        ));
    }

    let needle = spec.trim().to_ascii_lowercase();
    let needle_exe = if needle.ends_with(".exe") {
        needle.clone()
    } else {
        format!("{needle}.exe")
    };

    // Prefer exact process name match, then substring match on process name or title.
    let found = wins
        .iter()
        .find(|w| w.process_name.to_ascii_lowercase() == needle_exe)
        .or_else(|| {
            wins.iter().find(|w| {
                w.process_name.to_ascii_lowercase().contains(&needle)
                    || w.title.to_ascii_lowercase().contains(&needle)
            })
        })
        .cloned()
        .ok_or_else(|| format!("no visible window matching '{spec}'"))?;

    Ok((
        TargetBinding {
            pid: found.pid,
            start_time: found.start_time,
        },
        found,
    ))
}
