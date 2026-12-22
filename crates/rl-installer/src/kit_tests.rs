//! Shared by the tests: temporary folders, a web server on the loopback, a small disc image and its zip.

use crate::system::System;
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

/// A folder of its own under the temporary directory, removed when dropped.
pub struct Tmp(pub PathBuf);

impl Tmp {
    pub fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("rl-inst-kit-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
    pub fn join(&self, p: &str) -> PathBuf {
        self.0.join(p)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub const GAME: &[u8] = b"the game binary";
pub const EXE: &[u8] = b"a stand-in for RISING.EXE";
/// SHA-1 of `EXE`.
pub fn exe_sha1() -> &'static str {
    static S: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        let t = Tmp::new();
        fs::write(t.join("x"), EXE).unwrap();
        crate::install::sha1_file(&t.join("x")).unwrap()
    });
    &S
}

/// A `System` that stays inside `root`: menus under `root/data` and `root/menu`, a stand-in installer file and a
/// site nobody listens on.
pub fn system(root: &Path) -> System {
    System {
        download_url: "http://127.0.0.1:9/zip".into(),
        image_url: "http://127.0.0.1:9/image".into(),
        exe_sha1: exe_sha1(),
        embedded_game: GAME,
        installer: Some(root.join("setup-src")),
        data_home: Some(root.join("data")),
        start_menu: Some(root.join("menu")),
    }
}

/// `system(root)` with the installer file written.
pub fn system_in(root: &Tmp) -> System {
    fs::write(root.join("setup-src"), b"the installer").unwrap();
    system(&root.0)
}

/// An HTTP server on the loopback. `answer(path, headers, stream)` writes the whole response.
pub fn serve(answer: impl Fn(&str, &[String], &mut TcpStream) + Send + Sync + 'static) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut lines = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok);
            let first = lines.next().unwrap_or_default();
            let headers: Vec<String> = lines.take_while(|l| !l.is_empty()).map(|l| l.to_ascii_lowercase()).collect();
            answer(first.split(' ').nth(1).unwrap_or(""), &headers, &mut s);
        }
    });
    url
}

/// Writes a response with `Content-Length` and closes.
pub fn reply(s: &mut TcpStream, status: &str, extra: &str, body: &[u8]) {
    let head = format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n{extra}\r\n", body.len());
    let _ = s.write_all(head.as_bytes()).and_then(|()| s.write_all(body));
}

pub const ZIP_TYPE: &str = "Content-Type: application/zip\r\n";

/// A directory record of ISO 9660, as far as `disc.rs` reads it.
fn record(name: &[u8], lba: u32, len: u32, dir: bool) -> Vec<u8> {
    let mut r = vec![0u8; 33 + name.len() + (name.len() + 1) % 2];
    r[0] = r.len() as u8;
    r[2..6].copy_from_slice(&lba.to_le_bytes());
    r[10..14].copy_from_slice(&len.to_le_bytes());
    r[25] = if dir { 2 } else { 0 };
    r[32] = name.len() as u8;
    r[33..33 + name.len()].copy_from_slice(name);
    r
}

/// A raw image of 24 sectors: `dir/file` holding `data` (nothing at all when `file` is empty), sectors 21..24
/// filled with 0x5a for the audio track.
pub fn iso(dir: &str, file: &str, data: &[u8]) -> Vec<u8> {
    let mut raw = vec![0u8; 2352 * 24];
    let mut put = |lba: usize, d: &[u8]| raw[lba * 2352 + 24..lba * 2352 + 24 + d.len()].copy_from_slice(d);
    let mut pvd = vec![0u8; 2048];
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[156..190].copy_from_slice(&record(&[0], 18, 2048, true));
    put(16, &pvd);
    if !file.is_empty() {
        put(18, &record(dir.as_bytes(), 19, 2048, true));
        put(19, &record(file.as_bytes(), 20, data.len() as u32, false));
        put(20, data);
    }
    raw[21 * 2352..].fill(0x5a);
    raw
}

pub const CUE: &str = "FILE \"x.BIN\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n  \
                       TRACK 02 AUDIO\n    INDEX 01 00:00:21\n";

pub fn zip_with(path: &Path, files: &[(&str, &[u8])]) {
    let mut w = zip::ZipWriter::new(File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (n, data) in files {
        w.start_file(*n, opts).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap();
}

/// The bytes of a zip holding a disc the test `System` accepts.
pub fn good_zip() -> Vec<u8> {
    let t = Tmp::new();
    zip_with(&t.join("z"), &[("RL/X.BIN", &iso("INSTALHD", "RISING.EXE", EXE)), ("RL/X.CUE", CUE.as_bytes())]);
    fs::read(t.join("z")).unwrap()
}

/// A tiny banner picture.
pub fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(8, 6, image::Rgba([200, 30, 30, 255]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}
