//! The message pump, frame pacing and notices of the Win32 imports used by RISING.EXE (the imports
//! themselves are [`rl_host::win32`]), and each import's argument size.

use crate::core::{Core, rd_bytes, rd32, wr32};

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
    crate::recording::end_frame(c);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Msg, wr_bytes};
    use crate::testing::com_core;
    use std::time::Duration;

    #[test]
    fn argument_sizes_are_in_bytes() {
        for (name, bytes) in [
            ("GetTickCount", 0),
            ("DispatchMessageA", 4),
            ("ShowWindow", 8),
            ("OpenFile", 12),
            ("PeekMessageA", 20),
            ("CreateFileA", 28),
            ("CreateWindowExA", 48),
            ("#1", 12),
            ("NotAnImport", 0),
        ] {
            assert_eq!(arg_bytes("x.dll", name), (bytes, false), "{name}");
        }
        assert!(arg_bytes("user32.dll", "wsprintfA").1 && arg_bytes("msvfw32.dll", "MCIWndCreateA").1);
    }

    #[test]
    fn notices_reach_the_toast_the_pointer_the_quit_flag_and_the_record() {
        let mut c = com_core();
        flush_notices(&mut c);
        assert!(!c.quit && !c.sys_cursor);
        c.notices.messages.push(("Erro".into(), "disco".into()));
        c.notices.sys_cursor = Some(true);
        c.notices.quit = true;
        c.notices.files_read.push("nowhere.dat".into());
        flush_notices(&mut c);
        assert!(c.quit && c.sys_cursor && c.notices.is_empty());
    }

    #[test]
    fn a_waiting_message_is_peeked_or_taken() {
        let mut c = com_core();
        c.msgs.push_back(Msg { hwnd: 1, message: 2, wparam: 3, lparam: 4 });
        let msg = Some([1, 2, 3, 4, 0, 0, 0]);
        assert_eq!(poll_message(&mut c, false, false), (1, msg));
        assert_eq!(c.msgs.len(), 1);
        assert_eq!(poll_message(&mut c, true, true), (1, msg));
        assert!(c.msgs.is_empty() && c.idle_frames == 0, "a message does not end the frame");
    }

    #[test]
    fn an_empty_queue_ends_the_frame_and_quit_ends_the_loop() {
        let mut c = com_core();
        c.frame_interval = Duration::from_millis(1);
        assert_eq!(poll_message(&mut c, false, true), (0, None));
        assert_eq!((c.idle_frames, c.yielded_idle), (1, true));
        assert_eq!(poll_message(&mut c, true, true), (1, Some([0x1000, 0, 0, 0, 0, 0, 0])));
        assert_eq!(c.idle_frames, 2);
        // Behind the budget: the next frame is counted from now.
        c.next_frame = std::time::Instant::now() - Duration::from_secs(1);
        poll_message(&mut c, false, true);
        assert!(c.next_frame > std::time::Instant::now() - Duration::from_millis(500));
        c.quit = true;
        assert_eq!(poll_message(&mut c, false, true), (1, Some([0, 0x12, 0, 0, 0, 0, 0])));
        assert_eq!(poll_message(&mut c, true, true), (0, Some([0, 0x12, 0, 0, 0, 0, 0])));
        assert_eq!(c.idle_frames, 3, "no frame ends once quitting");
    }

    #[test]
    fn a_click_on_a_text_screen_lines_up_the_next_scroll() {
        let mut c = com_core();
        wr_bytes(&mut c, 0x4e2f78, &[0x11]);
        wr32(&mut c, 0x508f7c, 1234);
        scroll_click_assist(&mut c);
        assert_eq!(rd32(&c, 0x508f7c), 1234, "button up");
        wr_bytes(&mut c, 0x5099ae, &[1]);
        scroll_click_assist(&mut c);
        assert_eq!(rd32(&c, 0x508f7c), 1239);
        wr32(&mut c, 0x508f7c, 1241);
        scroll_click_assist(&mut c);
        assert_eq!(rd32(&c, 0x508f7c), 1241, "held: only the first frame");
        wr_bytes(&mut c, 0x5099ae, &[0]);
        scroll_click_assist(&mut c);
        wr_bytes(&mut c, 0x5099ae, &[1]);
        wr_bytes(&mut c, 0x4e2f78, &[2]);
        scroll_click_assist(&mut c);
        assert_eq!(rd32(&c, 0x508f7c), 1241, "another screen");
    }

    #[test]
    fn async_key_state_follows_the_held_keys() {
        let mut c = com_core();
        assert_eq!(async_key_state(&c, 13), 0);
        c.keys[13] = true;
        assert_eq!((async_key_state(&c, 13), async_key_state(&c, 0x1000)), (0x8001, 0));
    }
}
