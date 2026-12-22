//! `superfetcher race`: every downloader on this computer, on this network.
//!
//! The rules follow docs/BENCHMARK.md. Real files from three kinds of server,
//! one tool at a time in a new order each round, and only a file with the
//! right checksum counts. Then a local server acts out everyday trouble.
use crate::{index::data_dir, net::Net, util::*};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant},
};

/// After this many seconds a person has given up.
const LIMIT: f64 = 180.;

type Args = fn(&str, &str, &str) -> Vec<String>;
struct Tool {
    name: &'static str,
    about: &'static str,
    bin: PathBuf,
    args: Args,
}

macro_rules! list { ($($x:expr),* $(,)?) => { vec![$($x.to_string()),*] } }

/// Name, about, program, what `--version` must say, and the options its manual
/// gives for fast and reliable downloads: the same as in bench/tools.py.
const KNOWN: &[(&str, &str, &str, &str, Args)] = &[
    ("curl", "one connection, as browsers do", "curl", "curl ", |u, d, f| list!["-qfsSL", "-C", "-", "--retry", "20", "--retry-all-errors", "--retry-delay", "1", "-o", format!("{d}/{f}"), u]),
    ("wget", "one connection", "wget", "GNU Wget", |u, d, f| list!["-q", "-c", "--tries=20", "--waitretry=1", "--retry-connrefused", "--read-timeout=15", "-O", format!("{d}/{f}"), u]),
    ("aria2", "16 connections", "aria2c", "aria2 version", |u, d, f| list!["--no-conf", "-q", "-c", "-x16", "-s16", "-k1M", "--max-tries=20", "--retry-wait=1", "--file-allocation=none", "-d", d, "-o", f, u]),
    ("axel", "16 connections", "axel", "Axel ", |u, d, f| list!["-q", "-n", "16", "-o", format!("{d}/{f}"), u]),
    ("Hydra", "its own choice", "hydra", "Rajabzadeh", |u, d, f| list!["-q", "-O", format!("{d}/{f}"), u]),
    ("Surge", "its own choice", "surge", "Surge v", |u, d, f| list!["fetch", "--on-exists", "rename", "-o", d, "--filename", f, u]),
    ("FluxDown", "its own choice", "fluxdown", "fluxdown ", |u, d, f| list!["add", "--local", "-d", d, "-o", f, u]),
];

/// Tiny, small, middle and large on each server. Published files that never change.
type File = (&'static str, u64, &'static str);
const RIPGREP: File = ("https://github.com/BurntSushi/ripgrep/releases/download/15.1.0/ripgrep-15.1.0-x86_64-unknown-linux-musl.tar.gz", 2_263_077, "1c9297be4a084eea7ecaedf93eb03d058d6faae29bbc57ecdaf5063921491599");
const SITES: [(&str, &str, [File; 4]); 3] = [
    ("GitHub", "a big cloud", [
        RIPGREP,
        RIPGREP,
        ("https://github.com/astral-sh/python-build-standalone/releases/download/20261215/cpython-3.12.16%2B20261215-x86_64-unknown-linux-gnu-install_only_stripped.tar.gz", 31_010_528, "482ab7e324d42b0701f9ae88a8a86e9591b84a9a89d69e91d760796474609aad"),
        ("https://github.com/astral-sh/python-build-standalone/releases/download/20261215/cpython-3.12.16%2B20261215-x86_64-unknown-linux-gnu-pgo%2Blto-full.tar.zst", 92_556_012, "eff872bb6a82e410bc3299ebde0ab017db93baace8635215644c27ed1a9c5cdf"),
    ]),
    ("Node.js", "a network with copies near you", [
        ("https://nodejs.org/dist/v22.11.0/win-x64/node.lib", 2_674_874, "3581a06b68c4584d146372113eaa8c4d102127222e5041195ba38f185eef419c"),
        ("https://nodejs.org/dist/v22.11.0/node-v22.11.0-headers.tar.gz", 8_780_269, "0d42dc3b3377f49e495976dc0e4f5c3a7ffb1d714050d2f247afdbbc0898dae5"),
        ("https://nodejs.org/dist/v22.11.0/node-v22.11.0-linux-x64.tar.xz", 29_235_364, "83bf07dd343002a26211cf1fcd46a9d9534219aad42ee02847816940bf610a72"),
        ("https://nodejs.org/dist/v22.11.0/node-v22.11.0.pkg", 85_920_939, "8d658eda7699d580ccc268ca8a40ced5aeecef5bb4d19c4187e92eebac5d68ec"),
    ]),
    ("VideoLAN", "one ordinary server in France", [
        ("https://download.videolan.org/pub/videolan/vlc/0.2.92/vlc-0.2.92.tar.gz", 1_061_644, "f009e093827b8f7f2a2c4c0919ccd40cfe5184dd7feae82e1fe86ee1084f87fe"),
        ("https://download.videolan.org/pub/videolan/vlc/0.8.6i/win32/vlc-0.8.6i-win32.exe", 9_398_688, "afd20c08ebf2f73e0d1ad6a341699207728eacaa57ce8bb797fb4abb5aaf3166"),
        ("https://download.videolan.org/pub/videolan/vlc/3.0.21/vlc-3.0.21.tar.xz", 25_649_288, "24dbbe1d7dfaeea0994d5def0bbde200177347136dbfe573f5b6a4cee25afbb0"),
        ("https://download.videolan.org/pub/videolan/vlc/3.0.21/macosx/vlc-3.0.21-universal.dmg", 85_154_196, "50380e56f81d630e3531426a265abf8b3dee6c0822bb7c9e30b532c7d69a65c0"),
    ]),
];

/// What the everyday trouble takes in all, in seconds.
const BAD_DAYS: f64 = 100.;

const TROUBLE: [(&str, &str); 7] = [
    ("killed", "The computer loses power halfway"),
    ("outage", "Wi-Fi drops out for 5 seconds"),
    ("drops", "The server hangs up every 1.5 MB"),
    ("noresume", "The server cannot resume"),
    ("swapped", "The file is replaced while downloading"),
    ("again", "An older file with the same name is there"),
    ("damaged", "The file arrives damaged"),
];

static STATE: Mutex<Value> = Mutex::new(Value::Null);
static STOP: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);

fn set(f: impl FnOnce(&mut Value)) {
    f(&mut STATE.lock().unwrap());
}

pub fn state() -> Value {
    let s = STATE.lock().unwrap().clone();
    if !s.is_null() {
        return s;
    }
    let tools = tools();
    let v = json!({"phase": "idle", "tools": tools.iter().map(|t| json!({"name": t.name, "about": t.about})).collect::<Vec<_>>()});
    set(|s| *s = v.clone());
    v
}

pub fn stop() {
    STOP.store(true, SeqCst);
}

/// Starts in the background. 1 round is a first impression, 3 to be sure, 0 only the everyday trouble.
pub fn start(rounds: u64) -> Res<()> {
    if BUSY.swap(true, SeqCst) {
        return fail(USAGE, "A race is already running");
    }
    STOP.store(false, SeqCst);
    // Looking for the tools takes a moment. Show at once that it began.
    let known = state()["tools"].clone();
    set(|s| *s = json!({"phase": "warm", "tools": known, "rounds": rounds, "step": 0}));
    thread::spawn(move || {
        if let Err(f) = run(rounds.min(5)) {
            set(|s| {
                s["phase"] = "failed".into();
                s["error"] = f.msg.into();
            });
        }
        BUSY.store(false, SeqCst);
    });
    Ok(())
}

/// Finds a program and makes sure it is the one we mean: other programs are called hydra and surge too.
fn find(program: &str, says: &str) -> Option<PathBuf> {
    let file = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    // The system's own first: a shim earlier in PATH may be another downloader in disguise.
    let path = std::env::var_os("PATH")?;
    let bin = ["/usr/bin", "/opt/homebrew/bin"].iter().map(PathBuf::from).chain(std::env::split_paths(&path)).map(|d| d.join(&file)).find(|p| p.is_file())?;
    let mut c = Command::new(&bin).arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut out = c.stdout.take()?;
    let said = thread::spawn(move || {
        let mut s = vec![0; 2000];
        let mut n = 0;
        while let Ok(k) = out.read(&mut s[n..]) && k > 0 {
            n += k;
        }
        String::from_utf8_lossy(&s[..n]).into_owned()
    });
    let begin = Instant::now();
    while c.try_wait().ok()?.is_none() {
        if begin.elapsed().as_secs() >= 3 {
            let _ = c.kill();
        }
        thread::sleep(Duration::from_millis(10));
    }
    said.join().ok()?.contains(says).then_some(bin)
}

fn tools() -> Vec<Tool> {
    let me = std::env::current_exe().unwrap_or_default();
    let ours = Tool { name: "Superfetcher", about: "its own choice", bin: me, args: |u, d, f| list!["-q", "--fresh", "-o", format!("{d}/{f}"), u] };
    let rest = KNOWN.iter().filter_map(|&(name, about, program, says, args)| Some(Tool { name, about, bin: find(program, says)?, args }));
    std::iter::once(ours).chain(rest).collect()
}

/// What a folder takes up on the disk. Tools that reserve the full size first would otherwise look finished.
fn taken(dir: &Path) -> u64 {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| match e.metadata() {
        Ok(m) if m.is_dir() => taken(&e.path()),
        #[cfg(unix)]
        Ok(m) => (std::os::unix::fs::MetadataExt::blocks(&m) * 512).min(m.len()),
        #[cfg(not(unix))]
        Ok(m) => m.len(),
        _ => 0,
    }).sum()
}

fn launch(t: &Tool, url: &str, home: &Path, out: &Path, file: &str, resume: Option<&str>) -> std::io::Result<Child> {
    let mut c = Command::new(&t.bin);
    match resume {
        Some(id) => c.args(["fetch", "--resume", id]),
        None => c.args((t.args)(url, &out.to_string_lossy(), file)),
    };
    // Every tool starts knowing nothing, and leaves nothing behind.
    for (k, v) in [("HOME", ""), ("XDG_DATA_HOME", "data"), ("XDG_CONFIG_HOME", "config"), ("XDG_CACHE_HOME", "cache"), ("XDG_STATE_HOME", "state"), ("LOCALAPPDATA", "data"), ("APPDATA", "config")] {
        c.env(k, home.join(v));
    }
    let said = fs::File::create(home.join("said"))?;
    c.current_dir(home).stdin(Stdio::null()).stdout(said.try_clone()?).stderr(said).spawn()
}

fn files(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect()
}

/// A repeatable shuffle would do too, but the order should not be ours to choose.
fn shuffle<T>(v: &mut [T]) {
    use std::hash::{BuildHasher, RandomState};
    for i in (1..v.len()).rev() {
        v.swap(i, RandomState::new().hash_one(i) as usize % (i + 1));
    }
}

/// Waits for a tool, telling `tick` how it goes. None: it took too long, or the race was stopped.
fn wait(child: &mut Child, begin: Instant, mut tick: impl FnMut()) -> Option<bool> {
    let mut shown = Instant::now();
    loop {
        if let Ok(Some(s)) = child.try_wait() {
            return Some(s.success());
        }
        if begin.elapsed().as_secs_f64() > LIMIT || STOP.load(SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        if shown.elapsed().as_millis() > 150 {
            shown = Instant::now();
            tick();
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn run(rounds: u64) -> Res<()> {
    let tools = tools();
    let Some(base) = data_dir() else { return fail(DISK, "No home folder to work in") };
    let dir = base.join("race");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    struct Tidy(PathBuf);
    impl Drop for Tidy {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _tidy = Tidy(dir.clone());
    let shown: Vec<Value> = tools.iter().map(|t| json!({"name": t.name, "about": t.about})).collect();
    let steps = tools.len() * (rounds as usize * SITES.len() + TROUBLE.len());
    set(|s| *s = json!({"phase": "warm", "tools": shown, "rounds": rounds, "step": 0, "steps": steps}));

    if rounds == 0 {
        trouble(&tools, &dir);
        return finish();
    }
    let speed = line_speed();
    if STOP.load(SeqCst) {
        return finish();
    }
    if speed < 1000. {
        return fail(NETWORK, "The internet cannot be reached");
    }
    let pick = if speed < 4e5 { 0 } else if speed < 3e6 { 1 } else if speed < 2e7 { 2 } else { 3 };
    let sites: Vec<Value> = SITES.iter().map(|s| json!({"name": s.0, "about": s.1, "size": s.2[pick].1, "runs": {}})).collect();
    set(|s| {
        s["phase"] = "race".into();
        s["sites"] = sites.into();
        s["line"] = (speed as u64).into();
        s["left"] = left(s, tools.len()).into();
    });
    for round in 1..=rounds {
        for (n, site) in SITES.iter().enumerate() {
            let (url, size, sum) = site.2[pick];
            let lanes: serde_json::Map<_, _> = tools.iter().map(|t| (t.name.to_string(), json!({"state": "wait"}))).collect();
            set(|s| s["now"] = json!({"site": n, "round": round, "lanes": lanes}));
            let mut order: Vec<&Tool> = tools.iter().collect();
            shuffle(&mut order);
            for t in order {
                let (home, out) = (dir.join("home"), dir.join("home/out"));
                fs::create_dir_all(&out)?;
                let lane = |v: Value| set(|s| s["now"]["lanes"][t.name] = v);
                lane(json!({"state": "run", "done": 0, "seconds": 0}));
                let begin = Instant::now();
                let code = match launch(t, url, &home, &out, "file", None) {
                    Ok(mut c) => wait(&mut c, begin, || {
                        lane(json!({"state": "run", "done": taken(&out).min(size), "seconds": begin.elapsed().as_secs_f64()}));
                    }),
                    Err(_) => Some(false),
                };
                let secs = begin.elapsed().as_secs_f64();
                if STOP.load(SeqCst) {
                    return finish();
                }
                let right = code == Some(true) && files(&out).iter().any(|f| sha256_file(f).is_ok_and(|h| h == sum));
                if !right && std::env::var_os("SUPERFETCHER_DEBUG").is_some() {
                    eprintln!("{}: {}", t.name, fs::read_to_string(home.join("said")).unwrap_or_default());
                }
                let state = match code {
                    _ if right => "ok",
                    None => "slow",
                    Some(true) => "wrong",
                    Some(false) => "failed",
                };
                lane(json!({"state": state, "seconds": secs, "done": size}));
                set(|s| {
                    let runs = &mut s["sites"][n]["runs"][t.name];
                    if runs.is_null() {
                        *runs = json!([]);
                    }
                    runs.as_array_mut().unwrap().push(if right { secs.into() } else { Value::Null });
                    s["step"] = (s["step"].as_u64().unwrap_or(0) + 1).into();
                    s["left"] = left(s, tools.len()).into();
                });
                let _ = fs::remove_dir_all(&home);
                thread::sleep(Duration::from_millis(400)); // let the line go quiet
            }
        }
    }
    trouble(&tools, &dir);
    finish()
}

/// Seconds of racing still to come: each server as it went so far, or as the line suggests.
fn left(s: &Value, tools: usize) -> u64 {
    let (line, rounds) = (s["line"].as_f64().unwrap_or(1e6), s["rounds"].as_u64().unwrap_or(1) as usize);
    let race: f64 = s["sites"].as_array().into_iter().flatten().map(|site| {
        let runs: Vec<f64> = site["runs"].as_object().into_iter().flatten().flat_map(|t| t.1.as_array().into_iter().flatten()).map(|x| x.as_f64().unwrap_or(LIMIT / 2.)).collect();
        let usual = if runs.is_empty() { site["size"].as_f64().unwrap_or(0.) / line + 1. } else { runs.iter().sum::<f64>() / runs.len() as f64 };
        (tools * rounds).saturating_sub(runs.len()) as f64 * (usual + 0.5)
    }).sum();
    (race + BAD_DAYS) as u64
}

fn finish() -> Res<()> {
    set(|s| {
        s["phase"] = if STOP.load(SeqCst) { "stopped" } else { "done" }.into();
        s["now"] = Value::Null;
    });
    Ok(())
}

/// Four connections for four seconds. Only decides which size of file is worth racing.
fn line_speed() -> f64 {
    let (begin, got, net) = (Instant::now(), AtomicU64::new(0), Net::new(vec![], &[]));
    thread::scope(|s| {
        for part in 0..4 {
            let (net, got) = (&net, &got);
            s.spawn(move || {
                let (url, size, _) = SITES[1].2[2];
                let from = size / 4 * part;
                let Ok(mut o) = net.open(url, Some((from, from + size / 4)), None) else { return };
                let (mut r, mut buf) = (o.res.body_mut().as_reader(), vec![0; 65536]);
                while begin.elapsed().as_secs_f64() < 4. && !STOP.load(SeqCst) {
                    match r.read(&mut buf) {
                        Ok(n) if n > 0 => got.fetch_add(n as u64, SeqCst),
                        _ => break,
                    };
                }
            });
        }
    });
    got.load(SeqCst) as f64 / begin.elapsed().as_secs_f64()
}

const SIZE: usize = 8_000_000;

/// The other half: a server on this computer that behaves as badly as real ones.
struct Site {
    mode: &'static str,
    old: Arc<Vec<u8>>,
    new: Arc<Vec<u8>>,
    sum: String,
    sent: AtomicUsize,
    live: AtomicUsize,
    down: OnceLock<Instant>,
    over: AtomicBool,
}

fn noise(mut x: u64) -> Vec<u8> {
    let mut v = Vec::with_capacity(SIZE);
    while v.len() < SIZE {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.extend_from_slice(&x.to_le_bytes());
    }
    v
}

fn act_up(s: &Site, c: TcpStream) -> Option<()> {
    let (mut r, mut line, mut range, mut same) = (BufReader::new(&c), String::new(), None, true);
    c.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    r.read_line(&mut line).ok()?;
    let (head, path) = (line.starts_with("HEAD"), line.split(' ').nth(1)?.to_string());
    let old = s.mode == "swapped" && s.sent.load(SeqCst) < SIZE * 2 / 5;
    let (data, tag) = if old { (&s.old, "\"old\"") } else { (&s.new, "\"new\"") };
    loop {
        line.clear();
        if r.read_line(&mut line).ok()? <= 2 {
            break;
        }
        let Some((k, v)) = line.split_once(':') else { continue };
        match (k.to_ascii_lowercase().as_str(), v.trim()) {
            ("range", v) => range = v.strip_prefix("bytes=").and_then(|v| v.split_once('-')).and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse().unwrap_or(SIZE - 1).min(SIZE - 1)))),
            ("if-range", v) => same = v == tag,
            _ => {}
        }
    }
    let mut w = &c;
    let mut short = |code: &str, extra: &str, body: &str| {
        write!(w, "HTTP/1.1 {code}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).ok()
    };
    if s.mode == "damaged" && path == "/file.zip.sha256" {
        return short("200 OK", "", &format!("{}  file.zip\n", s.sum));
    }
    if path != "/file.zip" {
        return short("404 Not Found", "", "");
    }
    let limit = |at: usize| s.mode == "outage" && at > SIZE * 2 / 5;
    if limit(s.sent.load(SeqCst)) && s.down.get_or_init(Instant::now).elapsed().as_secs() < 5 {
        return None;
    }
    if s.mode == "noresume" || !same {
        range = None;
    }
    let (a, b) = range.unwrap_or((0, SIZE - 1));
    if a >= SIZE {
        return short("416 Range Not Satisfiable", &format!("Content-Range: bytes */{SIZE}\r\n"), "");
    }
    let status = if range.is_some() { format!("206 Partial Content\r\nContent-Range: bytes {a}-{b}/{SIZE}") } else { "200 OK".into() };
    let accept = if s.mode == "noresume" { "" } else { "Accept-Ranges: bytes\r\n" };
    let day = if old { 21 } else { 22 };
    write!(w, "HTTP/1.1 {status}\r\n{accept}ETag: {tag}\r\nLast-Modified: {}, {day} Dec 2026 10:00:00 GMT\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", if old { "Mon" } else { "Tue" }, b + 1 - a).ok()?;
    if head {
        return Some(());
    }
    s.live.fetch_add(1, SeqCst);
    let mut send = || {
        let mut mine = 0;
        for i in (a..=b).step_by(32768) {
            // 4 MB/s in all, shared by whoever is connected
            thread::sleep(Duration::from_secs_f64(32768. / 4e6 * s.live.load(SeqCst).max(1) as f64));
            let part = &data[i..(i + 32768).min(b + 1)];
            if s.over.load(SeqCst) || s.mode == "drops" && mine >= 1_500_000 || limit(s.sent.load(SeqCst)) && s.down.get().is_none_or(|d| d.elapsed().as_secs() < 5) {
                s.down.get_or_init(Instant::now);
                return None;
            }
            let bad = SIZE / 2;
            if s.mode == "damaged" && (i..i + part.len()).contains(&bad) {
                let mut part = part.to_vec();
                part[bad - i] ^= 1;
                w.write_all(&part).ok()?;
            } else {
                w.write_all(part).ok()?;
            }
            mine += part.len();
            s.sent.fetch_add(part.len(), SeqCst);
        }
        Some(())
    };
    let r = send();
    s.live.fetch_sub(1, SeqCst);
    r
}

/// One tool through one bad day. Where a person would try again, it is tried again.
fn bad_day(t: &Tool, site: &Arc<Site>, home: &Path) -> std::io::Result<(&'static str, f64)> {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let url = format!("http://{}/file.zip", l.local_addr()?);
    l.set_nonblocking(true)?;
    let s = site.clone();
    thread::spawn(move || {
        while !s.over.load(SeqCst) {
            match l.accept() {
                Ok((c, _)) => {
                    let _ = c.set_nonblocking(false);
                    let s = s.clone();
                    thread::spawn(move || act_up(&s, c));
                }
                Err(_) => thread::sleep(Duration::from_millis(2)),
            }
        }
    });
    let out = home.join("out");
    fs::create_dir_all(&out)?;
    if site.mode == "again" {
        fs::write(out.join("file.zip"), &site.old[..SIZE * 5 / 8])?;
    }
    let (begin, mut code, mut resume) = (Instant::now(), Some(false), None);
    for turn in 0..5 {
        if turn > 0 {
            thread::sleep(Duration::from_millis(if turn == 1 && site.mode == "killed" { 300 } else { 3000 }));
        }
        let mut c = launch(t, &url, home, &out, "file.zip", resume.as_deref())?;
        if turn == 0 && site.mode == "killed" {
            while c.try_wait()?.is_none() && site.sent.load(SeqCst) < SIZE / 2 && begin.elapsed().as_secs() < 30 && !STOP.load(SeqCst) {
                thread::sleep(Duration::from_millis(5));
            }
            let _ = c.kill();
            let _ = c.wait();
            continue;
        }
        code = wait(&mut c, begin, || {});
        if code != Some(false) || site.mode == "damaged" {
            break;
        }
        // Surge prints the command that carries on. A person would use it.
        resume = fs::read_to_string(home.join("said")).ok().and_then(|s| Some(s.split_once("surge fetch --resume ")?.1.split_whitespace().next()?.to_string()));
    }
    let secs = begin.elapsed().as_secs_f64();
    let whole = files(&out).iter().any(|f| fs::read(f).is_ok_and(|b| b == *site.new || site.mode == "swapped" && b == *site.old));
    let state = match (site.mode, code) {
        ("damaged", Some(false)) => "ok",
        ("damaged", Some(true)) => "wrong",
        (_, Some(true)) if whole => "ok",
        (_, Some(true)) => "wrong",
        (_, None) => "slow",
        _ => "failed",
    };
    Ok((state, secs))
}

fn trouble(tools: &[Tool], dir: &Path) {
    let (old, new) = (Arc::new(noise(0x9e37_79b9_7f4a_7c15)), Arc::new(noise(0xd1b5_4a32_d192_ed03)));
    let mut h = Sha::new();
    h.update(&new);
    let sum = h.hex();
    set(|s| {
        s["phase"] = "trouble".into();
        s["now"] = Value::Null;
        s["trouble"] = TROUBLE.iter().map(|t| json!({"about": t.1, "tools": {}})).collect::<Vec<_>>().into();
    });
    for (n, (mode, _)) in TROUBLE.iter().enumerate() {
        set(|s| s["left"] = (((TROUBLE.len() - n) as f64 * BAD_DAYS / TROUBLE.len() as f64) as u64).into());
        thread::scope(|s| {
            for t in tools {
                let (old, new, sum) = (old.clone(), new.clone(), sum.clone());
                s.spawn(move || {
                    // A server and a folder each, so they do not get in each other's way.
                    let site = Arc::new(Site { mode, old, new, sum, sent: 0.into(), live: 0.into(), down: OnceLock::new(), over: false.into() });
                    let home = dir.join(format!("home-{}", t.name));
                    set(|s| s["trouble"][n]["tools"][t.name] = json!({"state": "run"}));
                    let (state, secs) = bad_day(t, &site, &home).unwrap_or(("failed", 0.));
                    site.over.store(true, SeqCst);
                    let _ = fs::remove_dir_all(&home);
                    if !STOP.load(SeqCst) {
                        set(|s| {
                            s["trouble"][n]["tools"][t.name] = json!({"state": state, "seconds": secs});
                            s["step"] = (s["step"].as_u64().unwrap_or(0) + 1).into();
                        });
                    }
                });
            }
        });
        if STOP.load(SeqCst) {
            return;
        }
    }
}

/// `superfetcher race`, for computers without a screen.
pub fn cli(args: &[String]) -> Res<()> {
    let has = |f| args.iter().any(|a| a == f);
    let rounds = if has("--trouble") { 0 } else if has("--quick") { 1 } else { 3 };
    start(rounds)?;
    let mut told = String::new();
    while BUSY.load(SeqCst) {
        thread::sleep(Duration::from_millis(200));
        let s = STATE.lock().unwrap().clone();
        let what = match s["phase"].as_str() {
            Some("warm") => "Looking at your line".into(),
            Some("race") => format!("{}, round {} of {rounds}", s["sites"][s["now"]["site"].as_u64().unwrap_or(0) as usize]["name"].as_str().unwrap_or(""), s["now"]["round"]),
            Some("trouble") => "Everyday trouble".into(),
            _ => continue,
        };
        if what != told {
            eprintln!("{what}");
            told = what;
        }
    }
    let s = STATE.lock().unwrap().clone();
    if has("--json") {
        println!("{s}");
        return Ok(());
    }
    if s["phase"] == "failed" {
        return fail(NETWORK, s["error"].as_str().unwrap_or("The race failed"));
    }
    let names: Vec<&str> = s["tools"].as_array().into_iter().flatten().filter_map(|t| t["name"].as_str()).collect();
    println!("{:42}{}", "Seconds, middle result", names.iter().map(|n| format!("{n:>13}")).collect::<String>());
    for site in s["sites"].as_array().into_iter().flatten() {
        let cell = |n: &&str| middle(&site["runs"][*n]).map_or("failed".into(), |s| format!("{s:.1}"));
        println!("{:42}{}", format!("{}, {} MB", site["name"].as_str().unwrap_or(""), site["size"].as_u64().unwrap_or(0) / 1_000_000), names.iter().map(|n| format!("{:>13}", cell(n))).collect::<String>());
    }
    for t in s["trouble"].as_array().into_iter().flatten() {
        let cell = |n: &&str| match t["tools"][*n]["state"].as_str() {
            Some("ok") => format!("{:.1}", t["tools"][*n]["seconds"].as_f64().unwrap_or(0.)),
            Some("wrong") => "WRONG FILE".into(),
            _ => "gave up".into(),
        };
        println!("{:42}{}", t["about"].as_str().unwrap_or(""), names.iter().map(|n| format!("{:>13}", cell(n))).collect::<String>());
    }
    Ok(())
}

/// The middle of the good runs, if more than half were good.
fn middle(runs: &Value) -> Option<f64> {
    let all = runs.as_array()?;
    let mut v: Vec<f64> = all.iter().filter_map(Value::as_f64).collect();
    v.sort_by(f64::total_cmp);
    (v.len() * 2 > all.len()).then(|| (v[(v.len() - 1) / 2] + v[v.len() / 2]) / 2.)
}
