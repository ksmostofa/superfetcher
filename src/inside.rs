//! Some files out of a ZIP on a server, without the rest of it.
//!
//! A ZIP ends with a list of what is in it and where, so that is read first. Then only the
//! parts that hold the wanted files are fetched, into the same hidden file that the whole ZIP
//! would use. So whoever changes their mind, either way, loses nothing.
use crate::{Opts, deliver, fetch::{self, Job, STOP, Source}, net::{Net, clean_name, content_range, url_name, validator}, ui::{Ui, size as human}, util::*, zip};
use serde_json::{Value, json};
use std::{fs::{self, File, OpenOptions}, io::{self, Read, Write}, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::SeqCst}}, time::{Duration, Instant}};

/// Less than this between two wanted parts costs less to fetch than to ask around.
const GAP: u64 = 64 << 10;
/// A list longer than this is not one that anybody made by packing files.
const LIST: u64 = 256 << 20;

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    packed: u64,
    at: u64,
    /// Where the next one begins, or the list.
    end: u64,
    crc: u32,
    method: u16,
    locked: bool,
    runs: bool,
}

pub fn is(name: &str) -> bool {
    name.get(name.len().wrapping_sub(4)..).is_some_and(|e| e.eq_ignore_ascii_case(".zip"))
}

fn n16(b: &[u8], i: usize) -> Option<u64> { Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as u64) }
fn n32(b: &[u8], i: usize) -> Option<u64> { Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as u64) }
fn n64(b: &[u8], i: usize) -> Option<u64> { Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?)) }

/// Where the list is: (from, to, how much stands before the ZIP itself).
/// `more` reads from the ZIP, for the big ones that say it elsewhere.
fn locate(tail: &[u8], size: u64, more: impl Fn(u64, u64) -> Res<Vec<u8>>) -> Res<Option<(u64, u64, u64)>> {
    let start = size - tail.len() as u64;
    let Some(i) = (0..(tail.len() + 1).saturating_sub(22)).rev().find(|&i| tail[i..i + 4] == *b"PK\x05\x06" && n16(tail, i + 20).is_some_and(|c| i + 22 + c as usize == tail.len())) else { return Ok(None) };
    let (len, at) = (n32(tail, i + 12).unwrap_or(0), n32(tail, i + 16).unwrap_or(0));
    let full = |n: u64| n == u32::MAX as u64;
    if full(len) || full(at) || n16(tail, i + 10) == Some(u16::MAX as u64) {
        if let Some(far) = i.checked_sub(20).filter(|j| tail[*j..j + 4] == *b"PK\x06\x07").and_then(|j| n64(tail, j + 8)) {
            if far.checked_add(56).is_none_or(|e| e > size) { return Ok(None) }
            let b = more(far, far + 56)?;
            let (Some(len), Some(at), true) = (n64(&b, 40), n64(&b, 48), b.starts_with(b"PK\x06\x06")) else { return Ok(None) };
            return Ok(at.checked_add(len).filter(|e| *e <= far).map(|e| (at, e, 0)));
        }
    }
    // Something may stand in front, such as the program that unpacks it.
    let end = start + i as u64;
    Ok(end.checked_sub(len).and_then(|from| Some((from, end, from.checked_sub(at)?))))
}

fn parse(dir: &[u8], from: u64, before: u64) -> Option<Vec<Entry>> {
    let (mut o, mut all) = (0, vec![]);
    while dir.get(o..o + 4) == Some(b"PK\x01\x02") {
        let h = dir.get(o..o + 46)?;
        let (n, e, c) = (n16(h, 28)? as usize, n16(h, 30)? as usize, n16(h, 32)? as usize);
        let (mut packed, mut size, mut at) = (n32(h, 20)?, n32(h, 24)?, n32(h, 42)?);
        let mut extra = dir.get(o + 46 + n..o + 46 + n + e)?;
        while let (Some(id), Some(len)) = (n16(extra, 0), n16(extra, 2)) {
            let Some(body) = extra.get(4..4 + len as usize) else { break };
            if id == 1 {
                // Only what did not fit above is here, in this order.
                let mut k = 0;
                for v in [&mut size, &mut packed, &mut at] {
                    if *v == u32::MAX as u64 { *v = n64(body, k)?; k += 8 }
                }
            }
            extra = &extra[4 + len as usize..];
        }
        let mode = n32(h, 38)? >> 16;
        let name = String::from_utf8_lossy(dir.get(o + 46..o + 46 + n)?).replace('\\', "/");
        let at = at.checked_add(before)?;
        if at.checked_add(30)?.checked_add(packed)? > from { return None }
        all.push(Entry { name, size, packed, at, end: from, crc: n32(h, 16)? as u32, method: n16(h, 10)? as u16, locked: n16(h, 8)? & 1 > 0, runs: mode & 0o170000 == 0o100000 && mode & 0o111 > 0 });
        o += 46 + n + e + c;
    }
    let mut starts: Vec<u64> = all.iter().map(|e| e.at).collect();
    starts.sort_unstable();
    for e in &mut all {
        if let Some(next) = starts.get(starts.partition_point(|s| *s <= e.at)) { e.end = *next }
        if e.end < e.at + 30 + e.packed { return None }
    }
    all.retain(|e| !e.name.ends_with('/')); // folders come with what is in them
    Some(all)
}

fn part(net: &Net, url: &str, tag: Option<&str>, size: u64, a: u64, b: u64) -> Res<Vec<u8>> {
    let mut why = String::new();
    for n in 0..4 {
        if STOP.load(SeqCst) { return fail(PAUSED, "Paused") }
        if n > 0 { std::thread::sleep(Duration::from_millis(300 << n)) }
        match net.open(url, Some((a, b)), tag) {
            Ok(r) if content_range(&r.res) == Some((a, size)) => {
                let mut v = vec![];
                match r.res.into_body().into_reader().take(b - a).read_to_end(&mut v) {
                    Ok(_) if v.len() as u64 == b - a => return Ok(v),
                    Ok(_) => why = "The connection closed early".into(),
                    Err(e) => why = e.to_string(),
                }
            }
            Ok(r) => why = format!("The server answered {}", r.res.status().as_u16()),
            Err(e) => why = e,
        }
    }
    fail(NETWORK, why)
}

/// What is in the ZIP, and how many bytes it took to find out.
fn list(net: &Net, url: &str, tag: Option<&str>, size: u64) -> Res<(Vec<Entry>, u64)> {
    let odd = || Fail { code: CORRUPT, msg: "The list of files in this ZIP cannot be read".into() };
    let from = size - size.min(zip::TAIL);
    let tail = part(net, url, tag, size, from, size)?;
    let (a, b, before) = locate(&tail, size, |a, b| part(net, url, tag, size, a, b))?.ok_or_else(odd)?;
    if b - a > LIST { return Err(odd()) }
    let (dir, cost) = if a >= from { (tail[(a - from) as usize..(b - from) as usize].to_vec(), 0) } else { (part(net, url, tag, size, a, b)?, b - a) };
    Ok((parse(&dir, a, before).ok_or_else(odd)?, tail.len() as u64 + cost))
}

/// For showing them before anything is chosen.
pub fn look(url: &str, headers: Vec<(String, String)>) -> Res<Value> {
    let net = Net::new(headers, &[url.to_string()]);
    let first = net.open(url, Some((0, 1)), None).or_else(|e| fail(NETWORK, e))?;
    let Some((0, size)) = content_range(&first.res) else { return fail(NETWORK, "This server only gives the whole ZIP") };
    let all = list(&net, &first.url, validator(&first.res).as_deref(), size)?.0;
    Ok(all.iter().map(|e| json!({"name": e.name, "size": e.size})).collect())
}

/// Where a file goes, in our own folder whatever its name says.
fn spot(name: &str) -> PathBuf {
    name.split('/').filter(|p| !["", ".", ".."].contains(p)).map(|p| {
        // Hidden files are fine in here: they are part of what was packed.
        let clean = clean_name(p);
        if p.starts_with('.') && !clean.starts_with('.') { format!(".{clean}") } else { clean }
    }).collect()
}

/// Unpacks one, and checks it on the way.
fn unpack(from: &File, e: &Entry, to: &Path) -> Res<()> {
    let bad = || Fail { code: CORRUPT, msg: format!("{} arrived damaged, or is damaged in the ZIP", e.name) };
    let mut head = [0; 30];
    read_at(from, &mut head, e.at)?;
    let skip = 30 + n16(&head, 26).unwrap_or(0) + n16(&head, 28).unwrap_or(0);
    if !head.starts_with(b"PK\x03\x04") || e.at + skip + e.packed > e.end { return Err(bad()) }
    struct Slice<'a> { f: &'a File, at: u64, end: u64 }
    impl Read for Slice<'_> {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            let n = (self.end - self.at).min(b.len() as u64) as usize;
            read_at(self.f, &mut b[..n], self.at)?;
            self.at += n as u64;
            Ok(n)
        }
    }
    let raw = io::BufReader::with_capacity(256 << 10, Slice { f: from, at: e.at + skip, end: e.at + skip + e.packed });
    let mut body: Box<dyn Read> = if e.method == 8 { Box::new(flate2::bufread::DeflateDecoder::new(raw)) } else { Box::new(raw) };
    if let Some(d) = to.parent() { fs::create_dir_all(d)? }
    let (mut out, mut crc, mut n, mut buf) = (File::create(to)?, flate2::Crc::new(), 0, vec![0; 256 << 10]);
    loop {
        if STOP.load(SeqCst) { return fail(PAUSED, "Paused") }
        let k = body.read(&mut buf).map_err(|_| bad())?;
        if k == 0 { break }
        n += k as u64;
        if n > e.size { return Err(bad()) } // it says how big it is, and may not grow past that
        crc.update(&buf[..k]);
        out.write_all(&buf[..k])?;
    }
    if n != e.size || crc.sum() != e.crc { return Err(bad()) }
    #[cfg(unix)]
    if e.runs {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(to, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// What is in `a` but not in `b`.
fn minus(a: &Ranges, b: &Ranges) -> Ranges {
    Ranges(a.0.iter().flat_map(|r| b.gaps_in(r.0, r.1)).collect())
}

/// `keep` and `notes` are the hidden file of the whole ZIP and what is known about it.
#[allow(clippy::too_many_arguments)]
pub fn get(net: &Arc<Net>, url: &str, served: String, o: &Opts, which: &str, dir: &Path, name: &str, size: u64, tag: Option<String>, trip: f64, keep: &Path, notes: &Path, ui: &mut Ui) -> Res<()> {
    let (all, asked) = list(net, &served, tag.as_deref(), size)?;
    let named: Vec<(PathBuf, u64)> = all.iter().map(|e| (PathBuf::from(&e.name), e.size)).collect();
    let mut picked: Vec<usize> = crate::torrent::chosen(which, &named).into_iter().collect();
    picked.sort_unstable();
    if picked.is_empty() {
        let shown: String = all.iter().enumerate().map(|(i, e)| format!("\n  {}  {}  ({})", i + 1, e.name, human(e.size))).collect();
        return fail(USAGE, format!("Pick from these with --only, by number or name:{shown}"));
    }
    let picked: Vec<&Entry> = picked.into_iter().map(|i| &all[i]).collect();
    if let Some(e) = picked.iter().find(|e| e.locked || ![0, 8].contains(&e.method)) {
        return fail(USAGE, format!("{} {}. Get the whole ZIP instead", e.name, if e.locked { "needs a password" } else { "is packed in a way only few programs know" }));
    }

    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(keep)?;
    if taken(&file) { return fail(DISK, "This is already being downloaded by another run") }
    let mut have = Ranges::default();
    let known = fs::read(notes).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .filter(|n| n["size"] == size && tag.is_some() && n["tag"].as_str() == tag.as_deref() && file.metadata().is_ok_and(|m| m.len() == size));
    if let Some(n) = known {
        // What was written but not yet safe on the disk is only good if the computer kept running.
        let sound = if n["boot"].as_str().is_some_and(|b| Some(b) == boot().as_deref()) { &n["written"] } else { &n["done"] };
        for r in sound.as_array().into_iter().flatten() {
            have.add(r[0].as_u64().unwrap_or(0), r[1].as_u64().unwrap_or(0).min(size));
        }
    } else {
        let _ = fs::remove_file(notes);
        file.set_len(0)?;
        sparse(&file);
        file.set_len(size)?;
    }

    let mut want = Ranges::default();
    for e in &picked {
        let near = want.0.last().filter(|l| l.1 < e.at && e.at - l.1 < GAP).map_or(e.at, |l| l.1);
        want.add(near, e.end);
    }
    let total = want.total();
    let mut wanted = want.clone();
    have.0.iter().for_each(|r| wanted.add(r.0, r.1));
    // Everything else counts as done, so nobody asks for it.
    let skip = Ranges(wanted.gaps(size));
    let mut done = have.clone();
    skip.0.iter().for_each(|r| done.add(r.0, r.1));
    let already = total - Ranges(want.0.iter().flat_map(|r| have.gaps_in(r.0, r.1)).collect()).total();

    let mut used = asked;
    if done.total() < size {
        let most = if o.connections > 0 { o.connections } else if trip > 0.3 { 64 } else { 32 };
        let source = Source { origin: url.into(), url: Mutex::new(served), tag: tag.clone() };
        let before = done.total();
        let job = Job::new(net.clone(), vec![source], file.try_clone()?, size, done, most, None, trip);
        let over = AtomicBool::new(false);
        // Beside the download, because the disk may take its time.
        let note = || {
            let (boot, mut safe, mut synced) = (boot(), have, Instant::now());
            loop {
                let begun = Instant::now();
                while begun.elapsed() < Duration::from_millis(500) && !over.load(SeqCst) { std::thread::sleep(Duration::from_millis(20)) }
                let last = over.load(SeqCst);
                let written = minus(&job.done(), &skip);
                // On the disk before the note that calls it safe, so a power cut leaves no false claims.
                if (last || synced.elapsed() > Duration::from_secs(3)) && file.sync_data().is_ok() {
                    (safe, synced) = (written.clone(), Instant::now());
                }
                let v = json!({"size": size, "tag": tag, "sha256": null, "done": safe.0, "written": written.0, "boot": boot});
                let new = notes.with_extension("new");
                if fs::write(&new, v.to_string()).is_ok() { let _ = fs::rename(&new, notes); }
                if last { return }
            }
        };
        let r = std::thread::scope(|s| {
            s.spawn(note);
            let r = job.run(None, |have, n, conns| {
                used = asked + n;
                ui.progress(already + have - before, used, Some(total), conns);
            });
            over.store(true, SeqCst);
            r
        });
        if let Err(f) = r {
            if f.msg == fetch::CHANGED {
                let _ = fs::remove_file(notes);
                return fail(NETWORK, "The ZIP changed on the server. Try again to start over with the new one");
            }
            ui.say("Paused. Run it again to continue.");
            return Err(f);
        }
    }

    let shop = deliver::workshop(dir, &format!("{url} inside"))?;
    let lock = deliver::hold(&shop)?;
    let root = shop.join("files");
    let _ = fs::remove_dir_all(&root);
    for e in &picked {
        let to = root.join(spot(&e.name));
        if let Err(f) = unpack(&file, e, &to) {
            if f.code == CORRUPT {
                // Not worth keeping: the next try has to fetch it again.
                let _ = (fs::remove_file(notes), fs::remove_file(keep));
            }
            if f.code != PAUSED { let _ = fs::remove_dir_all(&shop); }
            return Err(f);
        }
    }
    // One file goes out as itself, several as a folder: the one they are in, or one called after the ZIP.
    let made = if let [one] = &picked[..] { root.join(spot(&one.name)) } else {
        let top: Vec<_> = fs::read_dir(&root)?.flatten().map(|e| e.path()).collect();
        match &top[..] {
            [one] if one.is_dir() => one.clone(),
            _ => {
                let named = shop.join(name.get(..name.len() - 4).filter(|n| !n.is_empty() && is(name)).unwrap_or("Files"));
                deliver::rename(&root, &named)?;
                named
            }
        }
    };
    drop(lock);
    deliver::hand_over(ui, o, url, &shop, &made, dir, None, used)?;
    drop(file);
    let _ = (fs::remove_file(notes), fs::remove_file(keep));
    Ok(())
}

/// Windows gives a file all its space at once unless told that much of it stays empty.
#[cfg(windows)]
fn sparse(f: &File) {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DeviceIoControl(h: *mut std::ffi::c_void, code: u32, a: *const u8, al: u32, b: *mut u8, bl: u32, got: *mut u32, o: *mut u8) -> i32;
    }
    let mut got = 0;
    // SAFETY: the handle is open, FSCTL_SET_SPARSE takes no data, and `got` outlives the call.
    unsafe { DeviceIoControl(f.as_raw_handle() as _, 0x900C4, std::ptr::null(), 0, std::ptr::null_mut(), 0, &mut got, std::ptr::null_mut()) };
}
#[cfg(not(windows))]
fn sparse(_: &File) {}

/// Whether the app should offer to look inside.
pub fn could(item: &Value) -> bool {
    item["url"].as_str().is_some_and(|u| u.starts_with("http") && (is(&url_name(u)) || item["name"].as_str().is_some_and(is)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn places() {
        assert_eq!(spot("../../etc/passwd"), Path::new("etc/passwd"));
        assert_eq!(spot("/a//./b.txt"), Path::new("a/b.txt"));
        assert_eq!(spot("a/.git/x"), Path::new("a/.git/x"));
        assert_eq!(spot("C:/x"), Path::new("C_/x"));
        assert!(is("A.ZIP") && !is("zip") && !is("é.p"));
    }
    #[test]
    fn differences() {
        assert_eq!(minus(&Ranges(vec![(0, 10), (20, 30)]), &Ranges(vec![(5, 22)])).0, [(0, 5), (22, 30)]);
    }
    #[test]
    fn nonsense() {
        // Whatever a server sends, it must not bring us down.
        let mut x = 7u32;
        let mut b = vec![0u8; 400];
        for _ in 0..20_000 {
            for v in &mut b { x = x.wrapping_mul(1_103_515_245).wrapping_add(12345); *v = (x >> 16) as u8 }
            b[..4].copy_from_slice(b"PK\x01\x02");
            for i in [28, 30, 32] { b[i + 1] = 0 }
            let _ = parse(&b, u64::MAX, x as u64);
            b[378..382].copy_from_slice(b"PK\x05\x06");
            b[398..400].copy_from_slice(&[0, 0]);
            let _ = locate(&b, 400, |a, z| Ok(vec![1; (z - a) as usize]));
        }
    }
}
