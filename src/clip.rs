//! Takes links as they are copied, while that is turned on. It looks for links to files and
//! torrents only; anything else that is copied is forgotten at once and goes nowhere.
use crate::{app::{Shared, fits, notify}, util::*};
use std::{
    io::{BufRead, BufReader, Read},
    process::{Child, Command, Stdio},
    sync::{Mutex, atomic::{AtomicU64, Ordering::SeqCst}},
    thread,
    time::{Duration, Instant},
};

/// Turning it on or off begins a new round, and watchers of older rounds leave.
static ROUND: AtomicU64 = AtomicU64::new(0);
/// `wl-paste`, which tells us about changes on Wayland.
static HELPER: Mutex<Option<Child>> = Mutex::new(None);

/// People copy addresses of pages and pictures all day to show them to others. These are the ones to download.
const KINDS: [&str; 50] = [
    "zip", "7z", "rar", "gz", "tgz", "xz", "zst", "bz2", "tar", "iso", "img", "exe", "msi", "dmg", "pkg", "deb", "rpm", "apk", "appimage", "jar", "whl", "bin", "torrent", "metalink", "meta4",
    "pdf", "epub", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "mp3", "m4a", "flac", "wav", "ogg", "opus", "mp4", "mkv", "webm", "mov", "avi", "m4v", "m3u8", "gguf", "safetensors", "parquet", "vsix",
];

/// The links in what was copied. A text that merely has some in it is left alone.
pub fn links(text: &str) -> Vec<String> {
    let words: Vec<&str> = if text.len() > 64 << 10 { vec![] } else { text.split_whitespace().collect() };
    if !words.iter().all(|w| fits(w)) {
        return vec![];
    }
    let file = |u: &str| {
        let path = u.split(['?', '#']).next().unwrap_or("").split("://").nth(1).and_then(|r| r.split_once('/')).map_or("", |r| r.1);
        path.rsplit('/').next().and_then(|n| n.rsplit_once('.')).is_some_and(|(_, e)| KINDS.contains(&e.to_lowercase().as_str()))
    };
    words.into_iter().filter(|u| crate::torrent::is_magnet(u) || file(u)).map(String::from).collect()
}

#[cfg(test)]
#[test]
fn only_links_to_files() {
    assert_eq!(links(" https://a.b/c.ZIP?x=1\n"), ["https://a.b/c.ZIP?x=1"]);
    assert_eq!(links("https://a.b/c.zip\nhttps://a.b/page magnet:?xt=urn:btih:1"), ["https://a.b/c.zip", "magnet:?xt=urn:btih:1"]);
    for t in ["", "hunter2", "see https://a.b/c.zip", "https://a.zip", "https://a.b/", "https://a.b/zip", "https://a.b/photo.jpg", "file:///etc/x.zip", "https://a.b/?f=c.zip"] {
        assert!(links(t).is_empty(), "{t}");
    }
}

fn take(q: &Shared, text: &str) {
    let mut g = q.lock().unwrap();
    let new: Vec<String> = links(text).into_iter().filter(|u| !g.items.iter().any(|i| i["url"] == u.as_str())).collect();
    for u in &new {
        g.add(u);
    }
    if !new.is_empty() {
        g.save();
        drop(g);
        notify("Downloading what you copied", &if new.len() == 1 { crate::net::url_name(&new[0]) } else { format!("{} links", new.len()) });
    }
}

/// Asks a program for the text. Nothing there, or no such program, is None.
#[cfg(not(windows))]
fn ask(c: &[&str]) -> Option<String> {
    let o = Command::new(c[0]).args(&c[1..]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

#[cfg(windows)]
fn read() -> Option<String> {
    use std::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(window: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(kind: u32) -> *mut c_void;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalLock(h: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(h: *mut c_void) -> i32;
        fn GlobalSize(h: *mut c_void) -> usize;
    }
    // SAFETY: the data stays valid while the clipboard is open and the block locked, and we copy it before letting go.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None; // another program has it right now
        }
        let h = GetClipboardData(13); // text, as UTF-16
        let p = if h.is_null() { h } else { GlobalLock(h) };
        let text = (!p.is_null()).then(|| {
            let all = std::slice::from_raw_parts(p as *const u16, GlobalSize(h) / 2);
            let text = String::from_utf16_lossy(all.split(|c| *c == 0).next().unwrap_or(&[]));
            GlobalUnlock(h);
            text
        });
        CloseClipboard();
        text
    }
}

/// How to read the clipboard here, unless Wayland tells us by itself.
#[cfg(not(windows))]
fn way() -> Res<&'static [&'static str]> {
    if cfg!(target_os = "macos") {
        return Ok(&["pbpaste"]);
    }
    let there = |p: &str| std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|d| d.join(p).is_file());
    match std::env::var_os("DISPLAY") {
        Some(_) if there("xclip") => Ok(&["xclip", "-o", "-selection", "clipboard"]),
        Some(_) if there("xsel") => Ok(&["xsel", "-b", "-o"]),
        Some(_) => fail(USAGE, "This needs xclip or xsel. Install one of them first"),
        None => fail(USAGE, "This needs a desktop"),
    }
}

pub fn stop() {
    ROUND.fetch_add(1, SeqCst);
    if let Some(mut c) = HELPER.lock().unwrap().take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

pub fn turn(q: &Shared, on: bool) -> Res<()> {
    stop();
    if on {
        begin(q, ROUND.load(SeqCst))?;
    }
    let mut g = q.lock().unwrap();
    g.settings["clipboard"] = on.into();
    g.save();
    Ok(())
}

fn begin(q: &Shared, round: u64) -> Res<()> {
    let q = q.clone();
    if cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty()) {
        // One helper that waits, not a new one every second. It ends when nobody listens to it any more.
        let each = "trap '' PIPE; { head -c 65537; printf '\\0'; } 2>/dev/null || kill $PPID";
        let c = Command::new("wl-paste").args(["--no-newline", "--type", "text", "--watch", "sh", "-c", each]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let Ok(mut c) = c else { return fail(USAGE, "This needs wl-clipboard. Install it first") };
        let (mut out, begun) = (BufReader::new(c.stdout.take().unwrap()), Instant::now());
        thread::sleep(Duration::from_millis(400));
        if c.try_wait()?.is_some() {
            return fail(USAGE, "This desktop does not let programs see what you copy");
        }
        *HELPER.lock().unwrap() = Some(c);
        thread::spawn(move || {
            let mut old = begun.elapsed();
            loop {
                let mut b = vec![];
                if out.by_ref().take(1 << 20).read_until(0, &mut b).unwrap_or(0) == 0 || ROUND.load(SeqCst) != round {
                    return;
                }
                // It begins with what was copied before, which nobody asked for.
                if std::mem::take(&mut old) > Duration::ZERO && begun.elapsed() < Duration::from_millis(600) {
                    continue;
                }
                b.pop();
                take(&q, &String::from_utf8_lossy(&b));
            }
        });
        return Ok(());
    }
    #[cfg(not(windows))]
    let read = {
        let c = way()?;
        move || ask(c)
    };
    let mut last = read();
    thread::spawn(move || {
        while ROUND.load(SeqCst) == round {
            thread::sleep(Duration::from_secs(1));
            if let Some(t) = read().filter(|t| Some(t) != last.as_ref()) {
                if ROUND.load(SeqCst) == round { take(&q, &t) }
                last = Some(t);
            }
        }
    });
    Ok(())
}
