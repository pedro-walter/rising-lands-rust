//! Host implementations of the Win32 imports used by RISING.EXE.
//!
//! The imports as guest code calls them (`shim`) need the emulator (feature `emu`); the message
//! pump, frame pacing and notices here are what the flat machine uses too.

use crate::core::{Core, rd_bytes, rd32, wr32};

#[cfg(feature = "emu")]
mod shim;
#[cfg(feature = "emu")]
pub use shim::*;

/// stdcall argument bytes (or cdecl) for an import.
pub fn arg_bytes(_dll: &str, name: &str) -> (u16, bool) {
    let n: u16 = match name {
        "GetTickCount"
        | "GetCommandLineA"
        | "GetCurrentProcessId"
        | "GetCurrentThreadId"
        | "GetCurrentThread"
        | "GetEnvironmentStrings"
        | "GetLastError"
        | "GetVersion"
        | "TlsAlloc"
        | "WaitMessage"
        | "GetActiveWindow"
        | "timeGetTime" => 0,
        "FindClose"
        | "FreeLibrary"
        | "GetDriveTypeA"
        | "GlobalCompact"
        | "GlobalFree"
        | "GlobalHandle"
        | "GlobalLock"
        | "GlobalMemoryStatus"
        | "GlobalUnlock"
        | "LoadLibraryA"
        | "SetErrorMode"
        | "_lclose"
        | "CloseHandle"
        | "DeleteFileA"
        | "ExitProcess"
        | "ExitThread"
        | "GetFileType"
        | "GetModuleHandleA"
        | "GetStdHandle"
        | "ReleaseMutex"
        | "SetCurrentDirectoryA"
        | "SetEvent"
        | "TlsFree"
        | "TlsGetValue"
        | "DispatchMessageA"
        | "GetAsyncKeyState"
        | "GetCursorPos"
        | "GetSystemMetrics"
        | "MessageBeep"
        | "PostQuitMessage"
        | "RegisterClassA"
        | "SetFocus"
        | "ShowCursor"
        | "TranslateMessage"
        | "UpdateWindow"
        | "GetStockObject"
        | "GetOpenFileNameA" => 1,
        "FindFirstFileA"
        | "FindNextFileA"
        | "GetComputerNameA"
        | "GetProcAddress"
        | "_lcreat"
        | "_lopen"
        | "GetConsoleMode"
        | "GetCurrentDirectoryA"
        | "SetConsoleCtrlHandler"
        | "SetConsoleMode"
        | "SetStdHandle"
        | "TlsSetValue"
        | "WaitForSingleObject"
        | "BeginPaint"
        | "EndPaint"
        | "FindWindowA"
        | "GetWindowRect"
        | "LoadCursorA"
        | "LoadIconA"
        | "SetCursorPos"
        | "ShowWindow"
        | "UnregisterClassA"
        | "GetUserNameA" => 2,
        "GlobalAlloc_" => 2,
        "OpenFile" | "_hread" | "_hwrite" | "_llseek" | "CreateMutexA" | "GetModuleFileNameA" | "VirtualFree"
        | "DirectDrawCreate" | "DirectSoundCreate" => 3,
        "GlobalAlloc" => 2,
        "GetPrivateProfileIntA"
        | "CreateEventA"
        | "SetFilePointer"
        | "VirtualAlloc"
        | "ReadConsoleInputA"
        | "DefWindowProcA"
        | "GetMessageA"
        | "MessageBoxA"
        | "SendMessageA"
        | "mciSendCommandA"
        | "mciSendStringA" => 4,
        "ReadFile" | "WriteFile" | "WriteConsoleA" | "PeekMessageA" => 5,
        "GetPrivateProfileStringA" | "CreateThread" | "MoveWindow" => 6,
        "CreateFileA" => 7,
        "GetVolumeInformationA" => 8,
        "CreateWindowExA" => 12,
        "#1" => 3,
        "#2" => 2,
        _ => 0,
    };
    // wsprintfA and MCIWndCreateA are cdecl.
    let cdecl = matches!(name, "wsprintfA" | "MCIWndCreateA");
    (n * 4, cdecl)
}

/// Shows the message boxes and records the file reads the Win32 imports queued
/// ([`rl_host::win32::Notices`]): a message box is logged and shown as a toast (the game goes on
/// at once, as if OK was pressed), a file opened for reading goes into the lockstep record.
pub fn flush_notices(c: &mut Core) {
    if c.notices.is_empty() {
        return;
    }
    let n = std::mem::take(&mut c.notices);
    for (caption, text) in n.messages {
        eprintln!("[win32] MessageBox: {caption} / {text}");
        c.ui.toast(format!("{caption}: {text}"));
    }
    if let Some(show) = n.sys_cursor {
        c.sys_cursor = show;
    }
    if n.quit {
        c.quit = true;
    }
    for p in n.files_read {
        crate::lockstep::note_file(c, &p);
    }
}

/// Looks a key up in an INI file on the guest's file system (`rl_host::ini`). Parsed files are cached.
pub fn profile_value(c: &mut Core, file: &str, app: &str, key: &str) -> Option<String> {
    c.ini.value(&c.vfs, file, app, key)
}

/// Mission text / info screens (ids 0x11, 0x17): the scroll arrows act only on frames where the
/// frame counter (0x508f7c) is a multiple of 10 while the click flag (0x5099ae) is set, so a short
/// click scrolled only some of the time. When the flag first appears, line the counter up so the
/// next frame scrolls once (holding still repeats every 10 frames).
fn scroll_click_assist(c: &mut Core) {
    let down = rd_bytes(c, 0x5099ae, 1)[0] != 0;
    let armed = c.click_aligned;
    if !down {
        c.click_aligned = false;
    } else if !armed {
        c.click_aligned = true;
        if matches!(rd_bytes(c, 0x4e2f78, 1)[0], 0x11 | 0x17) {
            let n = rd32(c, 0x508f7c);
            wr32(c, 0x508f7c, n - n % 10 + 9);
        }
    }
}

/// The game loop polls for messages once per pass; hold it to the frame budget so the
/// game runs at the intended speed instead of as fast as the host allows.
fn pace_frame(c: &mut Core) {
    scroll_click_assist(c);
    crate::debug::tick(c);
    let now = std::time::Instant::now();
    let (next, interval) = (c.next_frame, c.frame_interval.div_f64(c.speed));
    if next > now {
        std::thread::sleep(next - now);
        c.next_frame = next + interval;
    } else {
        // Fell behind (or first call): don't try to catch up with a burst of frames.
        if std::env::var_os("RL_LOG_SLOW").is_some() && now - next > std::time::Duration::from_millis(60) {
            eprintln!("[late] frame {:?} over budget", now - next);
        }
        c.next_frame = now + interval;
    }
}

/// `PeekMessageA` and `GetMessageA` (`blocking`): the import's result and the `MSG` it writes, if
/// any. An empty poll ends the frame: the lockstep hash, then (not `GetMessageA`) the frame's
/// pacing. The caller yields to the host whatever comes back.
pub fn poll_message(c: &mut Core, blocking: bool, remove: bool) -> (u32, Option<[u32; 7]>) {
    let msg = if remove {
        c.msgs.pop_front().map(|m| [m.hwnd, m.message, m.wparam, m.lparam, 0, 0, 0])
    } else {
        c.msgs.front().map(|m| [m.hwnd, m.message, m.wparam, m.lparam, 0, 0, 0])
    };
    if msg.is_some() {
        return (1, msg);
    }
    if c.quit {
        // WM_QUIT: `GetMessageA` returns 0 for it.
        return (!blocking as u32, Some([0, 0x12, 0, 0, 0, 0, 0]));
    }
    c.yielded_idle = true;
    c.idle_frames += 1;
    crate::lockstep::end_frame(c);
    if blocking {
        // Nothing to wait for in a headless run: idle message.
        (1, Some([0x1000, 0, 0, 0, 0, 0, 0]))
    } else {
        pace_frame(c);
        (0, None)
    }
}

/// `GetAsyncKeyState`: the key as the host's input left it.
pub fn async_key_state(c: &Core, key: u32) -> u32 {
    if c.keys.get(key as usize).copied().unwrap_or(false) { 0x8001 } else { 0 }
}
