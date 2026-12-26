//! The Win32 imports ported code calls, one trait method per import ([`Win32`]), and their host
//! implementation over the VFS ([`Imports`]). The guest's import shims in `rl-hybrid` use the
//! same [`Imports`], so a port and the original see the same answers.
//!
//! Strings are the guest's bytes, one `char` per byte (Latin-1), as the shims read them.

use crate::heap::Heap;
use crate::tape::Files;
use crate::vfs::Vfs;
use std::io::{Read, Seek, SeekFrom};

/// `INVALID_HANDLE_VALUE`, and the error return of `SetFilePointer`.
pub const INVALID: u32 = u32::MAX;
/// `IDOK`, the answer to an `MB_OK` box (the only style the game uses).
pub const IDOK: u32 = 1;
/// `GENERIC_WRITE`.
const GENERIC_WRITE: u32 = 0x4000_0000;
/// What `GetFileType` answers for every handle: 2, which is `FILE_TYPE_CHAR` (a disk file would
/// be 1). The shims always answered 2, so the runtime marks every file it opens as a device;
/// kept, because the `original` profile is defined by this behaviour.
pub const FILE_TYPE_REPORTED: u32 = 2;

/// The Win32 calls a port makes, with the import's own arguments (strings already read from
/// guest memory) and its own return value. Arguments the host ignores are left out.
pub trait Win32 {
    /// `MessageBoxA(owner, text, caption, style)`: shows the message; the button pressed.
    fn message_box(&mut self, text: &str, caption: &str, style: u32) -> u32;
    /// `GetCurrentDirectoryA(size, buffer)`: the return value and the bytes written at `buffer`.
    fn get_current_directory(&mut self, size: u32) -> (u32, Vec<u8>);
    /// `SetCurrentDirectoryA(path)`: nonzero when the directory exists.
    fn set_current_directory(&mut self, path: &str) -> u32;
    /// `CreateFileA(path, access, share, security, disposition, flags, template)`: a handle, or
    /// [`INVALID`].
    fn create_file(&mut self, path: &str, access: u32, share: u32, disposition: u32, flags: u32) -> u32;
    /// `SetFilePointer(handle, distance, NULL, method)`: the new position, or [`INVALID`].
    fn set_file_pointer(&mut self, handle: u32, distance: u32, method: u32) -> u32;
    /// `CloseHandle(handle)`: nonzero on success.
    fn close_handle(&mut self, handle: u32) -> u32;
    /// `ReadFile(handle, buffer, size, &read, NULL)`: the return value and the bytes read into
    /// `buffer` (their count is `*read`; nothing is written when it returns 0).
    fn read_file(&mut self, handle: u32, size: u32) -> (u32, Vec<u8>);
    /// `WriteFile(handle, data, size, &written, NULL)`: the return value and `*written`.
    fn write_file(&mut self, handle: u32, data: &[u8]) -> (u32, u32);
    /// `GetConsoleMode(handle, &mode)`: the return value and `*mode` (`None`: not written).
    fn get_console_mode(&mut self, handle: u32) -> (u32, Option<u32>);
    /// `SetConsoleMode(handle, mode)`.
    fn set_console_mode(&mut self, handle: u32, mode: u32) -> u32;
    /// `ReadConsoleInputA(handle, records, n, &read)`: the return value, the record bytes
    /// written and `*read` (`None`: not written).
    fn read_console_input(&mut self, handle: u32, n: u32) -> (u32, Vec<u8>, Option<u32>);
    /// `WriteConsoleA(handle, data, size, &written, NULL)`: the return value and `*written`
    /// (`None`: not written).
    fn write_console(&mut self, handle: u32, data: &[u8]) -> (u32, Option<u32>);
    /// `GetFileType(handle)`.
    fn get_file_type(&mut self, handle: u32) -> u32;
    /// `GetLastError()`.
    fn get_last_error(&mut self) -> u32;
    /// `VirtualAlloc(NULL, size, MEM_COMMIT, PAGE_EXECUTE_READWRITE)`: a block of `heap` (its
    /// address, 0 on failure). The caller clears [`Heap::block_size`]`(size)` bytes there, as the
    /// guest's import shim does.
    fn virtual_alloc(&mut self, heap: &mut Heap, size: u32) -> u32;
    /// `GetPrivateProfileStringA(app, key, default, buffer, size, file)`: the return value (the
    /// string's length) and the bytes written at `buffer` (the value of `key` in section `app` of
    /// `file`, or `default` when there is none; at most `size - 1` bytes and a NUL).
    fn get_private_profile_string(
        &mut self,
        app: &str,
        key: &str,
        default: &str,
        size: u32,
        file: &str,
    ) -> (u32, Vec<u8>);
    /// Not a Win32 call: the value of `key` in section `app` of `file`, read for a fix of the host
    /// (`docs/FIXES.md` F05) with no import of the game's. `None` where the host has no game files
    /// (the difftest's recorded host): the fix is then left out. `Some(None)`: no such key.
    fn fix_profile_value(&mut self, file: &str, app: &str, key: &str) -> Option<Option<String>>;
    /// `GetPrivateProfileIntA(app, key, default, file)`: the leading integer of the value of `key`
    /// in section `app` of `file` ([`crate::ini::parse_int_prefix`]), or `default` when there is
    /// none or it does not start with a number.
    fn get_private_profile_int(&mut self, app: &str, key: &str, default: u32, file: &str) -> u32;
    /// `SetErrorMode(mode)`: the previous mode.
    fn set_error_mode(&mut self, mode: u32) -> u32;
    /// `GetDriveTypeA(root)`: 3 (fixed) for `C:`, 5 (CD-ROM) for `D:`, else 1 (no such drive).
    fn get_drive_type(&mut self, root: &str) -> u32;
    /// `GetVolumeInformationA(root, label, label_size, &serial, &max_len, &flags, fs, fs_size)`:
    /// what it writes ([`Volume`]), or `None` when it fails (returns 0). Only `D:` has a volume:
    /// the disc.
    fn get_volume_information(&mut self, root: &str) -> Option<Volume>;
    /// `LoadLibraryA(name)`: a module handle, 0 on failure.
    fn load_library(&mut self, name: &str) -> u32;
    /// `GetProcAddress(module, name)`: the address of the export, 0 when there is none.
    fn get_proc_address(&mut self, module: u32, name: &str) -> u32;
    /// `FreeLibrary(module)`: nonzero on success.
    fn free_library(&mut self, module: u32) -> u32;
    /// `_lopen(path, mode)`: a handle, or [`INVALID`] (`HFILE_ERROR`).
    fn lopen(&mut self, path: &str, mode: u32) -> u32;
    /// `_hread(handle, buffer, size)`: the count read and the bytes read into `buffer`, or
    /// [`INVALID`] and nothing.
    fn hread(&mut self, handle: u32, size: u32) -> (u32, Vec<u8>);
    /// `_llseek(handle, distance, origin)`: the new position, or [`INVALID`].
    fn llseek(&mut self, handle: u32, distance: u32, origin: u32) -> u32;
    /// `_lclose(handle)`: [`INVALID`] on failure.
    fn lclose(&mut self, handle: u32) -> u32;
    /// `GlobalAlloc(flags, size)`: a block of `heap` (its address, 0 on failure). The caller
    /// clears [`Heap::block_size`]`(size)` bytes there, as the guest's import shim does.
    fn global_alloc(&mut self, heap: &mut Heap, flags: u32, size: u32) -> u32;
    /// `timeGetTime()`: the host clock in milliseconds ([`Clock`]).
    fn time_get_time(&mut self) -> u32;
    /// `GlobalFree(handle)`: frees the block of `heap` (a handle is its address); 0, success.
    fn global_free(&mut self, heap: &mut Heap, handle: u32) -> u32;
    /// `GlobalLock(handle)`: the block's address, which is the handle.
    fn global_lock(&mut self, handle: u32) -> u32;
    /// `GlobalHandle(ptr)`: the handle of the block at `ptr`, which is its address.
    fn global_handle(&mut self, ptr: u32) -> u32;
    /// `GlobalUnlock(handle)`: nonzero.
    fn global_unlock(&mut self, handle: u32) -> u32;
    /// `GlobalCompact(bytes)`: the largest free block, always [`GLOBAL_COMPACT`].
    fn global_compact(&mut self, bytes: u32) -> u32;
    /// `GlobalMemoryStatus(&status)`: the eight dwords of the `MEMORYSTATUS` record
    /// ([`MEMORY_STATUS`]).
    fn global_memory_status(&mut self) -> [u32; 8];
    /// `mciSendStringA(command, reply, reply_size, NULL)`: the error code (0 on success) and the
    /// bytes written at `reply`: a NUL-terminated string of at most `reply_size` bytes, or nothing
    /// (`reply_size` 0, or a command that answers no string).
    fn mci_send_string(&mut self, command: &str, reply_size: u32) -> (u32, Vec<u8>);
    /// `mciSendCommandA(device, message, flags, &params)`, which plays the game's movies: the error
    /// code (0 on success) and the dword it writes at `params + 4` (the device of `MCI_OPEN`, the
    /// answer of `MCI_STATUS`), if any. `element` is the file name `MCI_OPEN` finds at `params +
    /// 0xc`, empty for the other messages.
    fn mci_send_command(&mut self, device: u32, message: u32, flags: u32, element: &str) -> (u32, Option<u32>);
    /// The procedure of a window, 0 for none: what `DispatchMessageA` calls.
    fn window_proc(&mut self, window: u32) -> u32;
    /// `FindFirstFileA(pattern, &data)`: a search handle and the [`FIND_DATA_SIZE`] bytes written
    /// at `data` (a `WIN32_FIND_DATAA`), or [`INVALID`] and nothing (`GetLastError` 2).
    fn find_first_file(&mut self, pattern: &str) -> (u32, Vec<u8>);
    /// `FindNextFileA(handle, &data)`: 1 and the next record of the search, or 0 and nothing when
    /// there is none or no such search (`GetLastError` 18).
    fn find_next_file(&mut self, handle: u32) -> (u32, Vec<u8>);
    /// `FindClose(handle)`: ends the search; 1, whatever the handle.
    fn find_close(&mut self, handle: u32) -> u32;
    /// `LoadCursorA(instance, name)`: a handle ([`STOCK_HANDLE`]).
    fn load_cursor(&mut self, instance: u32, name: u32) -> u32;
    /// `LoadIconA(instance, name)`: a handle ([`STOCK_HANDLE`]).
    fn load_icon(&mut self, instance: u32, name: u32) -> u32;
    /// `GetStockObject(index)`: a handle ([`STOCK_HANDLE`]).
    fn get_stock_object(&mut self, index: u32) -> u32;
    /// `GetSystemMetrics(index)`: the screen is 800 by 600 and every other metric 0.
    fn get_system_metrics(&mut self, index: u32) -> u32;
    /// `RegisterClassA(&wc)` with the window procedure and class name of the record:
    /// [`CLASS_ATOM`].
    fn register_class(&mut self, wnd_proc: u32, class_name: &str) -> u32;
    /// `CreateWindowExA(ex_style, class, title, style, x, y, width, height, parent, menu,
    /// instance, param)`: the window handle, and the address of the 48-byte `CREATESTRUCT` block
    /// taken from `heap` when the class has a window procedure (the caller fills it in and the
    /// import shims in `rl-hybrid` send `WM_CREATE` with it; the procedure only passes it on to
    /// `DefWindowProc`, so a port skips that). The host draws nothing.
    #[allow(clippy::too_many_arguments)]
    fn create_window(
        &mut self,
        heap: &mut Heap,
        ex_style: u32,
        class_name: &str,
        style: u32,
        width: u32,
        height: u32,
        instance: u32,
    ) -> (u32, Option<u32>);
    /// `UpdateWindow(window)`: nonzero.
    fn update_window(&mut self, window: u32) -> u32;
    /// `ShowWindow(window, command)`: 1 (the host draws no windows).
    fn show_window(&mut self, window: u32, command: u32) -> u32;
    /// `SetFocus(window)`: 1.
    fn set_focus(&mut self, window: u32) -> u32;
    /// `OpenFile(path, &ofstruct, flags)`: a handle, or [`INVALID`]. The `OFSTRUCT` is not
    /// filled in. Flags: `OF_READ` 0, `OF_WRITE` 1, `OF_READWRITE` 2, `OF_CREATE` 0x1000.
    fn open_file(&mut self, path: &str, flags: u32) -> u32;
    /// `GetOpenFileNameA(&dialog)`: 0, the host shows no file dialog (the user cancelled).
    fn get_open_file_name(&mut self) -> u32;
    /// `ShowCursor(show)`: 0 (the display count is not kept); the frontend learns the state
    /// through [`Notices::sys_cursor`].
    fn show_cursor(&mut self, show: u32) -> u32;
    /// `SetCursorPos(x, y)`: 1. The position the game was last told is not set (the game sets it
    /// again every tick, and the real pointer may be off the screen).
    fn set_cursor_pos(&mut self, x: u32, y: u32) -> u32;
    /// `GetCursorPos(&point)`: 1 and the pointer's position, always on the 800 by 600 screen.
    fn get_cursor_pos(&mut self) -> (u32, (u32, u32));
    /// `FindWindowA(class, title)`: 0, no other copy of the game runs.
    fn find_window(&mut self, class_name: &str, title: &str) -> u32;
    /// `UnregisterClassA(class, instance)`: 1. The class stays (the game only exits after this).
    fn unregister_class(&mut self, class_name: &str, instance: u32) -> u32;
    /// `WaitMessage()`: 1, at once: the host gets control at the next poll.
    fn wait_message(&mut self) -> u32;
    /// `TranslateMessage(&msg)`: 0 (the host posts `WM_CHAR` itself).
    fn translate_message(&mut self) -> u32;
    /// `DefWindowProcA(window, message, wparam, lparam)`: 0.
    fn def_window_proc(&mut self, window: u32, message: u32, wparam: u32, lparam: u32) -> u32;
    /// `BeginPaint(window, &paint)`: 1; the paint structure is not filled in.
    fn begin_paint(&mut self, window: u32) -> u32;
    /// `EndPaint(window, &paint)`: 1.
    fn end_paint(&mut self, window: u32) -> u32;
    /// `PostQuitMessage(code)`: asks the host to quit ([`Notices::quit`]); 0.
    fn post_quit_message(&mut self, code: u32) -> u32;
    /// `GetCurrentProcessId()`: [`PROCESS_ID`].
    fn get_current_process_id(&mut self) -> u32;
    /// `GetUserNameA(&buffer, &size)`: the result, the name with its NUL for the buffer and
    /// the value for `size`.
    fn get_user_name(&mut self) -> (u32, Vec<u8>, u32);
    /// `GetComputerNameA(&buffer, &size)`: as [`Win32::get_user_name`] (the size has no NUL).
    fn get_computer_name(&mut self) -> (u32, Vec<u8>, u32);
    /// `GetVersion()`: [`WINDOWS_VERSION`].
    fn get_version(&mut self) -> u32;
    /// `GetModuleHandleA(NULL)`: the address of the exe ([`MODULE_HANDLE`]).
    fn get_module_handle(&mut self) -> u32;
    /// `GetModuleFileNameA(module, buffer, size)`: the length and the bytes written at `buffer`:
    /// [`PROGRAM_PATH`].
    fn get_module_file_name(&mut self, size: u32) -> (u32, Vec<u8>);
    /// `GetCommandLineA()`: the address of the command line ([`PROGRAM_PATH`]), in a block of `heap`
    /// made by the first call, and the bytes the caller writes there.
    fn get_command_line(&mut self, heap: &mut Heap) -> (u32, Vec<u8>);
    /// `GetEnvironmentStrings()`: an empty environment, [`ENVIRONMENT_SIZE`] zero bytes that the caller
    /// writes at the address answered (a new block of `heap`).
    fn get_environment_strings(&mut self, heap: &mut Heap) -> u32;
    /// `GetCurrentThreadId()`: [`THREAD_ID`].
    fn get_current_thread_id(&mut self) -> u32;
    /// `GetStdHandle(id)`: the id itself, as a handle.
    fn get_std_handle(&mut self, id: u32) -> u32;
    /// `DeleteFileA(path)`: nonzero when the file is gone; only one the game made can be deleted.
    fn delete_file(&mut self, path: &str) -> u32;
}

/// What `GetVersion` answers: Windows 95 (bit 31), version 4.10.
pub const WINDOWS_VERSION: u32 = 0xc000_0a04;
/// What `GetModuleHandleA` answers: where the exe is loaded.
pub const MODULE_HANDLE: u32 = 0x0040_0000;
/// The program's path, and its whole command line.
pub const PROGRAM_PATH: &str = "C:\\RISING\\RISING.EXE";
/// The size of the empty environment.
pub const ENVIRONMENT_SIZE: usize = 8;
/// What `GetCurrentThreadId` answers.
pub const THREAD_ID: u32 = 1;

/// What `GetCurrentProcessId` answers.
pub const PROCESS_ID: u32 = 100;

/// What `GlobalCompact` answers.
pub const GLOBAL_COMPACT: u32 = 0x1000_0000;
/// The `MEMORYSTATUS` the host reports: length, load, then total and available physical memory,
/// page file and virtual address space (128 MB of RAM, 512 MB of address space).
pub const MEMORY_STATUS: [u32; 8] = [32, 50, 128 << 20, 100 << 20, 256 << 20, 200 << 20, 512 << 20, 400 << 20];
/// What `LoadCursorA`, `LoadIconA` and `GetStockObject` answer: any non-NULL handle.
pub const STOCK_HANDLE: u32 = 1;
/// The class atom `RegisterClassA` answers.
pub const CLASS_ATOM: u32 = 0xc001;
/// The size of the `CREATESTRUCT` block.
pub const CREATE_STRUCT_SIZE: u32 = 48;
/// The handle of the first window; each next one is 4 more.
pub const WINDOW_BASE: u32 = 0x1000;
/// The screen size `GetSystemMetrics` reports.
pub const SCREEN_SIZE: (u32, u32) = (800, 600);
/// The edges of the screen that scroll the view (hit zones 1 to 8 at `0x5099b4`): x 0-2 and 798-799,
/// y 0-1 and 598-599.
const EDGE_BAND: i32 = 2;
/// What `mciSendStringA` answers for a command the host does not know (`MCIERR_UNSUPPORTED_FUNCTION`
/// in the shims' table).
pub const MCI_UNSUPPORTED: u32 = 263;

/// The bytes `FindFirstFileA` and `FindNextFileA` write: a `WIN32_FIND_DATAA` record, all zero
/// but the attributes (+0, `0x10` a directory, `0x80` a file), the low dword of the size (+0x20)
/// and the name (+0x2c, at most 259 bytes and a NUL).
pub const FIND_DATA_SIZE: usize = 318;
/// `ERROR_FILE_NOT_FOUND` and `ERROR_NO_MORE_FILES`, the `GetLastError` of a failed search.
pub const ERROR_FILE_NOT_FOUND: u32 = 2;
pub const ERROR_NO_MORE_FILES: u32 = 18;
/// The first handle [`Objects::new_handle`] gives out; each next one is 4 more.
pub const HANDLE_BASE: u32 = 0x2000;

/// `MCI_OPEN`, `MCI_CLOSE`, `MCI_PLAY` and `MCI_STATUS`.
pub const MCI_OPEN: u32 = 0x803;
pub const MCI_CLOSE: u32 = 0x804;
pub const MCI_PLAY: u32 = 0x806;
pub const MCI_STATUS: u32 = 0x814;
/// `MCI_MODE_STOP` and `MCI_MODE_PLAY`, the answers to `MCI_STATUS_MODE`.
pub const MCI_MODE_STOP: u32 = 0x20d;
pub const MCI_MODE_PLAY: u32 = 0x20e;
/// The device id `MCI_OPEN` answers.
const MCI_DEVICE: u32 = 1;
/// The mixer's voice of a movie's sound.
const MOVIE_VOICE: u32 = 0xfff0;

/// The movie opened through MCI, and the one playing (the frontend shows its frames).
#[derive(Default)]
pub struct Movies {
    pub open: Option<rl_media::video::Avi>,
    pub playing: Option<rl_media::video::Player>,
    /// `--skip-intro`: the game's movies are reported as missing so it moves on at once.
    pub skip: bool,
}

/// The kernel objects behind the imports: the handle counter (shared by searches, mutexes and
/// events), the open file searches, the state of the MCI CD device, and the movies.
pub struct Objects {
    pub next_handle: u32,
    pub finds: std::collections::HashMap<u32, crate::vfs::Find>,
    /// The CD device's time format is `tmsf` (else milliseconds).
    pub cd_tmsf: bool,
    /// CD track lengths in ms (`trackNN.raw`/`.flac`/`.ogg` in the disc root; an Ogg track is
    /// decoded once to measure it).
    pub cd_lengths: std::collections::HashMap<u32, u64>,
    pub movies: Movies,
    /// The block `GetCommandLineA` answers, once made.
    pub command_line: Option<u32>,
}

impl Default for Objects {
    fn default() -> Objects {
        Objects {
            next_handle: HANDLE_BASE,
            finds: Default::default(),
            cd_tmsf: false,
            cd_lengths: Default::default(),
            movies: Default::default(),
            command_line: None,
        }
    }
}

impl Objects {
    pub fn new_handle(&mut self) -> u32 {
        let h = self.next_handle;
        self.next_handle += 4;
        h
    }
}

/// The [`FIND_DATA_SIZE`] bytes of the record of host file `p`.
pub fn find_data(p: &std::path::Path) -> Vec<u8> {
    let (attr, size): (u32, u32) = match std::fs::metadata(p) {
        Ok(m) if m.is_dir() => (0x10, 0),
        Ok(m) => (0x80, m.len() as u32),
        Err(_) => (0x80, 0),
    };
    let mut b = vec![0u8; FIND_DATA_SIZE];
    b[..4].copy_from_slice(&attr.to_le_bytes());
    b[32..36].copy_from_slice(&size.to_le_bytes());
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (_, name) = c_string(&name, 260);
    b[44..44 + name.len()].copy_from_slice(&name);
    b
}

/// A window of the host: the procedure of its class.
pub struct Window {
    pub proc_: u32,
}

/// The window classes registered (by lower-cased name, to their procedure) and the windows
/// created, whose handle is [`WINDOW_BASE`] plus 4 times the index.
#[derive(Default)]
pub struct WindowTable {
    pub classes: std::collections::HashMap<String, u32>,
    pub windows: Vec<Window>,
}

/// The host clock behind `timeGetTime` and `GetTickCount`, in milliseconds (in `rl-hybrid` the
/// lockstep clock when one runs, else the wall clock since start).
pub trait Clock {
    fn now_ms(&mut self) -> u32;
}

/// A clock that stands still at the value it holds (tests, bare backends).
pub struct FixedClock(pub u32);

impl Clock for FixedClock {
    fn now_ms(&mut self) -> u32 {
        self.0
    }
}

/// Things the host shows or records after an import returns; the frontend drains them
/// (`rl-hybrid`: message boxes become toasts, files read go into the lockstep record).
#[derive(Debug, Default)]
pub struct Notices {
    /// `(caption, text)` of each message box.
    pub messages: Vec<(String, String)>,
    /// Paths of the files opened for reading, in order.
    pub files_read: Vec<String>,
    /// The last `ShowCursor` state asked for (the frontend draws the system pointer by it).
    pub sys_cursor: Option<bool>,
    /// `PostQuitMessage` was called.
    pub quit: bool,
}

impl Notices {
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.files_read.is_empty() && self.sys_cursor.is_none() && !self.quit
    }
}

/// [`Win32`] on the host: files through the VFS, message boxes as [`Notices`].
pub struct Imports<'a> {
    pub vfs: &'a mut Vfs,
    /// What `GetLastError` returns (no import here sets it).
    pub last_error: &'a mut u32,
    pub notices: &'a mut Notices,
    /// The parsed INI files behind `GetPrivateProfileString`.
    pub ini: &'a mut crate::ini::IniCache,
    /// The clock behind `timeGetTime`.
    pub clock: Box<dyn Clock + 'a>,
    /// The window classes and windows.
    pub win: &'a mut WindowTable,
    /// The mixer, whose CD track `mciSendStringA` starts and stops.
    pub cd: &'a crate::audio::Shared,
    /// Handles, file searches and the CD device.
    pub objects: &'a mut Objects,
    /// The pointer, in screen pixels.
    pub cursor: &'a mut (i32, i32),
    /// What the last `GetCursorPos` answered.
    pub reported_cursor: &'a mut (i32, i32),
    /// Edge scrolling is off: `GetCursorPos` keeps the pointer out of the [`EDGE_BAND`].
    pub block_edges: bool,
    /// A player's game is recorded or played back.
    pub tape: Option<&'a mut Files>,
}

/// `s` as a NUL-terminated string of at most `cap` bytes (truncated, the NUL always written),
/// and its length without the NUL: how the shims copy a string into a guest buffer.
pub fn c_string(s: &str, cap: usize) -> (u32, Vec<u8>) {
    let mut b: Vec<u8> = s.chars().map(|c| c as u32 as u8).take(cap.saturating_sub(1)).collect();
    let n = b.len() as u32;
    b.push(0);
    (n, b)
}

/// What `GetVolumeInformationA` reports for a drive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Volume {
    pub label: String,
    pub serial: u32,
    pub max_component_len: u32,
    pub flags: u32,
    pub fs_name: String,
}

/// The disc's volume label (the PT-BR release).
pub const DISC_LABEL: &str = "RISING_LANDS_BR_";

/// The answer of a message box: its first button (the host does not wait for the player).
pub fn default_button(style: u32) -> u32 {
    match style & 0xf {
        2 => 3,     // MB_ABORTRETRYIGNORE: IDABORT
        3 | 4 => 6, // MB_YESNOCANCEL, MB_YESNO: IDYES
        5 => 4,     // MB_RETRYCANCEL: IDRETRY
        _ => IDOK,  // MB_OK, MB_OKCANCEL
    }
}

impl Imports<'_> {
    /// The disc root file for CD track `n`: a `.flac`/`.ogg` rip when present, else the raw track.
    fn cd_track_path(&self, n: u32) -> Option<std::path::PathBuf> {
        let forms = crate::mods::TRACK_FORMS.map(|ext| format!("track{n:02}.{ext}"));
        // A mod's track first, whatever its form.
        let modded = forms.iter().find_map(|f| self.vfs.mods.get('D', &[f]).map(std::path::Path::to_path_buf));
        modded.or_else(|| forms.iter().find_map(|f| self.vfs.resolve(&format!("D:\\{f}"))))
    }

    fn cd_open(&self, n: u32) -> Option<crate::audio::CdSource> {
        use crate::audio::CdSource;
        let path = self.cd_track_path(n)?;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let src = match ext.as_str() {
            "flac" => CdSource::flac(&path),
            "ogg" => CdSource::ogg(&path),
            _ => CdSource::raw(&path),
        };
        src.inspect_err(|e| eprintln!("[mci] cannot open track {n} ({}): {e}", path.display())).ok()
    }

    /// Opens a file for the game.
    fn open(&mut self, path: &str, write: bool, create: bool) -> Option<u32> {
        match self.tape.as_deref_mut() {
            Some(t) => t.open(self.vfs, path, write, create),
            None => self.vfs.open(path, write, create),
        }
    }

    /// The track's length in ms, cached.
    fn cd_length_ms(&mut self, n: u32) -> Option<u64> {
        if let Some(&ms) = self.objects.cd_lengths.get(&n) {
            return Some(ms);
        }
        let ms = self.cd_track_path(n).and_then(|p| crate::audio::CdSource::file_ms(&p).ok())?;
        self.objects.cd_lengths.insert(n, ms);
        Some(ms)
    }

    /// The subset of MCI string commands the game uses for CD audio. Tracks 2 and 3 of the disc
    /// are CD audio; the extracted `trackNN.raw` files are raw 44.1 kHz stereo 16-bit, and a
    /// `.flac`/`.ogg` rip of a track is used when present. Tracks stream from the file.
    fn mci_string(&mut self, command: &str, reply_size: u32) -> (u32, Vec<u8>) {
        let reply = |s: &str| if reply_size > 0 { c_string(s, reply_size as usize).1 } else { Vec::new() };
        let words: Vec<&str> = command.split_whitespace().collect();
        match words.as_slice() {
            ["open", _, "type", "cdaudio", ..] | ["close", ..] => (0, Vec::new()),
            ["stop", ..] => {
                self.cd.lock().unwrap().cd = None;
                (0, Vec::new())
            }
            ["set", _, "time", "format", fmt, ..] => {
                self.objects.cd_tmsf = *fmt == "tmsf";
                (0, Vec::new())
            }
            ["status", _, "number", "of", "tracks", ..] => (0, reply("3")),
            ["status", _, "length", "track", n, ..] => {
                let n: u32 = n.parse().unwrap_or(0);
                match self.cd_length_ms(n) {
                    // Minutes, seconds, frames (75 per second) packed as "mm:ss:ff".
                    Some(ms) if self.objects.cd_tmsf => {
                        let (m, s, f) = (ms / 60000, ms / 1000 % 60, ms % 1000 * 75 / 1000);
                        (0, reply(&format!("{m:02}:{s:02}:{f:02}")))
                    }
                    Some(ms) => (0, reply(&ms.to_string())),
                    None => (MCI_UNSUPPORTED, Vec::new()),
                }
            }
            ["play", _, "from", from, ..] => {
                // With the tmsf format the low byte of the position is the track number.
                let v: u32 = from.parse().unwrap_or(0);
                let track = if self.objects.cd_tmsf { v & 0xff } else { v };
                match self.cd_open(track) {
                    Some(src) => {
                        self.cd.lock().unwrap().cd = Some(src);
                        (0, Vec::new())
                    }
                    None => (MCI_UNSUPPORTED, Vec::new()),
                }
            }
            _ => {
                eprintln!("[mci] unhandled: {command}");
                (MCI_UNSUPPORTED, Vec::new())
            }
        }
    }

    fn first_file(&mut self, pattern: &str) -> (u32, Vec<u8>) {
        let mut find = self.vfs.find(pattern);
        let Some(first) = find.entries.first() else {
            *self.last_error = ERROR_FILE_NOT_FOUND;
            return (INVALID, Vec::new());
        };
        let data = find_data(first);
        let h = self.objects.new_handle();
        find.next = 1;
        self.objects.finds.insert(h, find);
        (h, data)
    }

    fn next_file(&mut self, handle: u32) -> (u32, Vec<u8>) {
        let next = self.objects.finds.get_mut(&handle).and_then(|f| {
            let e = f.entries.get(f.next).cloned();
            f.next += 1;
            e
        });
        match next {
            Some(p) => (1, find_data(&p)),
            None => {
                *self.last_error = ERROR_NO_MORE_FILES;
                (0, Vec::new())
            }
        }
    }
}

impl Win32 for Imports<'_> {
    fn message_box(&mut self, text: &str, caption: &str, style: u32) -> u32 {
        self.notices.messages.push((caption.to_string(), text.to_string()));
        default_button(style)
    }

    fn get_current_directory(&mut self, size: u32) -> (u32, Vec<u8>) {
        c_string(&self.vfs.cwd, size as usize)
    }

    fn set_current_directory(&mut self, path: &str) -> u32 {
        let there = || self.vfs.resolve(path).is_some();
        let there = match self.tape.as_deref_mut() {
            Some(t) => t.flag(there),
            None => there(),
        };
        if there {
            self.vfs.cwd = path.to_string();
            1
        } else {
            0
        }
    }

    fn create_file(&mut self, path: &str, access: u32, _share: u32, disposition: u32, _flags: u32) -> u32 {
        let write = access & GENERIC_WRITE != 0;
        // CREATE_NEW, CREATE_ALWAYS, OPEN_ALWAYS.
        let mut create = matches!(disposition, 1 | 2 | 4);
        // TRUNCATE_EXISTING, which the game's C library tries first: a campaign's slot that has a save is written anew,
        // whole and told of, as an empty one is (P6-64). Elsewhere the file is written over in place, and what a longer
        // one had at its end stays; but not our data, which would then be taken for the new save's (P6-41).
        create |= disposition == 5 && (self.vfs.is_slot(path) || self.vfs.has_own_data(path));
        let h = self.open(path, write, create);
        if h.is_some() && !write && !create {
            self.notices.files_read.push(path.to_string());
        }
        h.unwrap_or(INVALID)
    }

    fn set_file_pointer(&mut self, handle: u32, distance: u32, method: u32) -> u32 {
        let off = distance as i32 as i64;
        let from = match method {
            0 => SeekFrom::Start(off.max(0) as u64),
            1 => SeekFrom::Current(off),
            _ => SeekFrom::End(off),
        };
        // The two fields apart, as the tape asks the files.
        let (tape, vfs) = (self.tape.as_deref_mut(), &mut *self.vfs);
        let mut seek = || vfs.file(handle).and_then(|f| f.seek(from).ok()).map_or(INVALID, |p| p as u32);
        match tape.filter(|t| !t.is_games(handle)) {
            Some(t) => t.number(seek),
            None => seek(),
        }
    }

    fn close_handle(&mut self, handle: u32) -> u32 {
        // Any handle closes, as the shims always had it.
        if !self.tape.as_deref_mut().is_some_and(|t| t.close(handle)) {
            self.vfs.close(handle);
        }
        1
    }

    fn read_file(&mut self, handle: u32, size: u32) -> (u32, Vec<u8>) {
        let (tape, vfs) = (self.tape.as_deref_mut(), &mut *self.vfs);
        let mut read = || {
            let Some(f) = vfs.file(handle) else { return (0, Vec::new()) };
            let mut data = vec![0u8; size as usize];
            let got = f.read(&mut data).unwrap_or(0);
            data.truncate(got);
            (1, data)
        };
        match tape.filter(|t| !t.is_games(handle)) {
            Some(t) => t.reply(read),
            None => read(),
        }
    }

    fn write_file(&mut self, handle: u32, data: &[u8]) -> (u32, u32) {
        let vfs = &mut *self.vfs;
        let mut write = || vfs.write(handle, data) as u32;
        let n = match self.tape.as_deref_mut() {
            Some(t) => t.written(data.len() as u32, write),
            None => write(),
        };
        (1, n)
    }

    // There is no console: the console calls succeed and write nothing, as the shims had it.
    fn get_console_mode(&mut self, _handle: u32) -> (u32, Option<u32>) {
        (1, None)
    }

    fn set_console_mode(&mut self, _handle: u32, _mode: u32) -> u32 {
        1
    }

    fn read_console_input(&mut self, _handle: u32, _n: u32) -> (u32, Vec<u8>, Option<u32>) {
        (1, Vec::new(), None)
    }

    fn write_console(&mut self, _handle: u32, _data: &[u8]) -> (u32, Option<u32>) {
        (1, None)
    }

    fn get_file_type(&mut self, _handle: u32) -> u32 {
        FILE_TYPE_REPORTED
    }

    fn get_last_error(&mut self) -> u32 {
        *self.last_error
    }

    fn virtual_alloc(&mut self, heap: &mut Heap, size: u32) -> u32 {
        heap.alloc(size)
    }

    fn get_private_profile_string(
        &mut self,
        app: &str,
        key: &str,
        default: &str,
        size: u32,
        file: &str,
    ) -> (u32, Vec<u8>) {
        let v = self.ini.value(self.vfs, file, app, key).unwrap_or_else(|| default.to_string());
        c_string(&v, size as usize)
    }

    fn fix_profile_value(&mut self, file: &str, app: &str, key: &str) -> Option<Option<String>> {
        Some(self.ini.value(self.vfs, file, app, key))
    }

    fn get_private_profile_int(&mut self, app: &str, key: &str, default: u32, file: &str) -> u32 {
        match self.ini.value(self.vfs, file, app, key) {
            Some(v) => crate::ini::parse_int_prefix(&v).map_or(default, |n| n as u32),
            None => default,
        }
    }

    fn set_error_mode(&mut self, _mode: u32) -> u32 {
        0
    }

    fn get_drive_type(&mut self, root: &str) -> u32 {
        match root.chars().next().map(|c| c.to_ascii_uppercase()) {
            Some('C') => 3,
            Some('D') => 5,
            _ => 1,
        }
    }

    fn get_volume_information(&mut self, root: &str) -> Option<Volume> {
        root.to_ascii_uppercase().starts_with('D').then(|| Volume {
            label: DISC_LABEL.to_string(),
            serial: 0x1234_5678,
            max_component_len: 255,
            flags: 0x1234_5678,
            fs_name: "CDFS".to_string(),
        })
    }

    /// No DLL is ever loaded: the only one the game asks for is `WINNLS32.DLL` (the IME switch).
    fn load_library(&mut self, _name: &str) -> u32 {
        0
    }

    fn get_proc_address(&mut self, _module: u32, _name: &str) -> u32 {
        0
    }

    fn free_library(&mut self, _module: u32) -> u32 {
        0
    }

    fn lopen(&mut self, path: &str, mode: u32) -> u32 {
        let write = mode & 3 != 0;
        let h = self.open(path, write, false);
        if h.is_some() && !write {
            self.notices.files_read.push(path.to_string());
        }
        h.unwrap_or(INVALID)
    }

    fn hread(&mut self, handle: u32, size: u32) -> (u32, Vec<u8>) {
        match self.read_file(handle, size) {
            (0, _) => (INVALID, Vec::new()),
            (_, data) => (data.len() as u32, data),
        }
    }

    fn llseek(&mut self, handle: u32, distance: u32, origin: u32) -> u32 {
        self.set_file_pointer(handle, distance, origin)
    }

    fn lclose(&mut self, handle: u32) -> u32 {
        self.close_handle(handle)
    }

    fn global_alloc(&mut self, heap: &mut Heap, _flags: u32, size: u32) -> u32 {
        heap.alloc(size)
    }

    fn time_get_time(&mut self) -> u32 {
        self.clock.now_ms()
    }

    fn global_free(&mut self, heap: &mut Heap, handle: u32) -> u32 {
        heap.global_free(handle)
    }

    fn global_lock(&mut self, handle: u32) -> u32 {
        handle
    }

    fn global_handle(&mut self, ptr: u32) -> u32 {
        ptr
    }

    fn global_unlock(&mut self, _handle: u32) -> u32 {
        1
    }

    fn global_compact(&mut self, _bytes: u32) -> u32 {
        GLOBAL_COMPACT
    }

    fn global_memory_status(&mut self) -> [u32; 8] {
        MEMORY_STATUS
    }

    fn mci_send_command(&mut self, _device: u32, message: u32, _flags: u32, element: &str) -> (u32, Option<u32>) {
        let movies = &mut self.objects.movies;
        match message {
            MCI_OPEN => {
                let Some(host) = self.vfs.resolve(element).filter(|_| !movies.skip) else {
                    // Success all the same: the game carries on without the movie.
                    eprintln!("[mci] movie not found: {element:?}");
                    return (0, Some(MCI_DEVICE));
                };
                match std::fs::read(&host).map_err(|e| e.to_string()).and_then(|b| rl_media::video::Avi::parse(&b)) {
                    Ok(avi) => movies.open = Some(avi),
                    Err(e) => eprintln!("[mci] cannot open {element:?}: {e}"),
                }
                (0, Some(MCI_DEVICE))
            }
            MCI_PLAY => {
                // Starts the movie and its sound track.
                if let Some(avi) = movies.open.take() {
                    let mut voice = crate::audio::Voice::new(0);
                    voice.data = avi.audio.iter().flat_map(|s| s.to_le_bytes()).collect();
                    voice.channels = avi.channels.max(1);
                    voice.rate = avi.sample_rate;
                    voice.bits = 16;
                    voice.playing = !voice.data.is_empty();
                    self.cd.lock().unwrap().voices.insert(MOVIE_VOICE, voice);
                    movies.playing = Some(rl_media::video::Player::new(avi));
                }
                (0, None)
            }
            MCI_STATUS => {
                let playing = movies.playing.as_ref().is_some_and(|v| !v.finished);
                (0, Some(if playing { MCI_MODE_PLAY } else { MCI_MODE_STOP }))
            }
            MCI_CLOSE => {
                movies.playing = None;
                movies.open = None;
                self.cd.lock().unwrap().voices.remove(&MOVIE_VOICE);
                (0, None)
            }
            _ => (0, None),
        }
    }

    fn window_proc(&mut self, window: u32) -> u32 {
        self.win.windows.get((window.wrapping_sub(WINDOW_BASE) / 4) as usize).map_or(0, |w| w.proc_)
    }

    fn mci_send_string(&mut self, command: &str, reply_size: u32) -> (u32, Vec<u8>) {
        let said = self.mci_string(command, reply_size);
        // What depends on the tracks there are. In a playback the music plays all the same.
        let of_a_track = command.starts_with("play ") || command.contains(" length track ");
        match self.tape.as_deref_mut().filter(|_| of_a_track) {
            Some(t) => t.reply(|| said),
            None => said,
        }
    }

    fn find_first_file(&mut self, pattern: &str) -> (u32, Vec<u8>) {
        let Some(t) = self.tape.take() else { return self.first_file(pattern) };
        let playing = t.is_playing();
        let (h, data) = t.reply(|| self.first_file(pattern));
        if playing {
            if h == INVALID {
                *self.last_error = ERROR_FILE_NOT_FOUND;
            } else {
                self.objects.new_handle();
            }
        }
        self.tape = Some(t);
        (h, data)
    }

    fn find_next_file(&mut self, handle: u32) -> (u32, Vec<u8>) {
        let Some(t) = self.tape.take() else { return self.next_file(handle) };
        let (found, data) = t.reply(|| self.next_file(handle));
        if found == 0 {
            *self.last_error = ERROR_NO_MORE_FILES;
        }
        self.tape = Some(t);
        (found, data)
    }

    fn find_close(&mut self, handle: u32) -> u32 {
        self.objects.finds.remove(&handle);
        1
    }

    fn load_cursor(&mut self, _instance: u32, _name: u32) -> u32 {
        STOCK_HANDLE
    }

    fn load_icon(&mut self, _instance: u32, _name: u32) -> u32 {
        STOCK_HANDLE
    }

    fn get_stock_object(&mut self, _index: u32) -> u32 {
        STOCK_HANDLE
    }

    fn get_system_metrics(&mut self, index: u32) -> u32 {
        match index {
            0 => SCREEN_SIZE.0,
            1 => SCREEN_SIZE.1,
            _ => 0,
        }
    }

    fn register_class(&mut self, wnd_proc: u32, class_name: &str) -> u32 {
        self.win.classes.insert(class_name.to_ascii_lowercase(), wnd_proc);
        CLASS_ATOM
    }

    fn create_window(
        &mut self,
        heap: &mut Heap,
        _ex_style: u32,
        class_name: &str,
        _style: u32,
        _width: u32,
        _height: u32,
        _instance: u32,
    ) -> (u32, Option<u32>) {
        let proc_ = self.win.classes.get(&class_name.to_ascii_lowercase()).copied().unwrap_or(0);
        let hwnd = WINDOW_BASE + self.win.windows.len() as u32 * 4;
        self.win.windows.push(Window { proc_ });
        (hwnd, (proc_ != 0).then(|| heap.alloc(CREATE_STRUCT_SIZE)))
    }

    fn update_window(&mut self, _window: u32) -> u32 {
        1
    }

    fn show_window(&mut self, _window: u32, _command: u32) -> u32 {
        1
    }

    fn set_focus(&mut self, _window: u32) -> u32 {
        1
    }

    fn get_open_file_name(&mut self) -> u32 {
        0
    }

    fn show_cursor(&mut self, show: u32) -> u32 {
        self.notices.sys_cursor = Some(show != 0);
        0
    }

    fn set_cursor_pos(&mut self, x: u32, y: u32) -> u32 {
        let at = (x as i32, y as i32);
        if at != *self.reported_cursor {
            *self.cursor = at;
        }
        1
    }

    fn get_cursor_pos(&mut self) -> (u32, (u32, u32)) {
        // Always on the screen: the original indexed tables with the raw position and crashed when
        // the pointer came back from outside the window (archer bug).
        let (w, h) = (SCREEN_SIZE.0 as i32, SCREEN_SIZE.1 as i32);
        let (x, y) = (self.cursor.0.clamp(0, w - 1), self.cursor.1.clamp(0, h - 1));
        let (x, y) = if self.block_edges {
            (x.clamp(EDGE_BAND + 1, w - 1 - EDGE_BAND), y.clamp(EDGE_BAND, h - 1 - EDGE_BAND))
        } else {
            (x, y)
        };
        *self.reported_cursor = (x, y);
        (1, (x as u32, y as u32))
    }

    fn find_window(&mut self, _class_name: &str, _title: &str) -> u32 {
        0
    }

    fn unregister_class(&mut self, _class_name: &str, _instance: u32) -> u32 {
        1
    }

    fn wait_message(&mut self) -> u32 {
        1
    }

    fn translate_message(&mut self) -> u32 {
        0
    }

    fn def_window_proc(&mut self, _window: u32, _message: u32, _wparam: u32, _lparam: u32) -> u32 {
        0
    }

    fn begin_paint(&mut self, _window: u32) -> u32 {
        1
    }

    fn end_paint(&mut self, _window: u32) -> u32 {
        1
    }

    fn post_quit_message(&mut self, _code: u32) -> u32 {
        self.notices.quit = true;
        0
    }

    fn get_current_process_id(&mut self) -> u32 {
        PROCESS_ID
    }

    fn get_user_name(&mut self) -> (u32, Vec<u8>, u32) {
        (1, b"player\0".to_vec(), 7)
    }

    fn get_computer_name(&mut self) -> (u32, Vec<u8>, u32) {
        (1, b"RISING\0".to_vec(), 6)
    }

    fn get_version(&mut self) -> u32 {
        WINDOWS_VERSION
    }

    fn get_module_handle(&mut self) -> u32 {
        MODULE_HANDLE
    }

    fn get_module_file_name(&mut self, size: u32) -> (u32, Vec<u8>) {
        c_string(PROGRAM_PATH, size as usize)
    }

    fn get_command_line(&mut self, heap: &mut Heap) -> (u32, Vec<u8>) {
        let (_, text) = c_string(PROGRAM_PATH, usize::MAX);
        let at = *self.objects.command_line.get_or_insert_with(|| heap.alloc(text.len() as u32));
        (at, text)
    }

    fn get_environment_strings(&mut self, heap: &mut Heap) -> u32 {
        heap.alloc(ENVIRONMENT_SIZE as u32)
    }

    fn get_current_thread_id(&mut self) -> u32 {
        THREAD_ID
    }

    fn get_std_handle(&mut self, id: u32) -> u32 {
        id
    }

    fn delete_file(&mut self, path: &str) -> u32 {
        // Installed files and mods stay, wherever they are: the game's own are in the user directory.
        let vfs = &*self.vfs;
        let delete = || vfs.delete(path);
        match self.tape.as_deref_mut() {
            Some(t) => t.flag(delete) as u32,
            None => delete() as u32,
        }
    }

    fn open_file(&mut self, path: &str, flags: u32) -> u32 {
        let h = self.open(path, flags & 3 != 0, flags & 0x1000 != 0);
        if h.is_some() && flags & 0x1003 == 0 {
            self.notices.files_read.push(path.to_string());
        }
        h.unwrap_or(INVALID)
    }
}

#[cfg(test)]
#[path = "win32_tests.rs"]
mod file_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_directories_and_messages() {
        let dir = std::env::temp_dir().join(format!("rl-host-win32-{}", std::process::id()));
        let (install, overlay) = (dir.join("install"), dir.join("overlay"));
        std::fs::create_dir_all(install.join("MAPS")).unwrap();
        std::fs::create_dir_all(&overlay).unwrap();
        std::fs::write(install.join("A.TXT"), b"0123456789").unwrap();
        let mut vfs = Vfs::new(install, dir.join("disc"), overlay);
        let (mut err, mut notices) = (5, Notices::default());
        let mut ini = crate::ini::IniCache::default();
        let (mut win, cd) = (WindowTable::default(), crate::audio::Shared::default());
        let mut objects = Objects::default();
        let mut cursor = (0, 100);
        let mut w = Imports {
            vfs: &mut vfs,
            last_error: &mut err,
            notices: &mut notices,
            ini: &mut ini,
            clock: Box::new(FixedClock(7)),
            win: &mut win,
            cd: &cd,
            objects: &mut objects,
            cursor: &mut cursor,
            reported_cursor: &mut (3, 100),
            block_edges: false,
            tape: None,
        };

        std::fs::write(dir.join("install").join("T.INI"), "[TEXTE]\n0012=Hello\n").unwrap();
        assert_eq!(w.get_private_profile_string("texte", "0012", "", 64, "t.ini"), (5, b"Hello\0".to_vec()));
        assert_eq!(w.get_private_profile_string("texte", "0013", "dflt", 4, "t.ini"), (3, b"dfl\0".to_vec()));
        assert_eq!(w.get_private_profile_string("texte", "0012", "x", 64, "none.ini"), (1, b"x\0".to_vec()));

        assert_eq!(w.get_current_directory(64), (9, b"C:\\RISING\0".to_vec()));
        let mut heap = Heap::default();
        assert_eq!(w.virtual_alloc(&mut heap, 0x1000), crate::heap::HEAP_BASE);
        assert_eq!(heap.size(crate::heap::HEAP_BASE), Some(Heap::block_size(0x1000)));
        assert_eq!(heap.virtual_free(crate::heap::HEAP_BASE), 1);
        assert_eq!(w.get_current_directory(4), (3, b"C:\\\0".to_vec()));
        let (at, line) = w.get_command_line(&mut heap);
        assert_eq!(line, b"C:\\RISING\\RISING.EXE\0");
        assert_eq!(w.get_command_line(&mut heap).0, at, "the same block each time");
        assert_eq!(heap.size(at), Some(32));
        assert_ne!(w.get_environment_strings(&mut heap), at);
        assert_eq!(w.get_module_file_name(4), (3, b"C:\\\0".to_vec()));
        std::fs::write(dir.join("overlay").join("MINE.TMP"), b"x").unwrap();
        assert_eq!((w.delete_file("MINE.TMP"), w.delete_file("MINE.TMP"), w.delete_file("A.TXT")), (1, 0, 0));
        assert_eq!(w.set_current_directory("C:\\RISING\\MAPS"), 1);
        assert_eq!(w.set_current_directory("C:\\NOWHERE"), 0);
        assert_eq!(w.get_current_directory(64).0, 14);
        assert_eq!(w.set_current_directory("C:\\RISING"), 1);

        let h = w.create_file("a.txt", 0x8000_0000, 1, 3, 0x80);
        assert_ne!(h, INVALID);
        assert_eq!(w.set_file_pointer(h, 4, 0), 4);
        assert_eq!(w.set_file_pointer(h, 2, 1), 6);
        assert_eq!(w.set_file_pointer(h, (-3i32) as u32, 2), 7);
        assert_eq!(w.set_file_pointer(h, (-100i32) as u32, 1), INVALID);
        assert_eq!(w.set_file_pointer(0x9999, 0, 0), INVALID);
        assert_eq!(w.set_file_pointer(h, 0, 0), 0);
        assert_eq!(w.read_file(h, 4), (1, b"0123".to_vec()));
        assert_eq!(w.read_file(h, 100), (1, b"456789".to_vec()));
        assert_eq!(w.read_file(0x9999, 4), (0, vec![]));
        assert_eq!(w.write_file(0x9999, b"x"), (1, 0));
        assert_eq!((w.get_console_mode(h), w.set_console_mode(h, 0)), ((1, None), 1));
        assert_eq!((w.read_console_input(h, 1), w.write_console(h, b"x")), ((1, vec![], None), (1, None)));
        assert_eq!(w.create_file("missing.txt", 0x8000_0000, 1, 3, 0x80), INVALID);
        assert_eq!(w.create_file("missing.sav", 0xc000_0000, 0, 5, 0x80), INVALID, "nothing to truncate");
        let out = w.create_file("new.sav", 0xc000_0000, 0, 2, 0x80);
        assert_ne!(out, INVALID);
        assert_eq!(w.write_file(out, b"abc"), (1, 3));
        assert_eq!((w.get_file_type(h), w.get_last_error()), (FILE_TYPE_REPORTED, 5));
        assert_eq!(w.close_handle(h), 1);
        assert_eq!(w.set_file_pointer(h, 0, 1), INVALID);

        // A shorter save over a longer one leaves its end there, but not our data (P6-41).
        let ours = [b"0123456789".as_slice(), &crate::campaign::OWN_DATA, b"x"].concat();
        for (before, after) in [(b"0123456789".to_vec(), b"abc3456789".as_slice()), (ours, b"abc")] {
            let path = dir.join("overlay").join("OVER.SAV");
            std::fs::write(&path, before).unwrap();
            let h = w.create_file("over.sav", 0xc000_0000, 0, 5, 0x80);
            assert_eq!(w.write_file(h, b"abc"), (1, 3));
            assert_eq!(w.close_handle(h), 1);
            assert_eq!(std::fs::read(&path).unwrap(), after);
        }

        let l = w.lopen("a.txt", 0);
        assert_ne!(l, INVALID);
        assert_eq!(w.llseek(l, 8, 0), 8);
        assert_eq!(w.hread(l, 16), (2, b"89".to_vec()));
        assert_eq!(w.hread(0x9999, 4), (INVALID, vec![]));
        assert_eq!(w.lclose(l), 1);
        assert_eq!(w.lopen("missing.txt", 0), INVALID);
        assert_eq!(w.time_get_time(), 7);
        let a = w.global_alloc(&mut heap, 0, 20);
        assert_eq!(heap.size(a), Some(32));

        assert_eq!(w.global_free(&mut heap, a), 0);
        assert_eq!(heap.size(a), None);
        assert_eq!((w.global_lock(a), w.global_handle(a), w.global_unlock(a)), (a, a, 1));
        assert_eq!((w.global_compact(5), w.global_memory_status()[2]), (GLOBAL_COMPACT, 128 << 20));
        assert_eq!((w.get_system_metrics(0), w.get_system_metrics(1), w.get_system_metrics(5)), (800, 600, 0));
        assert_eq!((w.load_cursor(1, 2), w.load_icon(1, 2), w.get_stock_object(4)), (1, 1, 1));
        assert_eq!(w.register_class(0x4181a1, "RISING LANDS"), CLASS_ATOM);
        let (hwnd, cs) = w.create_window(&mut heap, 8, "rising lands", 0x9000_0000, 800, 600, 0x400000);
        assert_eq!((hwnd, cs.is_some()), (WINDOW_BASE, true));
        assert_eq!(w.create_window(&mut heap, 0, "other", 0, 1, 1, 0), (WINDOW_BASE + 4, None));
        assert_eq!(w.update_window(WINDOW_BASE), 1);
        assert_eq!((w.show_window(WINDOW_BASE, 6), w.set_focus(WINDOW_BASE), w.get_open_file_name()), (1, 1, 0));
        assert_eq!((w.def_window_proc(1, 2, 3, 4), w.begin_paint(1), w.end_paint(1)), (0, 1, 1));
        assert_eq!((w.find_window("RISING LANDS", "Rising Lands"), w.unregister_class("RISING LANDS", 0)), (0, 1));
        assert_eq!((w.wait_message(), w.translate_message()), (1, 0));
        assert_eq!(w.get_current_process_id(), PROCESS_ID);
        assert_eq!(w.get_user_name(), (1, b"player\0".to_vec(), 7));
        assert_eq!(w.get_computer_name(), (1, b"RISING\0".to_vec(), 6));
        assert_eq!(w.show_cursor(1), 0);
        assert_eq!(w.post_quit_message(0), 0);
        assert_eq!((w.notices.sys_cursor, w.notices.quit), (Some(true), true));
        w.notices.sys_cursor = None;
        w.notices.quit = false;
        let before = w.notices.files_read.len();
        let h = w.open_file("a.txt", 0);
        assert_ne!(h, INVALID);
        assert_eq!(w.lclose(h), 1);
        assert_eq!(w.open_file("missing.txt", 0), INVALID);
        assert_eq!(w.notices.files_read.len(), before + 1);
        cd.lock().unwrap().cd = Some(crate::audio::CdSource::Memory(std::sync::Arc::new(vec![0; 4]), 0));
        assert_eq!(
            (
                w.mci_send_string("close cdrud wait", 0),
                w.mci_send_string("play cd", 0),
                w.mci_send_string("stop cdrud wait", 0)
            ),
            ((0, vec![]), (MCI_UNSUPPORTED, vec![]), (0, vec![]))
        );
        assert!(cd.lock().unwrap().cd.is_none());

        assert_eq!(w.message_box("text", "caption", 0), IDOK);
        assert_eq!((default_button(4), default_button(2), default_button(5), default_button(1)), (6, 3, 4, 1));
        drop(w);
        assert_eq!(notices.messages, [("caption".to_string(), "text".to_string())]);
        assert_eq!(notices.files_read, ["a.txt", "a.txt", "a.txt"]);
        assert!(!notices.is_empty());
        assert_eq!((win.classes["rising lands"], win.windows[0].proc_, win.windows[1].proc_), (0x4181a1, 0x4181a1, 0));
        let _ = std::fs::remove_dir_all(dir);
    }

    fn imports_over<'a>(
        vfs: &'a mut Vfs,
        err: &'a mut u32,
        rest: &'a mut (Notices, crate::ini::IniCache, WindowTable, crate::audio::Shared, Objects, [(i32, i32); 2]),
    ) -> Imports<'a> {
        let (notices, ini, win, cd, objects, [cursor, reported]) = rest;
        Imports {
            vfs,
            last_error: err,
            notices,
            ini,
            clock: Box::new(FixedClock(0)),
            win,
            cd,
            objects,
            cursor,
            reported_cursor: reported,
            block_edges: false,
            tape: None,
        }
    }

    #[test]
    fn the_pointer_stays_on_the_screen_and_off_the_edges_when_asked() {
        let dir = std::env::temp_dir();
        let mut vfs = Vfs::new(dir.clone(), dir.clone(), dir);
        let (mut err, mut rest) = (0, Default::default());
        let mut w = imports_over(&mut vfs, &mut err, &mut rest);
        *w.cursor = (-5, 700);
        assert_eq!(w.get_cursor_pos(), (1, (0, 599)));
        // The game puts the pointer where it was told it is: the real one stays outside.
        w.set_cursor_pos(0, 599);
        assert_eq!((*w.reported_cursor, *w.cursor), ((0, 599), (-5, 700)));
        w.block_edges = true;
        assert_eq!(w.get_cursor_pos(), (1, (3, 597)));
        *w.cursor = (900, -1);
        assert_eq!(w.get_cursor_pos(), (1, (797, 2)));
        *w.cursor = (400, 300);
        assert_eq!(w.get_cursor_pos(), (1, (400, 300)));
    }

    #[test]
    fn mci_cd_replies() {
        let dir = std::env::temp_dir().join(format!("rl-host-mci-{}", std::process::id()));
        let disc = dir.join("disc");
        std::fs::create_dir_all(&disc).unwrap();
        // 2.5 s of raw CD audio (176400 bytes a second) as track 2.
        std::fs::write(disc.join("TRACK02.RAW"), vec![0u8; 441_000]).unwrap();
        let mut vfs = Vfs::new(dir.join("install"), disc, dir.join("overlay"));
        let mut err = 0;
        let mut rest = Default::default();
        let mut w = imports_over(&mut vfs, &mut err, &mut rest);
        assert_eq!(w.mci_send_string("open d: type cdaudio alias cdrud wait", 0), (0, vec![]));
        assert_eq!(w.mci_send_string("status cdrud number of tracks wait", 0xc), (0, b"3\0".to_vec()));
        assert_eq!(w.mci_send_string("status cdrud number of tracks wait", 0), (0, vec![]));
        assert_eq!(w.mci_send_string("set cdrud time format ms wait", 0), (0, vec![]));
        assert_eq!(w.mci_send_string("status cdrud length track 2 wait", 0x28), (0, b"2500\0".to_vec()));
        assert_eq!(w.mci_send_string("status cdrud length track 2 wait", 3), (0, b"25\0".to_vec()));
        assert_eq!(w.mci_send_string("status cdrud length track 3 wait", 0x28), (MCI_UNSUPPORTED, vec![]));
        assert_eq!(w.mci_send_string("set cdrud time format tmsf wait", 0), (0, vec![]));
        assert_eq!(w.mci_send_string("status cdrud length track 2 wait", 0x28), (0, b"00:02:37\0".to_vec()));
        assert_eq!(w.mci_send_string("play cdrud from 2 wait", 0), (0, vec![]));
        assert_eq!(w.mci_send_string("play cdrud from 3 wait", 0), (MCI_UNSUPPORTED, vec![]));
        assert_eq!(w.mci_send_string("seek cdrud", 0), (MCI_UNSUPPORTED, vec![]));
        drop(w);
        assert!(rest.3.lock().unwrap().cd.is_some());
        assert_eq!(rest.4.cd_lengths.get(&2), Some(&2500));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_mods_track_is_played_and_only_the_games_own_files_are_deleted() {
        // Everything in the user directory, as the installer leaves it.
        let user = std::env::temp_dir().join(format!("rl-host-mods-{}", std::process::id()));
        let put = |f: &str, len: usize| {
            std::fs::create_dir_all(user.join(f).parent().unwrap()).unwrap();
            std::fs::write(user.join(f), vec![0u8; len]).unwrap();
        };
        put("disc/track02.ogg", 9);
        put("disc/INSTALHD/A.TXT", 1);
        put("disc/INSTALHD/B.TXT", 1);
        put("mods/m/TRACK02.RAW", 176_400);
        put("mods/m/A.TXT", 1);
        put("SAVE0.SAV", 1);
        let mut vfs = Vfs::new(user.join("disc/INSTALHD"), user.join("disc"), user.clone());
        assert_eq!(vfs.load_mods(&user.join("mods")).len(), 2);
        let (mut err, mut rest) = (0, Default::default());
        let mut w = imports_over(&mut vfs, &mut err, &mut rest);
        assert_eq!(w.cd_length_ms(2), Some(1000), "the mod's raw track, though a disc's .ogg comes before a .raw");
        assert_eq!(["A.TXT", "b.txt", "save0.sav"].map(|f| w.delete_file(f)), [0, 0, 1]);
        for f in ["disc/INSTALHD/A.TXT", "disc/INSTALHD/B.TXT", "mods/m/A.TXT"] {
            assert!(user.join(f).exists(), "{f}");
        }
        std::fs::remove_dir_all(user).unwrap();
    }

    #[test]
    fn file_search() {
        let dir = std::env::temp_dir().join(format!("rl-host-find-{}", std::process::id()));
        let (install, overlay) = (dir.join("install"), dir.join("overlay"));
        std::fs::create_dir_all(install.join("WORLD").join("NET")).unwrap();
        std::fs::create_dir_all(overlay.join("world").join("net")).unwrap();
        std::fs::write(install.join("WORLD").join("NET").join("B.NET"), b"12345").unwrap();
        std::fs::write(install.join("WORLD").join("NET").join("SKIP.TXT"), b"").unwrap();
        std::fs::write(overlay.join("world").join("net").join("A.NET"), b"").unwrap();
        let mut vfs = Vfs::new(install, dir.join("disc"), overlay);
        let mut err = 0;
        let mut rest = Default::default();
        let mut w = imports_over(&mut vfs, &mut err, &mut rest);
        let (h, first) = w.find_first_file("C:\\RISING\\WORLD\\NET\\*.NET");
        assert_eq!(h, HANDLE_BASE);
        assert_eq!(first.len(), FIND_DATA_SIZE);
        // Sorted by host path: the install's entries before the overlay's.
        assert_eq!(
            (&first[..4], &first[32..36], &first[44..50]),
            (&[0x80, 0, 0, 0][..], &[5, 0, 0, 0][..], &b"B.NET\0"[..])
        );
        let (r, next) = w.find_next_file(h);
        assert_eq!((r, &next[32..36], &next[44..50]), (1, &[0u8; 4][..], &b"A.NET\0"[..]));
        assert_eq!(w.find_next_file(h), (0, vec![]));
        assert_eq!(w.get_last_error(), ERROR_NO_MORE_FILES);
        assert_eq!(w.find_close(h), 1);
        assert_eq!(w.find_next_file(h), (0, vec![]), "closed search");
        assert_eq!(w.find_close(INVALID), 1);
        assert_eq!(w.find_first_file("C:\\RISING\\WORLD\\NET\\*.ZZZ"), (INVALID, vec![]));
        assert_eq!(w.get_last_error(), ERROR_FILE_NOT_FOUND);
        let (h2, dir_rec) = w.find_first_file("C:\\RISING\\WORLD");
        assert_eq!((h2, &dir_rec[..4]), (HANDLE_BASE + 4, &[0x10, 0, 0, 0][..]));
        let _ = std::fs::remove_dir_all(dir);
    }
}
