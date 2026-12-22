//! Fetching the disc image from MyAbandonware, and the banner picture.
//!
//! The download link is a page, not a file: the first request sets a session cookie and sends the browser to the
//! game's page, the second one (same cookies) answers with a redirect to a short-lived file URL. An agent that
//! keeps cookies and follows redirects does both, so `fetch_zip` simply asks until the answer is a zip.

use crate::error::{Error, Res};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub const DOWNLOAD_URL: &str = "https://www.myabandonware.com/download/mdyv-rising-lands";
pub const REFERER: &str = "https://www.myabandonware.com/game/rising-lands-cp8";
pub const IMAGE_URL: &str =
    "https://www.myabandonware.com/media/screenshots/r/rising-lands-k41/webp/rising-lands_1.webp";
const USER_AGENT: &str = "Mozilla/5.0 (compatible; RisingLandsInstaller/0.1)";

pub fn agent() -> ureq::Agent {
    let cfg = ureq::Agent::config_builder()
        .user_agent(USER_AGENT)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .build();
    ureq::Agent::new_with_config(cfg)
}

/// True when a response is the file itself and not one of the site's HTML pages.
pub fn is_zip(content_type: &str, disposition: &str) -> bool {
    let ct = content_type.to_ascii_lowercase();
    ct.contains("zip") || ct.contains("octet-stream") || disposition.to_ascii_lowercase().contains("attachment")
}

fn header<'a>(r: &'a ureq::http::Response<ureq::Body>, name: &str) -> &'a str {
    r.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("")
}

/// Asks for the file (from byte `from` on); up to three tries to get past the cookie round.
fn open(agent: &ureq::Agent, url: &str, from: u64) -> Res<ureq::http::Response<ureq::Body>> {
    for _ in 0..3 {
        let mut req = agent.get(url).header("Referer", REFERER);
        if from > 0 {
            req = req.header("Range", format!("bytes={from}-"));
        }
        let resp = req.call()?;
        if is_zip(header(&resp, "content-type"), header(&resp, "content-disposition")) {
            return Ok(resp);
        }
    }
    Err(Error::msg("the download site did not hand out the file (it answered with a web page three times)"))
}

/// Downloads `url` to `dest`, resuming a `dest.part` from an earlier run. `progress(done, total)` in bytes.
pub fn fetch_zip(url: &str, dest: &Path, cancel: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Res<()> {
    let part = dest.with_extension("zip.part");
    let have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let agent = agent();
    let resp = open(&agent, url, have)?;
    let (resumed, total) = match resp.status().as_u16() {
        206 => {
            // "bytes a-b/total"
            let total = header(&resp, "content-range").rsplit('/').next().and_then(|t| t.parse().ok());
            (true, total)
        }
        _ => (false, header(&resp, "content-length").parse().ok()),
    };
    let total = total.unwrap_or(0);
    let mut out = if resumed { OpenOptions::new().append(true).open(&part)? } else { File::create(&part)? };
    let mut done = if resumed { have } else { 0 };
    let mut body = resp.into_body();
    let mut reader = body.as_reader();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        done += n as u64;
        progress(done, total);
    }
    out.flush()?;
    drop(out);
    if total > 0 && done != total {
        return Err(Error::msg(format!(
            "the download stopped early ({done} of {total} bytes); run the installer again to resume"
        )));
    }
    fs::rename(&part, dest)?;
    Ok(())
}

/// The banner picture (a few tens of KB).
pub fn fetch_image(url: &str) -> Res<Vec<u8>> {
    let mut resp = agent().get(url).call()?;
    let mut v = Vec::new();
    resp.body_mut().as_reader().take(8 << 20).read_to_end(&mut v)?;
    Ok(v)
}

#[cfg(test)]
#[path = "download_tests.rs"]
mod more_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_the_file_from_a_page() {
        assert!(is_zip("application/zip", ""));
        assert!(is_zip("text/html", "attachment; filename=\"x.zip\""));
        assert!(!is_zip("text/html; charset=utf-8", ""));
    }

    /// Needs the network: the site must hand out the zip, honour a range and serve the banner.
    /// `cargo test -p rl-installer -- --ignored`
    #[test]
    #[ignore]
    fn the_site_hands_out_the_file_and_the_picture() {
        let resp = open(&agent(), DOWNLOAD_URL, 474_977_000).unwrap();
        assert_eq!(resp.status().as_u16(), 206);
        assert!(header(&resp, "content-range").ends_with("/474977734"));
        let img = fetch_image(IMAGE_URL).unwrap();
        assert!(image::load_from_memory(&img).is_ok());
    }
}
