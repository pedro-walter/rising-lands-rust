//! `RL_AUDIO_HASH=file`: a hash of the mixer's output for each tick of a headless run, to check
//! that native ports sound as the original does (`rl-tool audio-hash`). The state hash leaves the
//! sound buffers out, so this is what checks the sound ports. Local only: it is not part of
//! `scenarios/*.hashes`.

use std::io::{BufWriter, Write};

/// The audio hash file: a line per mixer output, `<hash> <peak>`, the hash in hex and the largest
/// sample (0: silence) in decimal.
pub struct AudioHash {
    out: BufWriter<std::fs::File>,
}

impl AudioHash {
    /// `None` unless `RL_AUDIO_HASH` is set.
    pub fn from_env() -> Result<Option<AudioHash>, String> {
        let Some(p) = std::env::var_os("RL_AUDIO_HASH").map(std::path::PathBuf::from) else { return Ok(None) };
        AudioHash::create(&p).map(Some).map_err(|e| format!("RL_AUDIO_HASH: {}: {e}", p.display()))
    }

    fn create(p: &std::path::Path) -> std::io::Result<AudioHash> {
        Ok(AudioHash { out: BufWriter::new(std::fs::File::create(p)?) })
    }

    /// Takes the samples mixed for one tick.
    pub fn note(&mut self, samples: &[i16]) {
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let h = crate::lockstep::hash_bytes(samples.len() as u64, &bytes);
        let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        let _ = writeln!(self.out, "{h:016x} {peak}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_per_tick_tells_the_samples_apart() {
        let p = std::env::temp_dir().join(format!("rl-audio-hash-{}", std::process::id()));
        let mut h = AudioHash::create(&p).unwrap();
        for s in [&[0i16; 4][..], &[0, 1, 0, 0], &[0, 0, 1, 0], &[0; 4], &[0; 2], &[-32768, 5]] {
            h.note(s);
        }
        drop(h);
        let t = std::fs::read_to_string(&p).unwrap();
        std::fs::remove_file(&p).unwrap();
        let lines: Vec<(&str, &str)> = t.lines().map(|l| l.split_once(' ').unwrap()).collect();
        let peaks: Vec<&str> = lines.iter().map(|l| l.1).collect();
        assert_eq!(peaks, ["0", "1", "1", "0", "0", "32768"]);
        assert_eq!(lines[0], lines[3]);
        let hashes: std::collections::HashSet<&str> = lines.iter().map(|l| l.0).collect();
        assert_eq!(hashes.len(), 5, "{t}");
        assert!(hashes.iter().all(|h| h.len() == 16));
    }
}
