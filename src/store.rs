//! The app's saved state in %APPDATA%\TerraStudio: safe reading, dated copies and recovery.
//!
//! A file that cannot be read back is never treated as "nothing saved yet": it is set aside
//! and the newest good copy takes its place, so one bad write cannot wipe weeks of work.

use super::{format_utc_ymd, now, write_atomic};
use serde_json::{json, Value};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

const FILES: [&str; 3] = ["last.json", "config.json", "data.json"];
/// Dated copies kept per file.
const KEEP_DAILY: usize = 14;
/// Copies kept from before a backup was restored, per file.
const KEEP_BEFORE_RESTORE: usize = 5;

pub fn backups_dir(dir: &Path) -> PathBuf {
    dir.join("backups")
}

fn stem(name: &str) -> &str {
    name.trim_end_matches(".json")
}

fn parse(bytes: &[u8]) -> Option<Value> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    serde_json::from_slice::<Value>(bytes).ok().filter(Value::is_object)
}

/// Copies named "<prefix>...json", oldest first (the names sort by date).
fn copies(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(backups_dir(dir))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(prefix) && n.ends_with(".json")))
        .collect();
    out.sort();
    out
}

fn prune(dir: &Path, prefix: &str, keep: usize) {
    let all = copies(dir, prefix);
    for old in all.iter().take(all.len().saturating_sub(keep)) {
        let _ = fs::remove_file(old);
    }
}

/// Reads one state file. A missing file is an empty object. A damaged one is moved to
/// backups and replaced by the newest good dated copy. Err means the file exists but
/// could not be opened, so callers must not write over it.
pub fn read(dir: &Path, name: &str) -> Result<Value, String> {
    let path = dir.join(name);
    let mut tries = 0;
    let bytes = loop {
        match fs::read(&path) {
            Ok(b) => break b,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(json!({})),
            // Antivirus and backup tools can hold the file for a moment.
            Err(_) if tries < 8 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(60));
            }
            Err(e) => return Err(format!("{name} could not be opened: {e}")),
        }
    };
    if let Some(v) = parse(&bytes) {
        return Ok(v);
    }
    let bdir = backups_dir(dir);
    let _ = fs::create_dir_all(&bdir);
    fs::rename(&path, bdir.join(format!("{}-damaged-{}.json", stem(name), now())))
        .map_err(|e| format!("{name} is damaged and could not be set aside: {e}"))?;
    let good = copies(dir, &format!("{}-20", stem(name)))
        .into_iter()
        .rev()
        .find_map(|p| fs::read(p).ok().and_then(|b| parse(&b).map(|v| (b, v))));
    Ok(match good {
        Some((b, v)) => {
            let _ = write_atomic(&path, &b);
            v
        }
        None => json!({}),
    })
}

/// Keeps one copy per day of each state file. Runs at every start.
pub fn daily_copy(dir: &Path) {
    let day = format_utc_ymd(now() as i64);
    for name in FILES {
        copy_good(dir, name, &format!("{}-{day}.json", stem(name)), false);
        prune(dir, &format!("{}-20", stem(name)), KEEP_DAILY);
    }
}

/// Keeps what is there now, right before a restored backup replaces it.
pub fn copy_before_restore(dir: &Path) -> Result<(), String> {
    for name in FILES {
        let prefix = format!("{}-before-restore-", stem(name));
        if dir.join(name).exists() && !copy_good(dir, name, &format!("{prefix}{}.json", now()), true) {
            return Err(format!("the current {name} could not be copied first"));
        }
        prune(dir, &prefix, KEEP_BEFORE_RESTORE);
    }
    Ok(())
}

/// Copies a readable state file into backups. With `any`, a damaged one is copied too.
fn copy_good(dir: &Path, name: &str, to: &str, any: bool) -> bool {
    let bdir = backups_dir(dir);
    let dest = bdir.join(to);
    if dest.exists() {
        return true;
    }
    let Ok(bytes) = fs::read(dir.join(name)) else { return false };
    if !any && parse(&bytes).is_none() {
        return false;
    }
    fs::create_dir_all(&bdir).is_ok() && write_atomic(&dest, &bytes).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("terra-store-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn damaged_file_falls_back_to_the_newest_good_copy() {
        let d = tmp("damaged");
        assert_eq!(read(&d, "last.json").unwrap(), json!({}));
        fs::create_dir_all(backups_dir(&d)).unwrap();
        fs::write(backups_dir(&d).join("last-2026-12-01.json"), r#"{"plans":1}"#).unwrap();
        fs::write(backups_dir(&d).join("last-2026-12-02.json"), r#"{"plans":2}"#).unwrap();
        fs::write(backups_dir(&d).join("last-2026-12-03.json"), "").unwrap();
        fs::write(d.join("last.json"), r#"{"plans":3,"work":{"da"#).unwrap();
        assert_eq!(read(&d, "last.json").unwrap()["plans"], 2);
        assert_eq!(parse(&fs::read(d.join("last.json")).unwrap()).unwrap()["plans"], 2);
        // The damaged file is kept, and never picked as a good copy.
        assert_eq!(copies(&d, "last-damaged-").len(), 1);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn daily_copies_skip_damaged_files_and_are_pruned() {
        let d = tmp("daily");
        fs::write(d.join("last.json"), "\u{FEFF}{\"a\":1}").unwrap();
        fs::write(d.join("config.json"), "{oops").unwrap();
        fs::create_dir_all(backups_dir(&d)).unwrap();
        for i in 10..30 {
            fs::write(backups_dir(&d).join(format!("last-2020-01-{i}.json")), "{}").unwrap();
        }
        daily_copy(&d);
        let kept = copies(&d, "last-20");
        assert_eq!(kept.len(), KEEP_DAILY);
        assert!(parse(&fs::read(kept.last().unwrap()).unwrap()).unwrap()["a"] == 1);
        assert!(copies(&d, "config-20").is_empty());
        let _ = fs::remove_dir_all(&d);
    }
}
