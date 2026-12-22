//! Remembers where finished downloads are, by SHA-256, so they can be reused.
use crate::util::*;
use serde_json::{Value, json};
use std::{collections::HashMap, fs, io::Write, path::{Path, PathBuf}};

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
    /// Where it came from, and the server's own name for that version.
    pub url: String,
    pub tag: String,
    stamp: String,
}

pub fn data_dir() -> Option<PathBuf> {
    let var = |v| std::env::var_os(v).map(PathBuf::from).filter(|p| p.is_absolute());
    let base = var("XDG_DATA_HOME").or_else(|| var("LOCALAPPDATA")).or_else(|| Some(var("HOME")?.join(".local/share")))?;
    Some(base.join("superfetcher"))
}

fn place() -> Option<PathBuf> {
    Some(data_dir()?.join("index.jsonl"))
}

/// Changes whenever the contents could have changed. On Unix this includes
/// ctime, which ordinary programs cannot set back.
fn stamp(path: &Path) -> Option<(u64, String)> {
    let m = fs::metadata(path).ok().filter(|m| m.is_file())?;
    #[cfg(unix)]
    let s = {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}:{}.{}:{}.{}", m.dev(), m.ino(), m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec())
    };
    #[cfg(not(unix))]
    let s = format!("{:?}", m.modified().ok()?);
    Some((m.len(), s))
}

pub fn load() -> Vec<Entry> {
    let text = place().and_then(|p| fs::read_to_string(p).ok()).unwrap_or_default();
    let mut last: HashMap<PathBuf, (usize, Entry)> = HashMap::new();
    for (i, line) in text.lines().enumerate() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if let (Some(p), Some(size), Some(sha), Some(st)) =
            (v["path"].as_str(), v["size"].as_u64(), v["sha256"].as_str(), v["stamp"].as_str())
        {
            let e = Entry { path: p.into(), size, sha256: sha.into(), stamp: st.into(),
                url: v["url"].as_str().unwrap_or("").into(), tag: v["tag"].as_str().unwrap_or("").into() };
            last.insert(p.into(), (i, e));
        }
    }
    let mut all: Vec<_> = last.into_values().collect();
    all.sort_by_key(|e| std::cmp::Reverse(e.0)); // newest first
    all.into_iter().map(|e| e.1).filter(|e| !e.url.is_empty() && e.path.exists()).collect()
}

/// Best effort: a missing index costs speed, never correctness.
pub fn remember(path: &Path, sha256: &str, url: &str, tag: Option<&str>) {
    let _ = (|| -> Option<()> {
        let path = fs::canonicalize(path).ok()?;
        let (size, stamp) = stamp(&path)?;
        let file = place()?;
        fs::create_dir_all(file.parent()?).ok()?;
        let line = json!({"path": path.to_str()?, "size": size, "sha256": sha256, "stamp": stamp,
            "url": url.split(['?', '#']).next(), "tag": tag}).to_string() + "\n";
        // One write to an append-only file: safe with several downloads at once.
        fs::OpenOptions::new().create(true).append(true).open(file).ok()?.write_all(line.as_bytes()).ok()
    })();
}

impl Entry {
    /// True if the file still has the recorded contents. Rereads it if anything about it moved.
    pub fn intact(&self) -> bool {
        match stamp(&self.path) {
            Some((size, _)) if size != self.size => false,
            Some((_, s)) if s == self.stamp => true,
            Some(_) => !self.sha256.is_empty() && sha256_file(&self.path).is_ok_and(|h| h == self.sha256),
            None => false,
        }
    }
}

const ZIPS: [&str; 13] =
    ["zip", "whl", "jar", "war", "apk", "aar", "ipa", "vsix", "nupkg", "xpi", "epub", "docx", "xlsx"];

/// `Tool-1.2.3-linux.zip` and `tool-1.3-linux.zip` belong to the same family.
pub fn family(name: &str) -> Option<String> {
    let name = name.to_lowercase();
    let ext = name.rsplit_once('.')?.1;
    if !ZIPS.contains(&ext) {
        return None;
    }
    let mut out = String::new();
    for c in name.chars() {
        let c = if c.is_ascii_digit() { '0' } else { c };
        match (out.chars().last(), c) {
            (Some('0'), '0') => {}
            (Some('0'), '.') => {} // 1.2.3 -> 0
            _ => out.push(c),
        }
    }
    Some(out)
}

/// Older versions of this file: from the index first, then from the same folder.
pub fn relatives(name: &str, dir: &Path, index: &[Entry]) -> Vec<PathBuf> {
    let Some(want) = family(name) else { return vec![] };
    let same = |p: &Path| p.file_name().and_then(|n| n.to_str()).and_then(family).as_deref() == Some(&want);
    let mut out: Vec<PathBuf> = index.iter().map(|e| e.path.clone()).filter(|p| same(p)).take(3).collect();
    let mut near: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| same(p)).collect();
    near.sort_by_key(|p| std::cmp::Reverse(fs::metadata(p).and_then(|m| m.modified()).ok()));
    for p in near.into_iter().take(3) {
        if !out.iter().any(|o| fs::canonicalize(o).ok() == fs::canonicalize(&p).ok()) {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn families() {
        assert_eq!(family("Tool-1.2.3-linux.zip"), family("tool-1.13-linux.zip"));
        assert_ne!(family("tool-1-linux.zip"), family("tool-1-mac.zip"));
        assert_eq!(family("a-1.0.tar.gz"), None);
    }
}
