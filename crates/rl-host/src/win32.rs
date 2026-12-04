//! The Win32 imports ported code calls, one trait method per import ([`Win32`]), and their host
//! implementation over the VFS ([`Imports`]). The guest's import shims in `rl-hybrid` use the
//! same [`Imports`], so a port and the original see the same answers.
//!
//! Strings are the guest's bytes, one `char` per byte (Latin-1), as the shims read them.

use crate::heap::Heap;
use crate::vfs::Vfs;
use std::io::{Read, Seek, SeekFrom, Write};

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
    /// `mciSendStringA(command, NULL, 0, NULL)`: the error code, 0 on success.
    fn mci_send_string(&mut self, command: &str) -> u32;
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
}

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
/// What `mciSendStringA` answers for a command the host does not know (`MCIERR_UNSUPPORTED_FUNCTION`
/// in the shims' table).
pub const MCI_UNSUPPORTED: u32 = 263;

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
}

impl Notices {
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.files_read.is_empty()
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
    /// The mixer, whose CD track `mciSendStringA("stop ...")` stops.
    pub cd: &'a crate::audio::Shared,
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

impl Win32 for Imports<'_> {
    fn message_box(&mut self, text: &str, caption: &str, style: u32) -> u32 {
        self.notices.messages.push((caption.to_string(), text.to_string()));
        default_button(style)
    }

    fn get_current_directory(&mut self, size: u32) -> (u32, Vec<u8>) {
        c_string(&self.vfs.cwd, size as usize)
    }

    fn set_current_directory(&mut self, path: &str) -> u32 {
        if self.vfs.resolve(path).is_some() {
            self.vfs.cwd = path.to_string();
            1
        } else {
            0
        }
    }

    fn create_file(&mut self, path: &str, access: u32, _share: u32, disposition: u32, _flags: u32) -> u32 {
        let write = access & GENERIC_WRITE != 0;
        // CREATE_NEW, CREATE_ALWAYS, OPEN_ALWAYS.
        let create = matches!(disposition, 1 | 2 | 4);
        let h = self.vfs.open(path, write, create);
        if h.is_some() && !write && !create {
            self.notices.files_read.push(path.to_string());
        }
        h.unwrap_or(INVALID)
    }

    fn set_file_pointer(&mut self, handle: u32, distance: u32, method: u32) -> u32 {
        let off = distance as i32 as i64;
        let Some(f) = self.vfs.file(handle) else { return INVALID };
        let from = match method {
            0 => SeekFrom::Start(off.max(0) as u64),
            1 => SeekFrom::Current(off),
            _ => SeekFrom::End(off),
        };
        match f.seek(from) {
            Ok(p) => p as u32,
            Err(_) => INVALID,
        }
    }

    fn close_handle(&mut self, handle: u32) -> u32 {
        // Any handle closes, as the shims always had it.
        self.vfs.close(handle);
        1
    }

    fn read_file(&mut self, handle: u32, size: u32) -> (u32, Vec<u8>) {
        let Some(f) = self.vfs.file(handle) else { return (0, Vec::new()) };
        let mut data = vec![0u8; size as usize];
        let got = f.read(&mut data).unwrap_or(0);
        data.truncate(got);
        (1, data)
    }

    fn write_file(&mut self, handle: u32, data: &[u8]) -> (u32, u32) {
        let n = match self.vfs.file(handle) {
            Some(f) => f.write(data).unwrap_or(0),
            None => 0,
        };
        (1, n as u32)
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
        let h = self.vfs.open(path, write, false);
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

    /// The CD audio commands the game sends with no reply buffer: `stop` stops the track and
    /// `close` does nothing; any other command is refused (the shims in `rl-hybrid` answer the
    /// rest of the CD vocabulary).
    fn mci_send_string(&mut self, command: &str) -> u32 {
        match command.split_whitespace().next() {
            Some("stop") => {
                self.cd.lock().unwrap().cd = None;
                0
            }
            Some("close") => 0,
            _ => MCI_UNSUPPORTED,
        }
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
}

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
        let mut w = Imports {
            vfs: &mut vfs,
            last_error: &mut err,
            notices: &mut notices,
            ini: &mut ini,
            clock: Box::new(FixedClock(7)),
            win: &mut win,
            cd: &cd,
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
        let out = w.create_file("new.sav", 0xc000_0000, 0, 2, 0x80);
        assert_ne!(out, INVALID);
        assert_eq!(w.write_file(out, b"abc"), (1, 3));
        assert_eq!((w.get_file_type(h), w.get_last_error()), (FILE_TYPE_REPORTED, 5));
        assert_eq!(w.close_handle(h), 1);
        assert_eq!(w.set_file_pointer(h, 0, 1), INVALID);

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
        cd.lock().unwrap().cd = Some(crate::audio::CdSource::Memory(std::sync::Arc::new(vec![0; 4]), 0));
        assert_eq!(
            (w.mci_send_string("close cdrud wait"), w.mci_send_string("play cd"), w.mci_send_string("stop cdrud wait")),
            (0, MCI_UNSUPPORTED, 0)
        );
        assert!(cd.lock().unwrap().cd.is_none());

        assert_eq!(w.message_box("text", "caption", 0), IDOK);
        assert_eq!((default_button(4), default_button(2), default_button(5), default_button(1)), (6, 3, 4, 1));
        drop(w);
        assert_eq!(notices.messages, [("caption".to_string(), "text".to_string())]);
        assert_eq!(notices.files_read, ["a.txt", "a.txt"]);
        assert!(!notices.is_empty());
        assert_eq!((win.classes["rising lands"], win.windows[0].proc_, win.windows[1].proc_), (0x4181a1, 0x4181a1, 0));
        let _ = std::fs::remove_dir_all(dir);
    }
}
