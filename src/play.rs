//! Playing something while it is still on its way.
//!
//! The first half runs in the download itself: the app writes `want OFFSET` to its stdin, the
//! download then brings what lies there first and says how far it has come. The second half runs
//! in the app: an address any player can open, which waits for bytes that are not here yet.
use crate::{app::{Queue, Shared}, util::*};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Condvar, Mutex, atomic::{AtomicBool, AtomicU64, Ordering::SeqCst}},
    thread,
    time::{Duration, Instant},
};

const NOBODY: u64 = u64::MAX;
static WANT: AtomicU64 = AtomicU64::new(NOBODY);
static FRESH: AtomicBool = AtomicBool::new(false);
static WISHES: Mutex<Vec<u64>> = Mutex::new(vec![]);
/// Which file of a torrent, counted from 1. 0: the biggest one that plays.
pub static WHICH: AtomicU64 = AtomicU64::new(0);

struct Part {
    path: PathBuf,
    name: String,
    size: Option<u64>,
    /// The last two places we spoke of.
    said: [Option<(Instant, u64, u64)>; 2],
}
static PART: Mutex<Option<Part>> = Mutex::new(None);

/// "OFFSET" or "OFFSET FILE", from the app.
pub fn wish(line: &str) {
    let mut n = line.split(' ').map(|n| n.parse().ok());
    if let Some(Some(at)) = n.next() {
        WHICH.store(n.next().flatten().unwrap_or(0), SeqCst);
        WANT.store(at, SeqCst);
        WISHES.lock().unwrap().push(at);
        FRESH.store(true, SeqCst);
    }
}

/// Where somebody is watching, if anybody is.
pub fn wanted() -> Option<u64> {
    Some(WANT.load(SeqCst)).filter(|w| *w != NOBODY)
}

/// Everything that was asked for since the last time. Our own page asks for picture and sound at once.
pub fn wishes() -> Vec<u64> {
    std::mem::take(&mut WISHES.lock().unwrap())
}

/// Whether that changed since this was last asked.
pub fn fresh() -> bool {
    FRESH.swap(false, SeqCst)
}

/// The file that is growing now.
pub fn part(path: &Path, name: &str, size: Option<u64>) {
    *PART.lock().unwrap() = Some(Part { path: std::path::absolute(path).unwrap_or(path.into()), name: name.into(), size, said: [None; 2] });
}

/// Where in the growing file the pieces of picture and sound will be.
pub fn pieces(p: Option<Value>) {
    if let Some(p) = p { println!("{}", json!({"event": "pieces", "pieces": p})) }
}

/// Everything from `at` to `to` is in the file.
pub fn tell(at: u64, to: u64) {
    let mut g = PART.lock().unwrap();
    let Some(p) = g.as_mut() else { return };
    let whole = p.size == Some(to);
    if p.said.iter().flatten().any(|(when, a, t)| *a == at && (*t == to || !whole && *t > at && when.elapsed() < Duration::from_millis(200))) {
        return;
    }
    let old = p.said.iter().position(|s| s.is_some_and(|s| s.1 == at)).unwrap_or_else(|| if p.said[0].map(|s| s.0) > p.said[1].map(|s| s.0) { 1 } else { 0 });
    p.said[old] = Some((Instant::now(), at, to));
    println!("{}", json!({"event": "have", "part": p.path, "name": p.name, "size": p.size, "at": at, "to": to.max(at)}));
}

/// What a file is to a player, by its name: the type to announce. None: nothing to play.
pub fn kind(name: &str) -> Option<&'static str> {
    Some(match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "ts" | "m2ts" | "mts" => "video/mp2t",
        "avi" => "video/x-msvideo",
        "wmv" => "video/x-ms-wmv",
        "flv" => "video/x-flv",
        "mpg" | "mpeg" | "vob" => "video/mpeg",
        "ogv" => "video/ogg",
        "3gp" => "video/3gpp",
        "mp3" => "audio/mpeg",
        "m4a" | "m4b" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wma" => "audio/x-ms-wma",
        _ => return None,
    })
}

/// The biggest film of a torrent, or else its biggest song.
pub fn main_one<'a>(files: impl Iterator<Item = (&'a str, u64)>) -> Option<usize> {
    files.enumerate().filter_map(|(n, (name, size))| Some((kind(name)?.starts_with("video"), size, n))).max().map(|x| x.2)
}

/// One thing being watched, for as long as the app runs.
pub struct Show {
    pub key: String,
    pub id: u64,
    /// Which file of a torrent, counted from 1.
    file: Option<u64>,
    s: Mutex<Seen>,
    news: Condvar,
}

#[derive(Default)]
struct Seen {
    path: PathBuf,
    /// Kept open, so that the end of the download changes nothing for whoever is watching.
    /// Not on Windows: it does not move files, or folders with files, that anyone has open.
    open: Option<Arc<File>>,
    name: String,
    known: bool,
    size: Option<u64>,
    have: Ranges,
    /// Picture and sound one by one, for our own page.
    pieces: Option<Value>,
    /// When somebody last asked for something.
    used: Option<Instant>,
    /// Everything there will ever be is here.
    over: bool,
    gone: bool,
    /// The download failed. It may be tried again.
    stuck: bool,
    /// Where the download was last told to go.
    want: Option<u64>,
    /// The newest request that is waiting for something. Older ones do not pull the download back.
    turn: u64,
    /// A video page: this simpler version of the same video is passed on until ours is ready.
    away: Option<(Arc<crate::net::Net>, String)>,
}

impl Seen {
    fn set(&mut self, path: &Path) {
        self.open = File::open(path).ok().filter(|_| !cfg!(windows)).map(Arc::new);
        (self.path, self.known) = (path.into(), true);
    }
    fn finish(&mut self) {
        let len = self.open.as_ref().map_or_else(|| std::fs::metadata(&self.path), |f| f.metadata()).map_or(0, |m| m.len());
        (self.size, self.over, self.have) = (Some(len), true, Ranges(vec![(0, len)]));
    }
    fn read(&self, buf: &mut [u8], at: u64) -> std::io::Result<()> {
        match &self.open {
            Some(f) => read_at(f, buf, at),
            None => read_at(&File::open(&self.path)?, buf, at),
        }
    }
}

impl Show {
    /// News from the download.
    pub fn hear(&self, v: &Value) {
        let mut s = self.s.lock().unwrap();
        if s.over || s.away.is_some() {
            return;
        }
        if v["event"] == "pieces" {
            s.pieces = Some(v["pieces"].clone());
            return;
        }
        let path = Path::new(v["part"].as_str().unwrap_or(""));
        if !s.known || s.path != path {
            s.have = Ranges::default();
            s.set(path);
        }
        s.name = v["name"].as_str().unwrap_or("").into();
        s.size = v["size"].as_u64();
        s.have.add(v["at"].as_u64().unwrap_or(0), v["to"].as_u64().unwrap_or(0));
        self.news.notify_all();
    }
    /// The download begins again: what it had may count for nothing now.
    pub fn again(&self) {
        let mut s = self.s.lock().unwrap();
        if !s.over && s.away.is_none() {
            s.pieces = None;
            (s.known, s.open, s.want, s.have, s.stuck) = (false, None, None, Ranges::default(), false);
        }
    }
    pub fn done(&self, item: &Value) {
        let mut s = self.s.lock().unwrap();
        if s.away.is_some() {
            return;
        }
        if (s.open.is_none() || !s.known) && let Some(p) = here(item, self.file) {
            s.name = p.file_name().unwrap_or_default().to_string_lossy().into();
            s.set(&p);
        }
        s.finish();
        self.news.notify_all();
    }
    pub fn fail(&self) {
        self.s.lock().unwrap().stuck = true;
        self.news.notify_all();
    }
    /// Nobody watches it any more, and what it holds open is no longer a file.
    pub fn stale(&self) -> bool {
        let s = self.s.lock().unwrap();
        s.over && s.used.is_none_or(|u| u.elapsed() > Duration::from_secs(600)) && !s.path.exists()
    }
    pub fn end(&self) {
        self.s.lock().unwrap().gone = true;
        self.news.notify_all();
    }

    /// Waits for the byte at `at`. How far it goes from there; `at` itself if the file ends
    /// before it; None if it will never come, or nobody is listening any more.
    fn ready(&self, q: &Shared, at: u64, turn: u64, piece: bool, c: &TcpStream) -> Option<u64> {
        let r = self.wait(q, at, turn, piece, c);
        let mut s = self.s.lock().unwrap();
        if s.turn == turn {
            s.turn = 0;
        }
        r
    }
    fn wait(&self, q: &Shared, at: u64, turn: u64, piece: bool, c: &TcpStream) -> Option<u64> {
        let (begun, mut asked) = (Instant::now(), None::<Instant>);
        loop {
            let ask = {
                let mut s = self.s.lock().unwrap();
                if s.gone || s.stuck && !s.over || begun.elapsed() > Duration::from_secs(900) {
                    return None;
                }
                if s.known {
                    let to = s.have.reach(at);
                    if to > at || s.over || s.size.is_some_and(|z| at >= z) {
                        return Some(to);
                    }
                }
                s.turn = s.turn.max(turn);
                // It may be on its way here already, from somewhere before.
                let coming = s.want.is_some_and(|w| w <= at && (w == at || s.have.reach(w) >= at));
                (piece || s.turn == turn) && !coming && asked.is_none_or(|a| a.elapsed() > Duration::from_secs(1))
            };
            if ask {
                let sent = q.lock().unwrap().tell(self.id, &format!("want {at} {}", self.file.unwrap_or(0)));
                asked = Some(Instant::now());
                if sent {
                    self.s.lock().unwrap().want = Some(at);
                }
            }
            // A player that jumped elsewhere has hung up on this one.
            let _ = c.set_read_timeout(Some(Duration::from_millis(1)));
            if matches!(c.peek(&mut [0]), Ok(0)) {
                return None;
            }
            let s = self.s.lock().unwrap();
            if !s.known || s.have.reach(at) <= at {
                let _ = self.news.wait_timeout(s, Duration::from_millis(200));
            }
        }
    }

    /// Answers one request of a player.
    pub fn serve(&self, q: &Shared, c: &TcpStream, head: bool, range: Option<&str>, pieces: bool) -> Option<()> {
        static TURN: AtomicU64 = AtomicU64::new(1);
        let turn = TURN.fetch_add(1, SeqCst);
        let _ = c.set_write_timeout(None); // paused is not gone
        let mut w = c;
        self.s.lock().unwrap().used = Some(Instant::now());
        if pieces {
            if self.s.lock().unwrap().away.is_none() { self.ready(q, 0, turn, false, c)?; }
            let all = self.s.lock().unwrap().pieces.clone().unwrap_or(Value::Null).to_string();
            return write!(w, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{all}", all.len()).ok();
        }
        // bytes=A-B, bytes=A- or, for the end, bytes=-N.
        let (a, b) = range.and_then(|r| r.trim().strip_prefix("bytes=")?.split(',').next()?.split_once('-')).map_or((None, None), |(a, b)| (a.parse::<u64>().ok(), b.parse::<u64>().ok()));
        // Our own page: one piece of picture or sound. Two of them may wait at the same time.
        let piece = a.is_some() && b.is_some();
        let away = self.s.lock().unwrap().away.clone();
        let (size, name) = if let Some((net, url)) = &away {
            let o = net.open(url, Some((0, 1)), None).ok()?;
            (Some(crate::net::content_range(&o.res)?.1), "video.mp4".to_string())
        } else {
            self.ready(q, if a.is_none() && b.is_some() { 0 } else { a.unwrap_or(0) }, turn, piece, c)?;
            let s = self.s.lock().unwrap();
            (s.size, s.name.clone())
        };
        let (from, end, code) = match (size, a, b) {
            (Some(z), None, Some(n)) => (z.saturating_sub(n), z, "206 Partial Content"),
            (Some(z), Some(a), _) if a >= z => {
                return write!(w, "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{z}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").ok();
            }
            (Some(z), Some(a), b) => (a, b.map_or(z, |b| b.saturating_add(1).clamp(a, z)), "206 Partial Content"),
            (Some(z), None, None) => (0, z, "200 OK"),
            // Nobody knows yet how long a stream will be, so there is no jumping around in it.
            (None, ..) => (0, u64::MAX, "200 OK"),
        };
        write!(w, "HTTP/1.1 {code}\r\nContent-Type: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n", kind(&name).unwrap_or("application/octet-stream")).ok()?;
        if let Some(z) = size {
            write!(w, "Accept-Ranges: bytes\r\nContent-Length: {}\r\n", end - from).ok()?;
            if code.starts_with("206") {
                write!(w, "Content-Range: bytes {from}-{}/{z}\r\n", end.max(1) - 1).ok()?;
            }
        }
        // Without a length, players only believe that this is the end if it comes in marked pieces.
        let marked = size.is_none();
        write!(w, "{}\r\n", if marked { "Transfer-Encoding: chunked\r\n" } else { "" }).ok()?;
        let (mut at, mut buf) = (from, vec![0; 256 << 10]);
        while at < end && !head {
            if let Some((net, url)) = &away {
                // In pieces: some sites slow a long answer down to the speed of watching.
                let to = end.min(at + (8 << 20));
                let o = net.open(url, Some((at, to)), None).ok().filter(|o| crate::net::content_range(&o.res).is_some_and(|r| r.0 == at))?;
                let n = std::io::copy(&mut o.res.into_body().into_reader().take(to - at), &mut w).ok()?;
                if n == 0 { return None }
                at += n;
                continue;
            }
            let to = self.ready(q, at, turn, piece, c)?.min(end);
            if to <= at {
                break;
            }
            let n = ((to - at) as usize).min(buf.len());
            {
                let mut s = self.s.lock().unwrap();
                s.used = Some(Instant::now());
                s.read(&mut buf[..n], at).ok()?;
            }
            if marked { write!(w, "{n:x}\r\n").ok()? }
            w.write_all(&buf[..n]).ok()?;
            if marked { write!(w, "\r\n").ok()? }
            at += n as u64;
        }
        if marked && !head { write!(w, "0\r\n\r\n").ok()? }
        Some(())
    }
}

/// Where a finished item, or one file of it, is.
fn here(item: &Value, file: Option<u64>) -> Option<PathBuf> {
    let p = PathBuf::from(item["path"].as_str()?);
    if p.is_file() {
        return Some(p);
    }
    let files = item["files"].as_array()?;
    let n = file.map(|n| n as usize - 1).or_else(|| main_one(files.iter().map(|f| (f["name"].as_str().unwrap_or(""), f["size"].as_u64().unwrap_or(0)))))?;
    Some(p.join(files.get(n)?["name"].as_str()?)).filter(|p| p.is_file())
}

/// Gives an address for playing an item, and gets it going if it is not.
pub fn start(q: &Shared, id: u64, file: Option<u64>) -> Res<Value> {
    let mut g = q.lock().unwrap();
    let busy = g.busy(id);
    let Some(i) = g.item(id) else { return fail(NOT_FOUND, "That is not in the list any more") };
    let done = i["state"] == "done";
    let files = i["files"].as_array().cloned().unwrap_or_default();
    let file = file.filter(|n| (1..=files.len() as u64).contains(n))
        .or_else(|| main_one(files.iter().map(|f| (f["name"].as_str().unwrap_or(""), f["size"].as_u64().unwrap_or(0)))).map(|n| n as u64 + 1));
    let page = i["page"] == true && !done;
    let name = file.and_then(|n| files[n as usize - 1]["name"].as_str()).or(i["name"].as_str()).unwrap_or("").to_string();
    let name = name.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    if i["url"] == "" && !done || i["text"].is_string() || files.is_empty() && kind(&name).is_none() && !page && !crate::torrent::is_magnet(i["url"].as_str().unwrap_or("")) || !files.is_empty() && file.is_none() {
        return fail(USAGE, "There is nothing to play in that");
    }
    let found = here(i, file);
    if done && found.is_none() {
        return fail(NOT_FOUND, "The file is not there any more");
    }
    if !done && i["state"] != "active" {
        if busy {
            return fail(USAGE, "It is just stopping. Try again in a moment");
        }
        // Somebody is waiting in front of the screen: this one goes before all others.
        (i["state"], i["now"], i["play"]) = ("waiting".into(), true.into(), true.into());
    }
    let (url, audio, headers) = (i["url"].as_str().unwrap_or("").to_string(), i["audio"] == true, i["headers"].clone());
    if done { g.shows.retain(|s| s.id != id || s.s.lock().unwrap().path.exists()) }
    let old = g.shows.iter().find(|s| s.id == id && s.file == file && { let s = s.s.lock().unwrap(); !s.gone && s.away.is_some() == page }).cloned();
    let show = match old {
        Some(s) => {
            s.s.lock().unwrap().stuck = false;
            s
        }
        None => {
            let s = Arc::new(Show { key: crate::app::key()?, id, file, s: Mutex::default(), news: Condvar::new() });
            if let Some(p) = found.filter(|_| done) {
                let mut s = s.s.lock().unwrap();
                s.name = p.file_name().unwrap_or_default().to_string_lossy().into();
                s.set(&p);
                s.finish();
            }
            if g.shows.len() > 30 {
                g.shows.remove(0).end();
            }
            g.shows.push(s.clone());
            s
        }
    };
    g.save();
    drop(g);
    if page && show.s.lock().unwrap().away.is_none() {
        let Some((url, more)) = crate::video::simple(&url, audio) else {
            show.end();
            q.lock().unwrap().shows.retain(|s| s.key != show.key);
            return fail(NETWORK, "This site only lets it play once it is here");
        };
        let own = headers.as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())));
        let net = crate::net::Net::new(more.into_iter().chain(own).collect(), std::slice::from_ref(&url));
        show.s.lock().unwrap().away = Some((Arc::new(net), url));
    }
    let safe: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let kind = kind(&name).unwrap_or(if audio { "audio/mp4" } else { "video/mp4" });
    Ok(json!({"at": format!("/play/{}/{safe}", show.key), "name": name, "kind": kind}))
}

pub fn find(g: &Queue, path: &str) -> Option<Arc<Show>> {
    let key = path.strip_prefix("/play/")?.split('/').next()?;
    g.shows.iter().find(|s| crate::app::same(&s.key, key)).cloned()
}

/// Opens the address in a player of this computer. Its name, or None if there is none.
pub fn outside(url: &str) -> Option<String> {
    let run = |name: &str, args: &[&str]| {
        let mut c = Command::new(name);
        c.args(args).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // `open` on a Mac ends at once and says whether there is such an app.
        if name == "open" { return c.status().is_ok_and(|s| s.success()) }
        c.spawn().is_ok_and(|mut c| { thread::spawn(move || c.wait()); true })
    };
    let all: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
        &[("open", &["-a", "IINA"]), ("open", &["-a", "VLC"]), ("/opt/homebrew/bin/mpv", &["--"]), ("/usr/local/bin/mpv", &["--"]), ("open", &["-a", "QuickTime Player"])]
    } else if cfg!(windows) {
        &[("C:\\Program Files\\VideoLAN\\VLC\\vlc.exe", &[]), ("C:\\Program Files (x86)\\VideoLAN\\VLC\\vlc.exe", &[]), ("mpv.exe", &["--"]), ("C:\\Program Files\\Windows Media Player\\wmplayer.exe", &[])]
    } else {
        &[("mpv", &["--force-window=immediate", "--"]), ("vlc", &[]), ("celluloid", &[]), ("haruna", &[]), ("smplayer", &[]), ("totem", &[]), ("showtime", &[])]
    };
    if let Some(p) = std::env::var_os("SUPERFETCHER_PLAYER").map(|p| p.to_string_lossy().into_owned()) {
        return run(&p, &[]).then_some(p);
    }
    all.iter().find(|(n, a)| run(n, a)).map(|(n, a)| if *n == "open" { a[1].into() } else { Path::new(n).file_stem().unwrap_or_default().to_string_lossy().into_owned() })
}

#[cfg(test)]
#[test]
fn picks_the_film() {
    let files = [("a/readme.txt", 9_000), ("a/sample.mkv", 50), ("a/Film.MKV", 700), ("a/song.flac", 5_000)];
    assert_eq!(main_one(files.into_iter()), Some(2));
    assert_eq!(main_one([("x.iso", 5)].into_iter()), None);
    assert_eq!(main_one([("1.mp3", 5), ("2.mp3", 6)].into_iter()), Some(1));
}
