//! `superfetcher app`: a download queue with a local web interface.
//!
//! Every download is this same program run with --json, so a crash in one
//! cannot touch the others, and closing a child's stdin asks it to pause.
//! The server listens on this computer only and requires a random token.
use crate::{index::data_dir, nearby::Transfer, swap, util::*};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, atomic::{AtomicU64, Ordering::SeqCst}},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const PAGE: &str = include_str!("../ui/index.html");
const TOKENS: &str = include_str!("../ui/tokens.css");
const THEMES: &str = include_str!("../ui/themes.json");
const WORDS: &str = include_str!("../ui/words.json");
const ICON: &str = include_str!("../ui/icon.svg");
/// Inter, latin subset. SIL Open Font License, see ui/inter-license.txt.
const FONT: &[u8] = include_bytes!("../ui/inter.woff2");

pub struct Queue {
    /// Newest last. Each item is the JSON the page shows.
    pub items: Vec<Value>,
    running: HashMap<u64, Child>,
    /// Finished torrents that are being shared (give.rs).
    pub giving: HashMap<u64, Child>,
    pub settings: Value,
    pub next: u64,
    file: PathBuf,
    /// While phones are allowed: the address they use and their own key.
    phone: Option<(String, String)>,
    /// One-time keys for fetching a finished file: (key, path).
    tickets: Vec<(String, PathBuf)>,
    /// Devices nearby, while that is on, and what goes between us.
    pub near: Option<swap::Near>,
    pub moving: HashMap<u64, Arc<Transfer>>,
    pub outs: HashMap<u64, swap::Out>,
    pub staged: HashMap<String, Arc<AtomicU64>>,
    /// What is being watched (play.rs).
    pub shows: Vec<Arc<crate::play::Show>>,
    /// Whether we answer programs made for aria2 (aria.rs).
    pub aria: bool,
}

pub type Shared = Arc<Mutex<Queue>>;

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map_or(".".into(), PathBuf::from)
}

/// Only the owner may read these: they hold the token and download history.
pub fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let new = path.with_extension("new");
    let mut o = fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&new)?.write_all(text.as_bytes())?;
    fs::rename(new, path)
}

impl Queue {
    pub fn save(&self) {
        let _ = write_private(&self.file, &json!({"items": self.items, "settings": self.settings, "next": self.next}).to_string());
    }
    pub fn folder(&self) -> &Path {
        self.file.parent().unwrap_or(Path::new("."))
    }
    pub fn item(&mut self, id: u64) -> Option<&mut Value> {
        self.items.iter_mut().find(|i| i["id"] == id)
    }
    /// One line to a running download. False if it is not running.
    pub fn tell(&mut self, id: u64, line: &str) -> bool {
        self.running.get_mut(&id).and_then(|c| c.stdin.as_mut()).is_some_and(|i| writeln!(i, "{line}").is_ok())
    }
    pub fn busy(&self, id: u64) -> bool {
        self.running.contains_key(&id)
    }
    /// Minutes since 1970 on the clock of whoever set the hours.
    fn minute(&self) -> i64 {
        now() as i64 / 60 - self.settings["zone"].as_i64().unwrap_or(0)
    }
    /// The addresses of what is running.
    fn active(&self) -> Vec<String> {
        self.items.iter().filter(|i| i["id"].as_u64().is_some_and(|id| self.running.contains_key(&id))).filter_map(|i| i["url"].as_str().map(String::from)).collect()
    }
    /// Holding new downloads back until their hours, by the clock of whoever turned this on.
    fn asleep(&self) -> bool {
        let minute = self.minute();
        self.settings["night"] == true && !self.settings["hours"].as_str().and_then(hours).is_none_or(|h| within(h, self.settings["days"].as_str().unwrap_or(ALL), minute))
    }
    /// Splits the total speed limit between the downloads that are running.
    pub fn share_limit(&mut self) {
        let total = self.settings["limit"].as_u64().unwrap_or(0);
        let each = if total == 0 { 0 } else { (total / self.running.len().max(1) as u64).max(1) };
        let active = self.active();
        for (id, c) in &mut self.running {
            let url = self.items.iter().find(|i| i["id"] == *id).and_then(|i| i["url"].as_str()).unwrap_or("");
            let each = crate::rules::speed(&self.settings, url, &active, each);
            if let Some(i) = &mut c.stdin {
                let _ = writeln!(i, "limit {each}");
            }
        }
        // What goes out does not slow what comes in, so sharing has the limit to itself.
        let each = if total == 0 { 0 } else { (total / self.giving.len().max(1) as u64).max(1) };
        for i in self.giving.values_mut().filter_map(|c| c.stdin.as_mut()) {
            let _ = writeln!(i, "limit {each}");
        }
    }
    pub fn add(&mut self, url: &str) -> u64 {
        // A new link for a file that stopped partway carries on with it.
        let name = crate::net::url_name(url);
        let stuck = self.items.iter_mut().find(|i| {
            i["state"] == "failed" && i["url"] != url && i["done"].as_u64() > Some(0) && crate::net::url_name(i["url"].as_str().unwrap_or("")) == name
        });
        if let Some(i) = stuck {
            i["replaces"] = i["url"].clone();
            i["url"] = url.into();
            i["state"] = "waiting".into();
            return i["id"].as_u64().unwrap_or(0);
        }
        let id = self.next;
        self.next += 1;
        let dir = crate::rules::find(&self.settings, url).map(|r| r["dir"].clone()).filter(|d| d.is_string()).unwrap_or(self.settings["dir"].clone());
        self.items.push(json!({"id": id, "url": url, "name": if crate::torrent::is_magnet(url) { crate::torrent::magnet_name(url) } else { crate::net::url_name(url) }, "state": "waiting",
            "dir": dir, "added": now()}));
        id
    }
}

pub fn run(args: &[String]) -> Res<()> {
    let quiet = args.iter().any(|a| a == "--no-open");
    let Some(dir) = data_dir() else { return fail(DISK, "No home folder to keep the queue in") };
    fs::create_dir_all(&dir)?;
    let note = dir.join("app.json");

    // A link given on the way in, such as a magnet link clicked on a page.
    // The bookmark for browsers without our button puts `superfetcher:` in front.
    let link = args.iter().map(|a| a.strip_prefix("superfetcher:").unwrap_or(a)).find(|a| a.starts_with("http://") || a.starts_with("https://") || crate::torrent::is_magnet(a)).map(String::from);

    // Already open? Show that one instead of starting a second queue.
    if let Some(v) = fs::read_to_string(&note).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())
        && let (Some(port), Some(token)) = (v["port"].as_u64(), v["token"].as_str())
        && call(port as u16, token, "GET", "/api/state", "").is_some_and(|r| r.is_ok())
    {
        if let Some(l) = link {
            call(port as u16, token, "POST", "/api/add", &json!({"urls": [l]}).to_string());
        }
        let url = format!("http://127.0.0.1:{port}/#{token}");
        println!("{url}");
        if !quiet {
            window(&url);
        }
        return Ok(());
    }

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let token = key()?;
    write_private(&note, &json!({"port": port, "token": token}).to_string())?;

    let file = dir.join("queue.json");
    let saved: Value = fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}));
    let mut items = saved["items"].as_array().cloned().unwrap_or_default();
    for i in &mut items {
        if i["state"] == "active" {
            i["state"] = "waiting".into(); // we were interrupted: carry on
            if i["url"] == "" {
                i["state"] = "failed".into(); // but nobody waits for this one any more
                i["error"] = "Stopped when Superfetcher closed".into();
            }
        }
    }
    items.retain(|i| i["to"] != "your phone");
    let downloads = std::env::var_os("SUPERFETCHER_DOWNLOADS").map_or(home().join("Downloads"), PathBuf::from);
    let mut settings = json!({"dir": downloads, "at_once": 3, "limit": 0, "quality": 0, "subs": false, "night": false, "hours": "01:00-06:00", "days": ALL, "sort": false, "unpack": false, "after": "", "zone": 0, "nearby": false, "known": {}, "name": null, "aria2": null, "share": "off", "clipboard": false, "tray": true, "lang": "en", "rules": [], "follow": [], "sum": {"files": 0, "bytes": 0, "saved": 0, "since": now()}});
    for k in ["nearby", "known", "name", "dir", "at_once", "limit", "quality", "subs", "night", "hours", "days", "sort", "unpack", "zone", "aria2", "share", "clipboard", "tray", "lang", "rules", "follow", "sum"] {
        if !saved["settings"][k].is_null() {
            settings[k] = saved["settings"][k].clone();
        }
    }
    let q: Shared = Arc::new(Mutex::new(Queue {
        items, running: HashMap::new(), giving: HashMap::new(), settings, next: saved["next"].as_u64().unwrap_or(1), file, phone: None, tickets: vec![],
        near: None, moving: HashMap::new(), outs: HashMap::new(), staged: HashMap::new(), shows: vec![], aria: false,
    }));
    if let Some(b) = swap::outbox() {
        let _ = fs::remove_dir_all(b); // left from last time
    }
    if q.lock().unwrap().settings["nearby"] == true {
        let q = q.clone();
        thread::spawn(move || swap::turn(&q, true));
    }

    if q.lock().unwrap().settings["aria2"].is_string() {
        let _ = crate::aria::turn(&q, true);
    }

    if q.lock().unwrap().settings["clipboard"] == true {
        // If it does not work today it may tomorrow, so the setting stays.
        let _ = crate::clip::turn(&q, true);
    }
    {
        let mut g = q.lock().unwrap();
        let on: Vec<u64> = g.items.iter().filter(|i| i["giving"] == true).filter_map(|i| i["id"].as_u64()).collect();
        on.into_iter().for_each(|id| crate::give::start(&q, &mut g, id));
    }

    let q2 = q.clone();
    thread::spawn(move || crate::follow::run(q2));
    let q2 = q.clone();
    thread::spawn(move || {
        loop {
            schedule(&q2);
            thread::sleep(Duration::from_millis(150));
        }
    });
    let q3 = q.clone();
    let _ = ctrlc::set_handler(move || quit(&q3));

    let url = format!("http://127.0.0.1:{port}/#{token}");
    println!("{url}");
    if let Some(l) = link {
        q.lock().unwrap().add(&l);
    }
    if !quiet {
        window(&url);
    }
    crate::tray::begin(&q, &url);
    let listen = move || {
        for c in listener.incoming().flatten() {
            let (q, token) = (q.clone(), token.clone());
            thread::spawn(move || serve(&q, c, &[format!("127.0.0.1:{port}"), format!("localhost:{port}")], &token, false));
        }
    };
    #[cfg(target_os = "macos")]
    {
        let t = thread::spawn(listen);
        crate::tray::stay();
        let _ = t.join();
    }
    #[cfg(not(target_os = "macos"))]
    listen();
    Ok(())
}

pub fn quit(q: &Shared) {
    // Children pause when their stdin closes with us; give them a moment to save.
    let mut q = q.lock().unwrap();
    q.save();
    let mut all: Vec<Child> = q.running.drain().map(|c| c.1).collect();
    all.extend(q.giving.drain().map(|c| c.1));
    crate::clip::stop();
    crate::tray::stop();
    all.iter_mut().for_each(|c| drop(c.stdin.take()));
    all.iter_mut().for_each(|c| drop(c.wait()));
    std::process::exit(0);
}

/// One of our texts in the language the page is read in.
pub fn word(settings: &Value, text: &str) -> String {
    static ALL: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let all = ALL.get_or_init(|| serde_json::from_str(WORDS).unwrap_or_default());
    let n = all["en"].as_array().and_then(|e| e.iter().position(|w| w == text));
    n.and_then(|n| all[settings["lang"].as_str().unwrap_or("en")][n].as_str()).unwrap_or(text).into()
}

/// Kinds of link the app takes. Local files are left out on purpose.
pub fn fits(u: &str) -> bool {
    u.starts_with("https://") || u.starts_with("http://") || crate::torrent::is_magnet(u) || crate::ftp::is_ftp(u)
}

/// Calls the app if it is running.
pub fn running(method: &str, path: &str, body: &Value) -> Option<Result<Value, String>> {
    let v: Value = serde_json::from_str(&fs::read_to_string(data_dir()?.join("app.json")).ok()?).ok()?;
    match call(v["port"].as_u64()? as u16, v["token"].as_str()?, method, path, &body.to_string())? {
        Ok(r) => serde_json::from_str(&r).ok().map(Ok),
        Err(e) => Some(Err(e)),
    }
}

/// Calls the running app, starting it first if needed.
pub fn ask(method: &str, path: &str, body: &Value, window: bool) -> Option<Result<Value, String>> {
    let once = || running(method, path, body);
    if let Some(v) = once() {
        return Some(v);
    }
    let mut c = Command::new(std::env::current_exe().ok()?);
    c.args(if window { &["app"][..] } else { &["app", "--no-open"] }).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // The browser ends its helper's whole group; the app must outlive it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    c.spawn().ok()?;
    (0..50).find_map(|_| {
        thread::sleep(Duration::from_millis(100));
        once()
    })
}

fn schedule(q: &Shared) {
    let mut g = q.lock().unwrap();
    let limit = g.settings["at_once"].as_u64().unwrap_or(3) as usize;
    let (quality, subs) = (g.settings["quality"].as_u64().unwrap_or(0), g.settings["subs"] == true);
    let (open, both, sheets) = (!g.asleep(), g.settings.clone(), g.folder().join("torrents"));
    loop {
        // Whoever is waiting to watch something does not stand in line.
        let full = g.running.len() >= limit;
        let (active, minute) = (g.active(), g.minute());
        let next = |i: &Value| i["state"] == "waiting" && if full { i["play"] == true } else { i["play"] == true || crate::rules::may(&both, i["url"].as_str().unwrap_or(""), &active, open, i["now"] == true, minute) };
        let Some(n) = g.items.iter().position(|i| next(i) && i["play"] == true).or_else(|| g.items.iter().position(next)) else { return };
        let i = &mut g.items[n];
        i["play"] = Value::Null;
        let rule = crate::rules::find(&both, i["url"].as_str().unwrap_or("")).cloned().unwrap_or_default();
        let id = i["id"].as_u64().unwrap_or(0);
        let me = std::env::current_exe();
        let child = me.and_then(|me| {
            let mut c = Command::new(me);
            c.args(["--json", "--child", "-d", i["dir"].as_str().unwrap_or(".")]);
            if i["site"] == true {
                c.arg("--site");
            }
            if i["audio"] == true {
                c.arg("--audio");
            }
            let quality = i["quality"].as_u64().or(rule["quality"].as_u64()).unwrap_or(quality);
            if quality > 0 {
                c.args(["--quality", &quality.to_string()]);
            }
            if let Some(n) = rule["connections"].as_u64() {
                c.args(["-c", &n.to_string()]);
            }
            for k in ["sort", "unpack"] {
                if both[k] == true { c.arg(format!("--{k}")); }
            }
            if subs {
                c.arg("--subs");
            }
            if crate::give::rule(both["share"].as_str().unwrap_or("")).is_some() {
                c.arg("--keep-torrent").arg(sheets.join(format!("{id}.torrent")));
            }
            if let Some(w) = i["only"].as_str() {
                c.args(["--only", w]);
            }
            if let Some(old) = i["replaces"].as_str() {
                c.args(["--replaces", old]);
            }
            // A name for the whole ZIP does not fit what is in it.
            let part = i["only"].is_string() && crate::inside::could(i);
            if let Some(n) = i["out"].as_str().filter(|_| !part && i["url"].as_str().is_some_and(|u| u.starts_with("http"))) {
                // Chosen once, so that a resumed download keeps its place.
                let p = i["at"].as_str().map_or_else(|| crate::deliver::free_name(Path::new(i["dir"].as_str().unwrap_or(".")), n), PathBuf::from);
                c.arg("-o").arg(&p);
                i["at"] = p.to_string_lossy().into();
            }
            // Logins go through the environment: arguments are visible to every user.
            if i["headers"].is_object() {
                c.env("SUPERFETCHER_HEADERS", i["headers"].to_string());
            }
            if let Some(b) = i["login"].as_str().or(rule["login"].as_str()) {
                c.env("SUPERFETCHER_LOGIN", b);
            }
            c.args(["--", i["url"].as_str().unwrap_or("")])
                .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
        });
        match child {
            Err(e) => {
                i["state"] = "failed".into();
                i["error"] = e.to_string().into();
            }
            Ok(mut c) => {
                i["state"] = "active".into();
                i["error"] = Value::Null;
                let out = c.stdout.take().unwrap();
                g.running.insert(id, c);
                g.shows.iter().filter(|s| s.id == id).for_each(|s| s.again());
                g.share_limit();
                let q = q.clone();
                thread::spawn(move || follow(&q, id, out));
            }
        }
        g.save();
    }
}

/// Everything is through and the computer may rest. A minute to say no, or to add something.
fn rest(q: &Shared) {
    let how = q.lock().unwrap().settings["after"].as_str().unwrap_or("").to_string();
    notify(if how == "off" { "Shutting down in a minute" } else { "Going to sleep in a minute" }, "All downloads are finished. Turn it off in Settings to stay on.");
    for _ in 0..60 {
        thread::sleep(Duration::from_secs(1));
        let g = q.lock().unwrap();
        if g.settings["after"] != how.as_str() || g.items.iter().any(|i| ["active", "waiting"].contains(&i["state"].as_str().unwrap_or(""))) {
            return;
        }
    }
    let mut g = q.lock().unwrap();
    g.settings["after"] = "".into(); // once, not every day from now on
    g.save();
    drop(g);
    crate::extras::rest(&how);
}

/// Copies one child's events into its item until it ends.
fn follow(q: &Shared, id: u64, out: impl Read) {
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let mut g = q.lock().unwrap();
        if v["event"] == "have" || v["event"] == "pieces" {
            g.shows.iter().filter(|s| s.id == id).for_each(|s| s.hear(&v));
            continue;
        }
        let Some(i) = g.item(id) else { continue };
        let kind = v["event"].as_str().unwrap_or("").to_string();
        for k in ["name", "done", "total", "bytes_per_second", "seconds_left", "connections", "network_bytes", "reused_bytes",
            "seconds", "path", "size", "sha256", "verified_against", "note", "files", "folder", "page", "stage", "ready", "gave"] {
            if !v[k].is_null() {
                i[k] = v[k].clone();
            }
        }
        if kind == "text" {
            // Somebody shared words by link, not a file.
            let t = v["text"].as_str().unwrap_or("").to_string();
            i["name"] = t.trim().lines().next().unwrap_or("").chars().take(120).collect::<String>().into();
            (i["text"], i["from"], i["state"], i["finished"]) = (t.into(), v["from"].clone(), "done".into(), now().into());
        } else if kind == "done" {
            i["state"] = "done".into();
            i["done"] = v["size"].clone();
            i["total"] = v["size"].clone();
            i["finished"] = now().into();
            let mut sum = g.settings["sum"].take();
            for (k, n) in [("files", 1), ("bytes", v["size"].as_u64().unwrap_or(0)), ("saved", v["reused_bytes"].as_u64().unwrap_or(0))] {
                sum[k] = (sum[k].as_u64().unwrap_or(0) + n).into();
            }
            g.settings["sum"] = sum;
            let Some(i) = g.item(id) else { continue };
            i["headers"] = Value::Null; // do not keep logins longer than needed
            if let Some(n) = v["path"].as_str().and_then(|p| Path::new(p).file_name()).and_then(|n| n.to_str()) {
                i["name"] = n.into();
            }
            let i = i.clone();
            g.shows.iter().filter(|s| s.id == id).for_each(|s| s.done(&i));
        } else if kind == "error" && v["code"] != PAUSED {
            i["state"] = "failed".into();
            i["error"] = v["message"].clone();
            g.shows.iter().filter(|s| s.id == id).for_each(|s| s.fail());
        }
    }
    let child = q.lock().unwrap().running.remove(&id);
    if let Some(mut c) = child {
        let _ = c.wait();
    }
    let mut g = q.lock().unwrap();
    g.share_limit();
    if let Some(i) = g.item(id)
        && i["state"] == "active"
    {
        i["state"] = "failed".into();
        i["error"] = "The download stopped unexpectedly".into();
    }
    // Paused only to go on with other files.
    if let Some(i) = g.item(id)
        && i["again"].take() == true && i["state"] == "paused"
    {
        i["state"] = "waiting".into();
    }
    crate::give::start(q, &mut g, id);
    // Say so once everything is through, not for every file of a batch.
    if !g.items.iter().any(|i| ["active", "waiting"].contains(&i["state"].as_str().unwrap_or(""))) {
        if g.settings["after"] != "" {
            let q = q.clone();
            thread::spawn(move || rest(&q));
        }
        let state = g.item(id).map(|i| (i["state"].clone(), i["name"].as_str().unwrap_or("").to_string()));
        match state {
            Some((s, name)) if s == "done" => notify("Finished", &name),
            Some((s, name)) if s == "failed" => notify("Needs you", &name),
            _ => {}
        }
    }
    g.save();
}

pub fn key() -> Res<String> {
    let mut seed = [0u8; 24];
    random(&mut seed)?;
    Ok(hex(&seed))
}

/// Opens a second door for phones on the same network, with its own key.
/// Through it one can add, pause and collect downloads, and nothing else.
fn allow_phones(q: &Shared) -> Res<()> {
    // Which address does this computer use on the network? Nothing is sent.
    let s = std::net::UdpSocket::bind("0.0.0.0:0")?;
    let ip = match s.connect("192.0.2.1:9").and_then(|_| s.local_addr()) {
        Ok(a) => a.ip(),
        // A network without internet, such as a hotspot on a train, is good enough.
        Err(_) => crate::nearby::addresses().into_iter().find(|a| a.is_private()).ok_or(Fail { code: NETWORK, msg: "Not connected to a network".into() })?.into(),
    };
    let l = TcpListener::bind((ip, 0))?;
    let at = l.local_addr()?.to_string();
    let token = key()?;
    q.lock().unwrap().phone = Some((at.clone(), token.clone()));
    let q = q.clone();
    l.set_nonblocking(true)?;
    thread::spawn(move || {
        while q.lock().unwrap().phone.as_ref().is_some_and(|p| p.1 == token) {
            match l.accept() {
                Ok((c, _)) => {
                    let _ = c.set_nonblocking(false);
                    let (q, at, token) = (q.clone(), at.clone(), token.clone());
                    thread::spawn(move || serve(&q, c, &[at], &token, true));
                }
                Err(_) => thread::sleep(Duration::from_millis(60)),
            }
        }
    });
    Ok(())
}

/// A QR code as the outline of its dark squares.
fn qr(text: &str) -> Value {
    let Ok(c) = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Low) else { return Value::Null };
    let n = c.size();
    let d: String = (0..n).flat_map(|y| (0..n).map(move |x| (x, y))).filter(|&(x, y)| c.get_module(x, y)).map(|(x, y)| format!("M{x} {y}h1v1h-1z")).collect();
    json!({"size": n, "path": d})
}

/// Sends a finished file, from where a broken transfer stopped if asked.
fn send_file(c: &TcpStream, path: &Path, range: Option<u64>) -> Option<()> {
    let mut f = fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    let from = range.filter(|r| *r < size).unwrap_or(0);
    std::io::Seek::seek(&mut f, std::io::SeekFrom::Start(from)).ok()?;
    let name = path.file_name()?.to_string_lossy();
    let name: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let part = if range.is_some() { format!("206 Partial Content\r\nContent-Range: bytes {from}-{}/{size}", size.max(1) - 1) } else { "200 OK".into() };
    let mut w = c;
    write!(w, "HTTP/1.1 {part}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nContent-Disposition: attachment; filename*=UTF-8''{name}\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n", size - from).ok()?;
    let _ = c.set_write_timeout(Some(Duration::from_secs(60)));
    std::io::copy(&mut f, &mut w).ok().map(|_| ())
}

fn serve(q: &Shared, c: TcpStream, hosts: &[String], token: &str, phone: bool) -> Option<()> {
    let _ = c.set_read_timeout(Some(Duration::from_secs(10)));
    let (mut r, mut line) = (BufReader::new(&c).take(64 << 10), String::new());
    r.read_line(&mut line).ok()?;
    let mut w = line.split(' ');
    let (method, path) = (w.next()?.to_string(), w.next()?.to_string());
    let (mut len, mut host, mut auth, mut range, mut wide) = (0usize, String::new(), false, None, None);
    loop {
        line.clear();
        if r.read_line(&mut line).ok()? <= 2 {
            break;
        }
        let Some((k, v)) = line.split_once(':') else { continue };
        match (k.to_ascii_lowercase().as_str(), v.trim()) {
            ("content-length", v) => len = v.parse().ok()?,
            ("host", v) => host = v.into(),
            ("range", v) => {
                range = v.strip_prefix("bytes=").and_then(|r| r.split('-').next()?.parse().ok());
                wide = Some(v.to_string());
            }
            ("x-token", v) => auth = same(v, token),
            _ => {}
        }
    }
    let send_bytes = |code: &str, kind: &str, body: &[u8]| {
        let head = format!(
            "HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\
             X-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\n\
             Content-Security-Policy: default-src 'none'; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; media-src 'self' blob:; font-src 'self'\r\n\r\n",
            body.len()
        );
        (&c).write_all(head.as_bytes()).and_then(|_| (&c).write_all(body)).ok()
    };
    let send = |code: &str, kind: &str, body: &str| send_bytes(code, &format!("{kind}; charset=utf-8"), body.as_bytes());
    // Files come in here. They are not kept in memory, and not limited.
    if method == "POST" && auth && hosts.contains(&host) && (path.starts_with("/api/stage?") && !phone || path.starts_with("/api/put?")) {
        let get = |k: &str| path.split(['?', '&']).find_map(|p| p.strip_prefix(k)?.strip_prefix('=')).map(percent_decode).unwrap_or_default();
        r.set_limit(len as u64);
        let _ = c.set_read_timeout(Some(Duration::from_secs(60)));
        let ok = if phone || path.starts_with("/api/put?") { swap::put(q, &get("name"), &mut r, len as u64) } else { swap::stage(q, &get("key"), get("n").parse().ok()?, &mut r, len as u64) };
        return match ok {
            Some(()) => send("200 OK", "application/json", "{}"),
            None => send("500 Error", "text/plain", "Not all of the file arrived"),
        };
    }
    if len > 1 << 20 {
        return send("413 Too Large", "text/plain", "");
    }
    // Read it all before answering anything: closing early resets the connection.
    let mut body = vec![0; len];
    r.set_limit(len as u64);
    r.read_exact(&mut body).ok()?;
    // A web page elsewhere can point its own name at 127.0.0.1; the Host header gives that away.
    if !hosts.contains(&host) {
        return send("403 Forbidden", "text/plain", "Wrong host");
    }
    match (method.as_str(), path.as_str()) {
        ("GET", "/") => return send("200 OK", "text/html", PAGE),
        ("GET", "/tokens.css") => return send("200 OK", "text/css", TOKENS),
        ("GET", "/themes.json") => return send("200 OK", "application/json", THEMES),
        ("GET", "/words.json") => return send("200 OK", "application/json", WORDS),
        ("GET", "/icon.svg") => return send("200 OK", "image/svg+xml", ICON),
        ("GET", "/inter.woff2") => return send_bytes("200 OK", "font/woff2", FONT),
        // The address itself is the key, so that a phone's own download manager can fetch it.
        ("GET", p) if p.starts_with("/file/") => {
            let path = q.lock().unwrap().tickets.iter().find(|t| same(&t.0, &p[6..])).map(|t| t.1.clone());
            return match path {
                Some(p) => send_file(&c, &p, range),
                None => send("404 Not Found", "text/plain", "This link was for one download. Tap Save again"),
            };
        }
        ("GET" | "HEAD", p) if p.starts_with("/play/") => {
            let show = crate::play::find(&q.lock().unwrap(), p);
            return match show {
                Some(s) => s.serve(q, &c, method == "HEAD", wide.as_deref(), p.ends_with("?pieces")),
                None => send("404 Not Found", "text/plain", "Press play again"),
            };
        }
        _ if !auth => return send("401 Unauthorized", "text/plain", "Open the address that superfetcher printed"),
        _ => {}
    }
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if phone {
        let action = body["action"].as_str().unwrap_or("");
        let fine = match path.as_str() {
            "/api/state" | "/api/add" | "/api/save" | "/api/text" => true,
            "/api/look" => body["login"].is_null(),
            "/api/play" => body["outside"] != true,
            "/api/race" => method == "GET", // a phone may watch
            "/api/act" => ["pause", "resume"].contains(&action),
            _ => false,
        };
        if !fine {
            return send("403 Forbidden", "text/plain", "Only on the computer");
        }
    }
    match (method.as_str(), path.as_str()) {
        ("GET", "/api/state") => {
            let mut g = q.lock().unwrap();
            g.shows.retain(|s| !s.stale());
            let near = if phone { Value::Null } else { swap::view(&mut g) };
            let shown: Vec<Value> = g.items.iter().map(|i| {
                let mut i = i.clone();
                i.as_object_mut().map(|o| o.remove("headers"));
                i
            }).collect();
            let door = g.phone.as_ref().filter(|_| !phone).map(|p| format!("http://{}/#{}", p.0, p.1));
            let mut settings = g.settings.clone();
            settings["follow"] = if phone { Value::Null } else { crate::follow::shown(&g.settings) };
            if phone {
                settings.as_object_mut().map(|o| (o.remove("aria2"), o.remove("known"), o.remove("rules")));
            }
            let v = json!({"items": shown, "phone": phone, "door": door, "qr": door.as_deref().map(qr), "settings": settings, "asleep": g.asleep(), "nearby": near, "ready": crate::tools::getting(), "version": env!("CARGO_PKG_VERSION")});
            drop(g);
            send("200 OK", "application/json", &v.to_string())
        }
        ("GET", "/api/race") => send("200 OK", "application/json", &crate::race::state().to_string()),
        ("POST", "/api/race") => {
            let busy = { let g = q.lock().unwrap(); !g.running.is_empty() || !g.giving.is_empty() };
            if body["on"] != true {
                crate::race::stop();
            } else if busy {
                return send("400 Bad Request", "text/plain", "Your downloads would slow the race. Pause them first");
            } else if let Err(f) = crate::race::start(body["rounds"].as_u64().unwrap_or(1)) {
                return send("400 Bad Request", "text/plain", &f.msg);
            }
            send("200 OK", "application/json", "{}")
        }
        ("POST", "/api/add") => {
            let mut g = q.lock().unwrap();
            let (mut n, mut id) = (0, None);
            for u in body["urls"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                for u in crate::batch(u).iter().filter(|u| fits(u)) {
                    id = Some(g.add(u));
                    n += 1;
                }
            }
            for i in body["items"].as_array().into_iter().flatten() {
                let Some(u) = i["url"].as_str().filter(|u| fits(u)) else { continue };
                let many = crate::batch(u);
                if many.len() > 1 {
                    many.iter().for_each(|u| { g.add(u); });
                    n += many.len();
                    continue;
                }
                id = Some(g.add(u));
                if let Some(x) = g.items.iter_mut().rfind(|x| x["url"] == u) {
                    x["headers"] = i["headers"].clone();
                    x["audio"] = i["audio"].clone();
                    x["site"] = i["site"].clone();
                    x["quality"] = i["quality"].as_u64().filter(|q| *q < 10_000).into();
                    x["out"] = i["out"].as_str().map(crate::net::clean_name).into();
                    x["login"] = i["login"].as_str().filter(|_| !phone).into();
                    x["only"] = i["only"].as_str().filter(|_| crate::inside::could(x)).into();
                    if let Some(n) = i["name"].as_str().filter(|n| !n.is_empty()) {
                        x["name"] = crate::net::clean_name(n).into();
                    }
                }
                n += 1;
            }
            g.save();
            send("200 OK", "application/json", &json!({"added": n, "id": id}).to_string())
        }
        ("POST", "/api/save") => {
            let mut g = q.lock().unwrap();
            let path = g.items.iter().find(|i| i["id"] == body["id"] && i["state"] == "done").and_then(|i| i["path"].as_str().map(PathBuf::from));
            let Some(path) = path.filter(|p| p.is_file()) else {
                return send("400 Bad Request", "text/plain", "Only single finished files can be saved to a phone");
            };
            let Ok(k) = key() else { return send("500 Error", "text/plain", "") };
            if g.tickets.len() > 20 {
                g.tickets.remove(0);
            }
            g.tickets.push((k.clone(), path));
            send("200 OK", "application/json", &json!({"at": format!("/file/{k}")}).to_string())
        }
        ("POST", "/api/look") => match crate::site::offer(body["url"].as_str().unwrap_or(""), body["login"].as_str()) {
            Ok(v) => send("200 OK", "application/json", &v.to_string()),
            Err(f) => send("400 Bad Request", "text/plain", &f.msg),
        },
        ("POST", "/api/play") => match crate::play::start(q, body["id"].as_u64().unwrap_or(0), body["file"].as_u64()) {
            Ok(mut v) => {
                v["address"] = format!("http://{host}{}", v["at"].as_str().unwrap_or("")).into();
                if body["outside"] == true {
                    match crate::play::outside(v["address"].as_str().unwrap_or("")) {
                        Some(p) => v["player"] = p.into(),
                        None => return send("400 Bad Request", "text/plain", "No player found on this computer. Install mpv or VLC"),
                    }
                }
                send("200 OK", "application/json", &v.to_string())
            }
            Err(f) => send("400 Bad Request", "text/plain", &f.msg),
        },
        ("POST", "/api/phone") => {
            if body["on"] != true {
                let mut g = q.lock().unwrap();
                g.phone = None;
                g.tickets.clear();
            } else if q.lock().unwrap().phone.is_none()
                && let Err(f) = allow_phones(q)
            {
                return send("400 Bad Request", "text/plain", &f.msg);
            }
            send("200 OK", "application/json", "{}")
        }
        ("POST", "/api/nearby") => match swap::turn(q, body["on"] == true) {
            Ok(()) => send("200 OK", "application/json", "{}"),
            Err(f) => send("400 Bad Request", "text/plain", &f.msg),
        },
        ("POST", "/api/follow") => {
            let url = body["url"].as_str().unwrap_or("");
            if body["on"] == false {
                return if crate::follow::stop(q, url) { send("200 OK", "application/json", "{}") } else { send("400 Bad Request", "text/plain", "That is not followed") };
            }
            match crate::follow::start(q, url, body["only"].as_str(), body["audio"] == true) {
                Ok(n) => send("200 OK", "application/json", &json!({"there": n}).to_string()),
                Err(f) => send("400 Bad Request", "text/plain", &f.msg),
            }
        }
        ("POST", "/api/aria2") => match crate::aria::turn(q, body["on"] == true) {
            Ok(()) => send("200 OK", "application/json", "{}"),
            Err(f) => send("400 Bad Request", "text/plain", &f.msg),
        },
        ("POST", "/api/clipboard") => match crate::clip::turn(q, body["on"] == true) {
            Ok(()) => send("200 OK", "application/json", "{}"),
            Err(f) => send("400 Bad Request", "text/plain", &f.msg),
        },
        ("POST", "/api/tray") => match crate::tray::turn(q, body["on"] == true) {
            Ok(()) => send("200 OK", "application/json", "{}"),
            Err(f) => send("400 Bad Request", "text/plain", &f.msg),
        },
        ("POST", "/api/answer") => {
            swap::answer(&mut q.lock().unwrap(), body["id"].as_u64().unwrap_or(0), body["yes"] == true, body["always"] == true);
            send("200 OK", "application/json", "{}")
        }
        ("POST", "/api/text") => match body["text"].as_str().filter(|t| !t.trim().is_empty() && t.len() <= crate::nearby::TEXT) {
            Some(t) => {
                swap::note(&mut q.lock().unwrap(), t, json!({"from": "your phone"}));
                send("200 OK", "application/json", "{}")
            }
            None => send("400 Bad Request", "text/plain", "That text is too long. Send it as a file"),
        },
        ("POST", "/api/send") => match swap::send(q, &body) {
            Ok(v) => send("200 OK", "application/json", &v.to_string()),
            Err(f) => send("400 Bad Request", "text/plain", &f.msg),
        },
        ("POST", "/api/rule") => {
            let mut g = q.lock().unwrap();
            if let Err(f) = crate::rules::change(&mut g.settings, body["at"].as_str().unwrap_or(""), body["key"].as_str(), body["value"].as_str().unwrap_or("")) {
                return send("400 Bad Request", "text/plain", &f.msg);
            }
            if let Some(z) = body["zone"].as_i64().filter(|z| z.abs() <= 14 * 60) {
                g.settings["zone"] = z.into();
            }
            g.share_limit();
            g.save();
            send("200 OK", "application/json", "{}")
        }
        ("POST", "/api/settings") => {
            let mut g = q.lock().unwrap();
            if let Some(n) = body["at_once"].as_u64().filter(|n| (1..=10).contains(n)) {
                g.settings["at_once"] = n.into();
            }
            if let Some(n) = body["limit"].as_u64() {
                g.settings["limit"] = n.into();
                g.share_limit();
            }
            if let Some(n) = body["quality"].as_u64().filter(|n| *n < 10_000) {
                g.settings["quality"] = n.into();
            }
            let name = body["name"].as_str().map(|n| n.trim().chars().take(40).collect::<String>()).filter(|n| !n.is_empty());
            if let Some(n) = &name {
                g.settings["name"] = n.as_str().into();
            }
            if let Some(l) = body["lang"].as_str().filter(|l| l.len() < 10) {
                g.settings["lang"] = l.into();
            }
            if let Some(a) = body["after"].as_str().filter(|a| ["", "sleep", "off"].contains(a)) {
                g.settings["after"] = a.into();
            }
            for k in ["subs", "night", "sort", "unpack"] {
                if body[k].is_boolean() {
                    g.settings[k] = body[k].clone();
                }
            }
            if let Some((a, b)) = body["hours"].as_str().and_then(hours) {
                g.settings["hours"] = format!("{:02}:{:02}-{:02}:{:02}", a / 60, a % 60, b / 60, b % 60).into();
            }
            if let Some(d) = body["days"].as_str().and_then(days) {
                g.settings["days"] = d.into();
            }
            if let Some(s) = body["share"].as_str().filter(|s| *s == "off" || crate::give::rule(s).is_some()) {
                g.settings["share"] = s.trim().to_lowercase().into();
                if s == "off" {
                    let all: Vec<u64> = g.giving.keys().copied().collect();
                    all.into_iter().for_each(|id| crate::give::stop(&mut g, id));
                }
            }
            if let Some(z) = body["zone"].as_i64().filter(|z| z.abs() <= 14 * 60) {
                g.settings["zone"] = z.into();
            }
            if let Some(d) = body["dir"].as_str().map(str::trim).filter(|d| !d.is_empty()) {
                let d = d.strip_prefix('~').map_or(PathBuf::from(d), |r| home().join(r.trim_start_matches('/')));
                if !d.is_absolute() || fs::create_dir_all(&d).is_err() {
                    return send("400 Bad Request", "text/plain", "That folder cannot be used");
                }
                g.settings["dir"] = d.to_string_lossy().into();
            }
            g.save();
            let again = name.is_some() && g.near.is_some();
            drop(g);
            if again && let Err(f) = swap::turn(q, false).and_then(|_| swap::turn(q, true)) {
                return send("400 Bad Request", "text/plain", &f.msg);
            }
            send("200 OK", "application/json", "{}")
        }
        ("POST", "/api/inside") => {
            let i = q.lock().unwrap().item(body["id"].as_u64().unwrap_or(0)).cloned();
            let Some(i) = i.filter(crate::inside::could) else { return send("400 Bad Request", "text/plain", "This is not a ZIP") };
            let headers = i["headers"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
            match crate::inside::look(i["url"].as_str().unwrap_or(""), headers) {
                Ok(files) => send("200 OK", "application/json", &json!({"files": files}).to_string()),
                Err(f) => send("400 Bad Request", "text/plain", &f.msg),
            }
        }
        ("POST", "/api/only") => {
            // 1,2,3 as 1-3: a big ZIP has more files than a command line has room.
            let mut runs: Vec<(u64, u64)> = vec![];
            for n in body["files"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
                match runs.last_mut() { Some(r) if r.1 + 1 == n => r.1 = n, _ => runs.push((n, n)) }
            }
            let which: Vec<String> = runs.iter().map(|(a, b)| if a == b { a.to_string() } else { format!("{a}-{b}") }).collect();
            let (id, which) = (body["id"].as_u64().unwrap_or(0), which.join(","));
            let mut g = q.lock().unwrap();
            if which.is_empty() {
                return send("400 Bad Request", "text/plain", "Keep at least one file, or remove the download");
            }
            let Some(i) = g.item(id) else { return send("404 Not Found", "text/plain", "") };
            if i["state"] == "done" {
                return send("400 Bad Request", "text/plain", "That one is finished already");
            }
            i["only"] = which.clone().into();
            if crate::inside::could(i) {
                // It starts again with these. What is here already stays.
                if i["state"] == "active" {
                    i["again"] = true.into();
                    act(&mut g, Some(id), "pause");
                } else if i["state"] != "waiting" {
                    act(&mut g, Some(id), "resume");
                }
                g.save();
                return send("200 OK", "application/json", "{}");
            }
            if let Some(i) = g.running.get_mut(&id).and_then(|c| c.stdin.as_mut()) {
                let _ = writeln!(i, "only {which}");
            }
            g.save();
            send("200 OK", "application/json", "{}")
        }
        ("POST", "/api/act") => {
            let near = body["id"].as_u64().filter(|id| q.lock().unwrap().item(*id).is_some_and(|i| i["url"] == "" && i["state"] == "failed"));
            if let Some(id) = near.filter(|_| body["action"] == "resume") {
                return match swap::again(q, id) {
                    Ok(()) => send("200 OK", "application/json", "{}"),
                    Err(f) => send("400 Bad Request", "text/plain", &f.msg),
                };
            }
            if body["action"] == "move" {
                let (id, to) = (body["id"].as_u64().unwrap_or(0), body["to"].as_u64());
                line_up(&mut q.lock().unwrap(), id, |line, _| line.iter().position(|x| Some(*x) == to));
                return send("200 OK", "application/json", "{}");
            }
            act(&mut q.lock().unwrap(), body["id"].as_u64(), body["action"].as_str().unwrap_or(""));
            send("200 OK", "application/json", "{}")
        }
        _ => send("404 Not Found", "text/plain", ""),
    }
}

/// Moves a download among those that have not begun. `to` gets their ids in order and its place now.
fn line_up(g: &mut Queue, id: u64, to: impl Fn(&[u64], usize) -> Option<usize>) {
    let line: Vec<usize> = (0..g.items.len()).filter(|n| ["waiting", "paused"].contains(&g.items[*n]["state"].as_str().unwrap_or("")) && g.items[*n]["url"] != "").collect();
    let ids: Vec<u64> = line.iter().map(|n| g.items[*n]["id"].as_u64().unwrap_or(0)).collect();
    let Some(at) = ids.iter().position(|x| *x == id) else { return };
    let Some(to) = to(&ids, at).filter(|n| *n < line.len()) else { return };
    let i = g.items.remove(line[at]);
    g.items.insert(line[to], i);
    g.save();
}

pub fn act(g: &mut Queue, id: Option<u64>, action: &str) {
    if action == "clear" {
        // The list only; files stay. So does what is being shared, or nobody would see that it is.
        g.items.retain(|i| i["state"] != "done" || i["giving"] == true);
        return g.save();
    }
    let Some(id) = id else { return };
    let Some(state) = g.item(id).and_then(|i| i["state"].as_str().map(String::from)) else { return };
    let hush = |g: &mut Queue| {
        if let Some(c) = g.running.get_mut(&id) {
            drop(c.stdin.take());
        }
    };
    if g.item(id).is_some_and(|i| i["url"] == "") {
        match action {
            "pause" => { g.moving.get(&id).inspect(|t| t.stop.store(true, SeqCst)); }
            "remove" => swap::drop_it(g, id),
            _ => {}
        }
    }
    match (action, state.as_str()) {
        ("pause" | "resume", _) if g.item(id).is_some_and(|i| i["url"] == "") => {}
        ("pause", "active" | "waiting") => {
            g.item(id).unwrap()["state"] = "paused".into();
            hush(g);
        }
        ("pause", "paused") => g.item(id).unwrap()["again"] = Value::Null,
        // Not until the paused run has let go, or its end would be taken for this one's.
        ("resume", "paused") if g.running.contains_key(&id) => g.item(id).unwrap()["again"] = true.into(),
        ("resume", "paused" | "failed") if !g.running.contains_key(&id) => g.item(id).unwrap()["state"] = "waiting".into(),
        ("resume", "waiting") => g.item(id).unwrap()["now"] = true.into(),
        ("pause", "done") => crate::give::stop(g, id),
        ("first", _) => return line_up(g, id, |_, _| Some(0)),
        ("last", _) => return line_up(g, id, |l, _| l.len().checked_sub(1)),
        ("up", _) => return line_up(g, id, |_, at| at.checked_sub(1)),
        ("down", _) => return line_up(g, id, |_, at| Some(at + 1)),
        ("remove", _) => {
            hush(g);
            crate::give::stop(g, id);
            g.shows.iter().filter(|s| s.id == id).for_each(|s| s.end());
            g.shows.retain(|s| s.id != id);
            g.items.retain(|i| i["id"] != id);
        }
        ("open" | "folder", "done") => {
            let path = g.item(id).and_then(|i| i["path"].as_str().map(PathBuf::from));
            if let Some(p) = path.filter(|p| p.exists()) {
                let p = if action == "folder" { p.parent().map(Path::to_path_buf).unwrap_or(p) } else { p };
                open(&p.to_string_lossy());
            }
        }
        _ => {}
    }
    g.save();
}

pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |x, (a, b)| x | (a ^ b)) == 0
}

fn random(buf: &mut [u8]) -> Res<()> {
    aws_lc_rs::rand::fill(buf).or_else(|_| fail(DISK, "This computer gives no random numbers"))
}

pub fn notify(title: &str, text: &str) {
    if std::env::var_os("SUPERFETCHER_SILENT").is_some() {
        return;
    }
    let c = if cfg!(target_os = "macos") {
        // Passed as arguments, never pasted into the script: file names come from strangers.
        Command::new("osascript").args(["-e", "on run a", "-e", "display notification (item 2 of a) with title (item 1 of a)", "-e", "end run", title, text])
            .stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    } else if cfg!(target_os = "linux") {
        Command::new("notify-send").args(["-a", "Superfetcher", "-i", "superfetcher", "--", title, text]).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    } else {
        #[cfg(windows)]
        crate::tray::tell(title, text);
        return;
    };
    if let Ok(mut c) = c {
        thread::spawn(move || c.wait());
    }
}

/// Its own window where a Chrome-family browser is installed, otherwise a normal tab.
pub fn window(url: &str) {
    let names: &[&str] = if cfg!(windows) {
        &["C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe", "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe"]
    } else if cfg!(target_os = "macos") {
        &["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser", "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"]
    } else {
        &["chromium", "google-chrome-stable", "google-chrome", "brave", "brave-browser", "microsoft-edge-stable", "vivaldi-stable", "helium-browser", "chromium-browser"]
    };
    for n in names {
        let mut c = Command::new(n);
        c.arg(format!("--app={url}")).args(["--class=superfetcher", "--window-size=860,760"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Ok(mut c) = c.spawn() {
            thread::spawn(move || c.wait());
            return;
        }
    }
    open(url);
}

pub fn open(what: &str) {
    let mut c = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        Command::new("explorer")
    } else {
        Command::new("xdg-open")
    };
    let c = c.arg(what).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    if let Ok(mut c) = c {
        thread::spawn(move || c.wait());
    }
}

fn call(port: u16, token: &str, method: &str, path: &str, body: &str) -> Option<Result<String, String>> {
    let mut c = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(1)).ok()?;
    c.set_read_timeout(Some(Duration::from_secs(12))).ok()?;
    write!(c, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Token: {token}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).ok()?;
    let mut s = String::new();
    c.read_to_string(&mut s).ok()?;
    let text = s.split_once("\r\n\r\n")?.1.to_string();
    match s.split(' ').nth(1)? {
        "200" => Some(Ok(text)),
        "401" => None, // another program has our old port
        _ => Some(Err(text)),
    }
}

/// "23:00-07:30" in minutes of the day.
pub fn hours(s: &str) -> Option<(i64, i64)> {
    let one = |t: &str| {
        let (h, m) = t.trim().split_once(':').unwrap_or((t.trim(), "0"));
        Some((h.parse::<i64>().ok().filter(|h| (0..24).contains(h))?, m.parse::<i64>().ok().filter(|m| (0..60).contains(m))?)).map(|(h, m)| h * 60 + m)
    };
    let (a, b) = s.split_once('-')?;
    Some((one(a)?, one(b)?)).filter(|(a, b)| a != b)
}
/// Monday is 1.
pub const ALL: &str = "1234567";
/// "mon-fri", "sat,sun" or "67" as the numbers of the days.
pub fn days(s: &str) -> Option<String> {
    let s = s.trim().to_lowercase();
    if !s.is_empty() && s.bytes().all(|c| (b'1'..=b'7').contains(&c)) {
        return Some(ALL.chars().filter(|c| s.contains(*c)).collect());
    }
    let one = |t: &str| ["mon", "tue", "wed", "thu", "fri", "sat", "sun"].iter().position(|d| t.trim().starts_with(d));
    let mut on = [false; 7];
    for part in s.split(',') {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (mut a, b) = (one(a)?, one(b)?);
        on[b] = true;
        while a != b { on[a] = true; a = (a + 1) % 7 } // fri-mon goes over the weekend
    }
    Some(ALL.chars().zip(on).filter(|d| d.1).map(|d| d.0).collect())
}
/// Such hours may go over midnight, and then belong to the day they begin on.
pub fn within((a, b): (i64, i64), days: &str, minute: i64) -> bool {
    let (day, m) = (minute.div_euclid(1440), minute.rem_euclid(1440));
    let on = |day: i64| days.contains(char::from(b'1' + (day + 3).rem_euclid(7) as u8)); // 1 January 1970 was a Thursday
    if a < b { on(day) && (a..b).contains(&m) } else { on(day) && m >= a || on(day - 1) && m < b }
}

#[cfg(test)]
#[test]
fn knows_its_hours() {
    assert_eq!(hours("23:00-07:30"), Some((1380, 450)));
    assert_eq!(hours("1-6"), Some((60, 360)));
    assert!(hours("25-6").is_none() && hours("6-6").is_none() && hours("off").is_none());
    assert!(within((1380, 450), ALL, 0) && within((1380, 450), ALL, 1400) && !within((1380, 450), ALL, 450));
    assert!(within((60, 360), ALL, 60) && !within((60, 360), ALL, 360));
    assert_eq!(["mon-fri", "Sunday, sat", "fri-mon", "31", "tue"].map(|d| days(d).unwrap()), ["12345", "67", "1567", "13", "2"]);
    assert!(days("").is_none() && days("8").is_none() && days("night").is_none());
    let friday = 1440; // 2 January 1970
    assert!(within((60, 360), "5", friday + 60) && !within((60, 360), "4", friday + 60));
    // Thursday's night goes on into Friday morning.
    assert!(within((1380, 450), "4", friday + 10) && !within((1380, 450), "5", friday + 10) && within((1380, 450), "5", friday + 1390));
}
