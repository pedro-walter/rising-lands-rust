//! `GetPrivateProfileString`/`Int`: INI files read from the guest's file system (`RISING.INI` holds
//! all unit and building statistics, `MONSTRE.INI` the monster waves).

use crate::vfs::Vfs;
use std::collections::HashMap;
use std::path::PathBuf;

/// Parsed INI files, keyed by host path.
#[derive(Default)]
pub struct IniCache {
    files: HashMap<String, String>,
    /// The file that is read for one of the game's ([`Vfs::read_path`]), with its own texts or not: asked for once, as the
    /// game asks for more than a thousand values when it starts.
    read_as: HashMap<(PathBuf, bool), PathBuf>,
    /// The files read so far, as the game named them.
    pub names: std::collections::BTreeSet<String>,
}

impl IniCache {
    /// Looks a key up in an INI file on the guest's file system (`file` is a guest path). Sections
    /// and keys match case-insensitively; values are trimmed. Parsed files are cached.
    pub fn value(&mut self, vfs: &Vfs, file: &str, app: &str, key: &str) -> Option<String> {
        let found = (vfs.resolve(file)?, vfs.own_texts);
        let host = self.read_as.entry(found).or_insert_with_key(|f| vfs.read_path(f.0.clone())).clone();
        let cache_key = host.to_string_lossy().into_owned();
        if !self.files.contains_key(&cache_key) {
            let text: String = std::fs::read(&host).ok()?.iter().map(|&b| b as char).collect();
            let mut section = String::new();
            let mut out = String::new();
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with(';') {
                    continue;
                }
                if let Some(name) = line.strip_prefix('[').and_then(|l| l.split(']').next()) {
                    section = name.trim().to_ascii_lowercase();
                } else if let Some((k, v)) = line.split_once('=') {
                    // One entry per line: "section\u{1}key\u{1}value\u{2}".
                    out.push_str(&format!("{section}\u{1}{}\u{1}{}\u{2}", k.trim().to_ascii_lowercase(), v.trim()));
                }
            }
            self.files.insert(cache_key.clone(), out);
            self.names.insert(file.to_string());
        }
        let want = format!("{}\u{1}{}\u{1}", app.to_ascii_lowercase(), key.to_ascii_lowercase());
        let blob = &self.files[&cache_key];
        let start =
            blob.find(&format!("\u{2}{want}")).map(|i| i + 1).or_else(|| blob.starts_with(&want).then_some(0))?;
        let rest = &blob[start + want.len()..];
        Some(rest[..rest.find('\u{2}')?].to_string())
    }
}

/// The leading integer of a profile value, as `GetPrivateProfileInt` reads it (`"12abc"` is 12).
pub fn parse_int_prefix(v: &str) -> Option<i32> {
    let t = v.trim_start();
    let (neg, t) = t.strip_prefix('-').map_or((false, t), |r| (true, r));
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    let n: i64 = digits.parse().ok()?;
    Some(if neg { -n } else { n } as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn int_prefix_parsing() {
        assert_eq!(parse_int_prefix("  12abc"), Some(12));
        assert_eq!(parse_int_prefix("-3"), Some(-3));
        assert_eq!(parse_int_prefix("abc"), None);
        assert_eq!(parse_int_prefix(""), None);
    }

    #[test]
    fn values_are_found_case_insensitively_and_cached() {
        let root = std::env::temp_dir().join(format!("rl-ini-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("install")).unwrap();
        std::fs::write(
            root.join("install/RISING.INI"),
            "; c\n[SOLDAT]\nRAYON=7 ; x\n\nName = Soldado\n[Other]\nRAYON=1\n",
        )
        .unwrap();
        let vfs = Vfs::new(root.join("install"), root.join("disc"), root.join("user"));
        let mut ini = IniCache::default();
        assert_eq!(ini.value(&vfs, "rising.ini", "soldat", "rayon").as_deref(), Some("7 ; x"));
        assert_eq!(ini.value(&vfs, "C:\\RISING\\Rising.ini", "SOLDAT", "NAME").as_deref(), Some("Soldado"));
        assert_eq!(ini.value(&vfs, "rising.ini", "other", "rayon").as_deref(), Some("1"));
        assert_eq!(ini.value(&vfs, "rising.ini", "other", "name"), None);
        assert_eq!(ini.value(&vfs, "missing.ini", "other", "rayon"), None);
        // The parsed copy is used from now on.
        std::fs::write(root.join("install/RISING.INI"), "[SOLDAT]\nRAYON=9\n").unwrap();
        assert_eq!(ini.value(&vfs, "rising.ini", "soldat", "rayon").as_deref(), Some("7 ; x"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
