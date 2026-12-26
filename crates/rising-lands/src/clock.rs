//! The date and time of a saved game, on the player's own clock.

use std::time::{SystemTime, UNIX_EPOCH};

/// `t` as the player's calendar has it (`24/12/2026 15:32`); empty if the system cannot say.
pub fn local(t: SystemTime) -> String {
    let Ok(since) = t.duration_since(UNIX_EPOCH) else { return String::new() };
    local_tm(since.as_secs()).map_or(String::new(), |tm| {
        format!("{:02}/{:02}/{} {:02}:{:02}", tm.tm_mday, tm.tm_mon + 1, tm.tm_year + 1900, tm.tm_hour, tm.tm_min)
    })
}

/// How long so many frames last at the game's own pace, as `4:05` or `1:04:05`.
pub fn length(frames: u32) -> String {
    let s = frames / 30;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

fn local_tm(seconds: u64) -> Option<libc::tm> {
    let time = libc::time_t::try_from(seconds).ok()?;
    // SAFETY: `tm` is a C struct of numbers (and on Unix a pointer that may be null), for which zero is a value.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to values that live through the call, which keeps neither.
    #[cfg(unix)]
    let done = unsafe { !libc::localtime_r(&time, &mut tm).is_null() };
    // SAFETY: as above.
    #[cfg(windows)]
    let done = unsafe { libc::localtime_s(&mut tm, &time) == 0 };
    done.then_some(tm)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_length_is_in_minutes_and_from_an_hour_on_in_hours() {
        let got = [0, 29, 30, 30 * 245, 30 * 3599, 30 * 3600, 30 * 3845].map(length);
        assert_eq!(got, ["0:00", "0:00", "0:01", "4:05", "59:59", "1:00:00", "1:04:05"]);
    }

    #[test]
    fn a_time_is_shown_as_the_players_clock_has_it() {
        // Noon UTC of 2 January 2026: whatever the zone, it is that day or a neighbour, at a whole quarter.
        let t = 1_767_355_200;
        let s = local(UNIX_EPOCH + Duration::from_secs(t));
        let tm = local_tm(t).unwrap();
        assert_eq!(s.len(), 16, "{s}");
        assert!(["01/01/2026 ", "02/01/2026 ", "03/01/2026 "].iter().any(|d| s.starts_with(d)), "{s}");
        assert!(s.ends_with(&format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)));
        // A day on, the same time of day.
        let next = local(UNIX_EPOCH + Duration::from_secs(t + 86_400));
        assert!(next != s && next[10..] == s[10..], "{next}");
        assert_eq!(local(UNIX_EPOCH - Duration::from_secs(1)), "");
    }
}
