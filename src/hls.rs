//! Streams (`.m3u8`) without any other program: finds the best picture, gets the pieces several
//! at a time, unlocks them if the key is offered openly, and joins them. A live one is recorded until it ends.
use crate::{Opts, deliver, play, fetch::{STOP, throttle}, net::{Net, clean_name, join, url_name}, ui::Ui, util::*};
use aws_lc_rs::cipher::{AES_128, DecryptionContext, PaddedBlockDecryptingKey, UnboundCipherKey};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Write},
    path::Path,
    sync::{Mutex, atomic::{AtomicU64, Ordering::SeqCst}},
    thread,
    time::{Duration, Instant},
};

const LANES: usize = 8;

#[derive(Clone, PartialEq, Debug)]
struct Part {
    url: String,
    range: Option<(u64, u64)>,
    key: Option<(String, [u8; 16])>,
    seconds: f64,
}

#[derive(Default, Debug)]
struct List {
    /// What a player needs before the first piece.
    head: Option<Part>,
    parts: Vec<Part>,
    first: u64,
    over: bool,
    every: f64,
}

/// `KEY=value,KEY="a, b"` as a map.
fn fields(s: &str) -> HashMap<String, String> {
    let (mut out, mut rest) = (HashMap::new(), s);
    while let Some((k, v)) = rest.split_once('=') {
        let (v, r) = match v.strip_prefix('"') {
            Some(q) => q.split_once('"').map_or((q, ""), |(v, r)| (v, r.trim_start_matches(','))),
            None => v.split_once(',').unwrap_or((v, "")),
        };
        out.insert(k.trim().to_string(), v.to_string());
        rest = r;
    }
    out
}

/// The address of the best picture that is not above `most` lines, and whether the sound comes apart from it.
fn best(text: &str, base: &str, most: u32) -> Option<(String, bool)> {
    let mut all = vec![];
    let mut lines = text.lines().map(str::trim);
    while let Some(l) = lines.next() {
        let Some(f) = l.strip_prefix("#EXT-X-STREAM-INF:").map(fields) else { continue };
        let url = lines.by_ref().find(|l| !l.is_empty() && !l.starts_with('#'))?;
        let tall: u32 = f.get("RESOLUTION").and_then(|r| r.split_once('x')?.1.parse().ok()).unwrap_or(0);
        let rate: u64 = f.get("BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0);
        // Sound in a group of its own, unless that group has no address: then it is inside.
        let apart = f.get("AUDIO").is_some_and(|g| text.lines().filter_map(|l| l.trim().strip_prefix("#EXT-X-MEDIA:")).map(fields).any(|m| m.get("GROUP-ID") == Some(g) && m.contains_key("URI")));
        all.push(((most == 0 || tall <= most, tall, rate), join(base, url), apart));
    }
    // If all are above the wish, the smallest comes closest.
    let some = all.iter().any(|a| a.0.0);
    if some { all.into_iter().max_by_key(|a| a.0) } else { all.into_iter().min_by_key(|a| a.0) }.map(|a| (a.1, a.2))
}

fn read(text: &str, base: &str) -> Res<List> {
    let mut l = List { every: 4., ..Default::default() };
    let (mut key, mut iv, mut range, mut seconds, mut at) = (None::<String>, None::<[u8; 16]>, None::<(u64, u64)>, 0., HashMap::<String, u64>::new());
    let span = |s: &str, from: u64| -> Option<(u64, u64)> {
        let (n, o) = s.split_once('@').map_or((s, None), |(n, o)| (n, o.parse().ok()));
        let a = o.unwrap_or(from);
        Some((a, a.checked_add(n.parse().ok()?)?))
    };
    let mut wanted = None::<String>;
    for line in text.lines().map(str::trim).filter(|x| !x.is_empty()) {
        if let Some(v) = line.strip_prefix("#EXTINF:") {
            seconds = v.split(',').next().and_then(|n| n.trim().parse().ok()).unwrap_or(0.);
        } else if let Some(v) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            l.every = v.parse().unwrap_or(4.);
        } else if let Some(v) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            l.first = v.parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            wanted = Some(v.into());
        } else if let Some(v) = line.strip_prefix("#EXT-X-KEY:") {
            let f = fields(v);
            match f.get("METHOD").map(String::as_str) {
                Some("NONE") => key = None,
                Some("AES-128") => {
                    key = Some(join(base, f.get("URI").map_or("", |u| u)));
                    iv = f.get("IV").and_then(|v| u128::from_str_radix(v.trim_start_matches("0x").trim_start_matches("0X"), 16).ok()).map(u128::to_be_bytes);
                }
                // Copy protection of paid films. Not ours to break.
                _ => return fail(USAGE, "This stream is copy protected"),
            }
        } else if let Some(v) = line.strip_prefix("#EXT-X-MAP:") {
            let f = fields(v);
            l.head = Some(Part { url: join(base, f.get("URI").map_or("", |u| u)), range: f.get("BYTERANGE").and_then(|r| span(r, 0)), key: None, seconds: 0. });
        } else if line == "#EXT-X-ENDLIST" {
            l.over = true;
        } else if !line.starts_with('#') {
            let url = join(base, line);
            if let Some(w) = wanted.take() {
                range = span(&w, at.get(&url).copied().unwrap_or(0));
                if let Some(r) = range { at.insert(url.clone(), r.1); }
            }
            let n = l.first + l.parts.len() as u64;
            l.parts.push(Part { url, range: range.take(), key: key.clone().map(|k| (k, iv.unwrap_or(u128::from(n).to_be_bytes()))), seconds });
        }
    }
    Ok(l)
}

fn text(net: &Net, url: &str) -> Res<(String, String)> {
    let o = net.open(url, None, None).or_else(|e| fail(NETWORK, e))?;
    if !o.res.status().is_success() {
        return fail(if o.res.status() == 404 { NOT_FOUND } else { NETWORK }, format!("The server answered {}", o.res.status().as_u16()));
    }
    let (at, mut s) = (o.url.clone(), String::new());
    o.res.into_body().into_reader().take(32 << 20).read_to_string(&mut s)?;
    Ok((s, at))
}

struct Get<'a> {
    net: &'a Net,
    keys: Mutex<HashMap<String, [u8; 16]>>,
    got: AtomicU64,
}

impl Get<'_> {
    fn bytes(&self, url: &str, range: Option<(u64, u64)>) -> Result<Vec<u8>, String> {
        let o = self.net.open(url, range, None)?;
        let code = o.res.status().as_u16();
        if !(code == 206 || code == 200) {
            return Err(format!("The server answered {code}"));
        }
        let whole = crate::net::header(&o.res, "content-length").and_then(|n| n.parse::<usize>().ok());
        let (mut b, mut buf, mut body) = (vec![], vec![0; 64 << 10], o.res.into_body().into_reader());
        loop {
            let n = body.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 { break }
            b.extend_from_slice(&buf[..n]);
            self.got.fetch_add(n as u64, SeqCst);
            throttle(n);
            if STOP.load(SeqCst) || b.len() > 1 << 30 { return Err("Stopped".into()) }
        }
        if whole.is_some_and(|w| w != b.len()) {
            return Err("The connection closed early".into());
        }
        Ok(match range {
            Some((x, y)) if code == 200 => b.get(x as usize..y as usize).ok_or("The server sent something else")?.to_vec(),
            _ => b,
        })
    }

    fn part(&self, p: &Part) -> Res<Vec<u8>> {
        let mut last = String::new();
        for n in 0..8 {
            if STOP.load(SeqCst) {
                return fail(PAUSED, "Paused");
            }
            match self.bytes(&p.url, p.range).and_then(|b| self.open(p, b)) {
                Ok(b) => return Ok(b),
                Err(e) => last = e,
            }
            thread::sleep(Duration::from_millis(150 << n.min(5)));
        }
        fail(NETWORK, last)
    }

    fn open(&self, p: &Part, mut b: Vec<u8>) -> Result<Vec<u8>, String> {
        let Some((url, iv)) = &p.key else { return Ok(b) };
        let known = self.keys.lock().unwrap().get(url).copied();
        let key = match known {
            Some(k) => k,
            None => {
                let k: [u8; 16] = self.bytes(url, None)?.try_into().map_err(|_| "The key of this stream is not open to everyone")?;
                self.keys.lock().unwrap().insert(url.clone(), k);
                k
            }
        };
        let bad = "A piece could not be unlocked";
        let k = PaddedBlockDecryptingKey::cbc_pkcs7(UnboundCipherKey::new(&AES_128, &key).map_err(|_| bad)?).map_err(|_| bad)?;
        let n = k.decrypt(&mut b, DecryptionContext::Iv128((*iv).into())).map_err(|_| bad)?.len();
        b.truncate(n);
        Ok(b)
    }
}

/// Ok(false): this one needs yt-dlp, because sound and picture come apart.
pub fn get(net: &Net, url: &str, o: &Opts, dir: &Path) -> Res<bool> {
    let (mut list, mut at) = text(net, url)?;
    if !list.trim_start_matches('\u{feff}').starts_with("#EXTM3U") {
        return Ok(false);
    }
    if let Some((u, apart)) = best(&list, &at, o.quality) {
        if apart {
            return Ok(false);
        }
        (list, at) = text(net, &u)?;
    }
    let mut l = read(&list, &at)?;
    let live = !l.over;
    if l.parts.is_empty() && !live {
        return fail(NOT_FOUND, "There is nothing in this stream");
    }
    let stem = url_name(url);
    let stem = stem.strip_suffix(".m3u8").unwrap_or(&stem);
    // "index" and "master" say nothing; the folder above usually does.
    let stem = if ["index", "master", "playlist", "stream", "chunklist"].contains(&stem) { url.split(['?', '#']).next().and_then(|u| u.rsplit('/').nth(1)).filter(|s| !s.contains('.') && !s.is_empty()).unwrap_or(stem) } else { stem };
    let name = o.name.clone().unwrap_or_else(|| clean_name(&format!("{}.{}", percent_decode(stem), if l.head.is_some() { "mp4" } else { "ts" })));
    let shop = deliver::workshop(dir, url)?;
    let hold = deliver::hold(&shop)?;
    let (file, notes) = (shop.join(&name), shop.join("done"));
    let mut ui = Ui::new(&name, o.json, o.quiet);
    let g = Get { net, keys: Mutex::default(), got: AtomicU64::new(0) };
    // Joined so far: how many pieces, and how long the file was then. Live ones cannot go on later.
    let (mut next, mut long) = fs::read_to_string(&notes).ok().filter(|_| !live).and_then(|t| { let (a, b) = t.split_once(' ')?; Some((a.parse::<usize>().ok()?, b.trim().parse::<u64>().ok()?)) }).unwrap_or((0, 0));
    let mut out = fs::OpenOptions::new().create(true).truncate(false).write(true).open(&file)?;
    if out.metadata()?.len() < long { (next, long) = (0, 0) }
    out.set_len(long)?;
    std::io::Seek::seek(&mut out, std::io::SeekFrom::End(0))?;
    if long == 0 && let Some(h) = &l.head {
        let b = g.part(h)?;
        out.write_all(&b)?;
        long = b.len() as u64;
    }
    play::part(&file, &name, None);
    // It is joined in order, so everything up to the end of it can be watched.
    let show = |long: u64| if let Some(at) = play::wanted() { play::tell(at, long.max(at)) };
    let (mut seen, mut heard, all) = (HashSet::new(), Instant::now(), l.parts.iter().map(|p| p.seconds).sum::<f64>());
    let (mut been, mut fresh) = (l.parts.iter().take(next).map(|p| p.seconds).sum::<f64>(), l.parts.split_off(next.min(l.parts.len())));
    if live { ui.say("This is live. Recording until it ends, or until you press Ctrl+C.") }
    loop {
        if live {
            // The same piece stays in the list for a while.
            fresh = fresh.into_iter().enumerate().filter(|(n, _)| seen.insert(l.first + *n as u64)).map(|x| x.1).collect();
        }
        if !fresh.is_empty() { heard = Instant::now() }
        for row in fresh.chunks(LANES) {
            let before = long;
            let got: Vec<Res<Vec<u8>>> = thread::scope(|s| {
                let jobs: Vec<_> = row.iter().map(|p| s.spawn(|| g.part(p))).collect();
                while !jobs.iter().all(|j| j.is_finished()) {
                    let net = g.got.load(SeqCst);
                    // Nobody says how big it will be, but the time that is done tells.
                    let whole = (!live && been > 0. && all > 0.).then_some((before as f64 / been * all) as u64);
                    show(before);
                    ui.progress(net.max(before), net, whole.filter(|w| *w > net.max(before)), row.len());
                    thread::sleep(Duration::from_millis(20));
                }
                jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| fail(NETWORK, "Something went wrong"))).collect()
            });
            for (b, p) in got.into_iter().zip(row) {
                match b {
                    Ok(b) => {
                        out.write_all(&b)?;
                        (next, long, been) = (next + 1, long + b.len() as u64, been + p.seconds);
                    }
                    // What is gone from a live one is gone. Keep what comes.
                    Err(e) if live && e.code != PAUSED => ui.say("A few seconds are missing."),
                    Err(e) if live => { drop(e); break }
                    Err(e) => {
                        let _ = fs::write(&notes, format!("{next} {long}"));
                        if e.code == PAUSED { ui.say("Paused. Run it again to continue.") }
                        return Err(e);
                    }
                }
            }
            if !live { let _ = fs::write(&notes, format!("{next} {long}")); }
        }
        if !live || l.over || STOP.load(SeqCst) || heard.elapsed() > Duration::from_secs(90) {
            break;
        }
        let wait = Instant::now();
        while wait.elapsed().as_secs_f64() < (l.every / 2.).clamp(0.5, 5.) && !STOP.load(SeqCst) {
            show(long);
            thread::sleep(Duration::from_millis(50));
        }
        if let Ok((t, u)) = text(net, &at) {
            l = read(&t, &u)?;
        }
        fresh = std::mem::take(&mut l.parts);
    }
    if long == 0 {
        return fail(PAUSED, "Nothing was recorded");
    }
    let _ = fs::remove_file(&notes);
    drop((out, hold));
    let file = mp4(&file).unwrap_or(file);
    deliver::hand_over(&mut ui, o, url, &shop, &file, dir, None, g.got.load(SeqCst))?;
    Ok(true)
}

/// The same picture and sound in the wrapping that every phone and player opens, if ffmpeg is here to do it.
fn mp4(file: &Path) -> Option<std::path::PathBuf> {
    let to = file.with_extension("mp4");
    let ok = file.extension()? == "ts" && std::process::Command::new("ffmpeg").args(["-v", "error", "-y", "-i"]).arg(file).args(["-c", "copy", "-movflags", "+faststart"]).arg(&to)
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
    if !ok { let _ = (to != *file).then(|| fs::remove_file(&to)); }
    ok.then_some(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lists() {
        let m = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,CODECS=\"a,b\"\nlow/i.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080\nhigh/i.m3u8\n";
        assert_eq!(best(m, "https://h/v/m.m3u8", 0).unwrap(), ("https://h/v/high/i.m3u8".into(), false));
        assert_eq!(best(m, "https://h/v/m.m3u8", 720).unwrap().0, "https://h/v/low/i.m3u8");
        assert_eq!(best(m, "https://h/v/m.m3u8", 144).unwrap().0, "https://h/v/low/i.m3u8");
        let apart = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",URI=\"s.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=1,AUDIO=\"a\"\nv.m3u8\n";
        assert!(best(apart, "https://h/", 0).unwrap().1);
        let l = read("#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:7\n#EXT-X-MAP:URI=\"i.mp4\",BYTERANGE=\"100@0\"\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:5.5,\n#EXT-X-BYTERANGE:10@100\na.m4s\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:6,\n#EXT-X-BYTERANGE:20\na.m4s\n#EXT-X-ENDLIST\n", "https://h/v/x.m3u8").ok().unwrap();
        assert!(l.over && l.parts.len() == 2 && l.head.unwrap().range == Some((0, 100)));
        assert_eq!((l.parts[0].range, l.parts[1].range), (Some((100, 110)), Some((110, 130))));
        assert_eq!(l.parts[0].key, Some(("https://h/v/k".into(), 7u128.to_be_bytes())));
        assert!(l.parts[1].key.is_none());
        assert!(read("#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"x\"\n", "https://h/").is_err());
    }
}
