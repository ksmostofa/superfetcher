//! `superfetcher app`: a download queue with a local web interface.
//!
//! Every download is this same program run with --json, so a crash in one
//! cannot touch the others, and closing a child's stdin asks it to pause.
//! The server listens on this computer only and requires a random token.
use crate::{index::data_dir, util::*};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const PAGE: &str = include_str!("../ui/index.html");
const TOKENS: &str = include_str!("../ui/tokens.css");
const THEMES: &str = include_str!("../ui/themes.json");
const ICON: &str = include_str!("../ui/icon.svg");
/// Inter, latin subset. SIL Open Font License, see ui/inter-license.txt.
const FONT: &[u8] = include_bytes!("../ui/inter.woff2");

struct Queue {
    /// Newest last. Each item is the JSON the page shows.
    items: Vec<Value>,
    running: HashMap<u64, Child>,
    settings: Value,
    next: u64,
    file: PathBuf,
}

type Shared = Arc<Mutex<Queue>>;

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map_or(".".into(), PathBuf::from)
}

/// Only the owner may read these: they hold the token and download history.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let new = path.with_extension("new");
    let mut o = fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&new)?.write_all(text.as_bytes())?;
    fs::rename(new, path)
}

impl Queue {
    fn save(&self) {
        let _ = write_private(&self.file, &json!({"items": self.items, "settings": self.settings, "next": self.next}).to_string());
    }
    fn item(&mut self, id: u64) -> Option<&mut Value> {
        self.items.iter_mut().find(|i| i["id"] == id)
    }
    /// Splits the total speed limit between the downloads that are running.
    fn share_limit(&mut self) {
        let total = self.settings["limit"].as_u64().unwrap_or(0);
        let each = if total == 0 { 0 } else { (total / self.running.len().max(1) as u64).max(1) };
        for c in self.running.values_mut() {
            if let Some(i) = &mut c.stdin {
                let _ = writeln!(i, "limit {each}");
            }
        }
    }
    fn add(&mut self, url: &str) {
        // A new link for a file that stopped partway carries on with it.
        let name = crate::net::url_name(url);
        let stuck = self.items.iter_mut().find(|i| {
            i["state"] == "failed" && i["url"] != url && i["done"].as_u64() > Some(0) && crate::net::url_name(i["url"].as_str().unwrap_or("")) == name
        });
        if let Some(i) = stuck {
            i["replaces"] = i["url"].clone();
            i["url"] = url.into();
            i["state"] = "waiting".into();
            return;
        }
        let id = self.next;
        self.next += 1;
        self.items.push(json!({"id": id, "url": url, "name": if crate::torrent::is_magnet(url) { crate::torrent::magnet_name(url) } else { crate::net::url_name(url) }, "state": "waiting",
            "dir": self.settings["dir"], "added": now()}));
    }
}

pub fn run(args: &[String]) -> Res<()> {
    let quiet = args.iter().any(|a| a == "--no-open");
    let Some(dir) = data_dir() else { return fail(DISK, "No home folder to keep the queue in") };
    fs::create_dir_all(&dir)?;
    let note = dir.join("app.json");

    // Already open? Show that one instead of starting a second queue.
    if let Some(v) = fs::read_to_string(&note).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())
        && let (Some(port), Some(token)) = (v["port"].as_u64(), v["token"].as_str())
        && call(port as u16, token, "GET", "/api/state", "").is_some()
    {
        let url = format!("http://127.0.0.1:{port}/#{token}");
        println!("{url}");
        if !quiet {
            open(&url);
        }
        return Ok(());
    }

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let mut seed = [0u8; 24];
    random(&mut seed)?;
    let token = hex(&seed);
    write_private(&note, &json!({"port": port, "token": token}).to_string())?;

    let file = dir.join("queue.json");
    let saved: Value = fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}));
    let mut items = saved["items"].as_array().cloned().unwrap_or_default();
    for i in &mut items {
        if i["state"] == "active" {
            i["state"] = "waiting".into(); // we were interrupted: carry on
        }
    }
    let downloads = home().join("Downloads");
    let mut settings = json!({"dir": downloads, "at_once": 3, "limit": 0});
    for k in ["dir", "at_once", "limit"] {
        if !saved["settings"][k].is_null() {
            settings[k] = saved["settings"][k].clone();
        }
    }
    let q: Shared = Arc::new(Mutex::new(Queue {
        items, running: HashMap::new(), settings, next: saved["next"].as_u64().unwrap_or(1), file,
    }));

    let q2 = q.clone();
    thread::spawn(move || {
        loop {
            schedule(&q2);
            thread::sleep(Duration::from_millis(150));
        }
    });
    let q3 = q.clone();
    let _ = ctrlc::set_handler(move || {
        // Children pause when their stdin closes with us; give them a moment to save.
        let mut q = q3.lock().unwrap();
        q.save();
        let mut all: Vec<Child> = q.running.drain().map(|c| c.1).collect();
        all.iter_mut().for_each(|c| drop(c.stdin.take()));
        all.iter_mut().for_each(|c| drop(c.wait()));
        std::process::exit(0);
    });

    let url = format!("http://127.0.0.1:{port}/#{token}");
    println!("{url}");
    if !quiet {
        open(&url);
    }
    for c in listener.incoming().flatten() {
        let (q, token) = (q.clone(), token.clone());
        thread::spawn(move || serve(&q, c, port, &token));
    }
    Ok(())
}

/// Calls the running app, starting it first if needed.
pub fn ask(method: &str, path: &str, body: &Value) -> Option<Value> {
    let note = data_dir()?.join("app.json");
    let once = || {
        let v: Value = serde_json::from_str(&fs::read_to_string(&note).ok()?).ok()?;
        let r = call(v["port"].as_u64()? as u16, v["token"].as_str()?, method, path, &body.to_string())?;
        serde_json::from_str(&r).ok()
    };
    if let Some(v) = once() {
        return Some(v);
    }
    let mut c = Command::new(std::env::current_exe().ok()?);
    c.arg("app").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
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
    while g.running.len() < limit {
        let Some(i) = g.items.iter_mut().find(|i| i["state"] == "waiting") else { return };
        let id = i["id"].as_u64().unwrap_or(0);
        let me = std::env::current_exe();
        let child = me.and_then(|me| {
            let mut c = Command::new(me);
            c.args(["--json", "--child", "-d", i["dir"].as_str().unwrap_or(".")]);
            if i["audio"] == true {
                c.arg("--audio");
            }
            if let Some(old) = i["replaces"].as_str() {
                c.args(["--replaces", old]);
            }
            // Logins go through the environment: arguments are visible to every user.
            if i["headers"].is_object() {
                c.env("SUPERFETCHER_HEADERS", i["headers"].to_string());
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
                g.share_limit();
                let q = q.clone();
                thread::spawn(move || follow(&q, id, out));
            }
        }
        g.save();
    }
}

/// Copies one child's events into its item until it ends.
fn follow(q: &Shared, id: u64, out: impl Read) {
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let mut g = q.lock().unwrap();
        let Some(i) = g.item(id) else { continue };
        let kind = v["event"].as_str().unwrap_or("").to_string();
        for k in ["name", "done", "total", "bytes_per_second", "seconds_left", "connections", "network_bytes", "reused_bytes",
            "seconds", "path", "size", "sha256", "verified_against", "note"] {
            if !v[k].is_null() {
                i[k] = v[k].clone();
            }
        }
        if kind == "done" {
            i["state"] = "done".into();
            i["done"] = v["size"].clone();
            i["total"] = v["size"].clone();
            i["finished"] = now().into();
            i["headers"] = Value::Null; // do not keep logins longer than needed
            if let Some(n) = v["path"].as_str().and_then(|p| Path::new(p).file_name()).and_then(|n| n.to_str()) {
                i["name"] = n.into();
            }
        } else if kind == "error" && v["code"] != PAUSED {
            i["state"] = "failed".into();
            i["error"] = v["message"].clone();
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
    g.save();
}

fn serve(q: &Shared, c: TcpStream, port: u16, token: &str) -> Option<()> {
    let _ = c.set_read_timeout(Some(Duration::from_secs(10)));
    let (mut r, mut line) = (BufReader::new(&c).take(64 << 10), String::new());
    r.read_line(&mut line).ok()?;
    let mut w = line.split(' ');
    let (method, path) = (w.next()?.to_string(), w.next()?.to_string());
    let (mut len, mut host, mut auth) = (0usize, String::new(), false);
    loop {
        line.clear();
        if r.read_line(&mut line).ok()? <= 2 {
            break;
        }
        let Some((k, v)) = line.split_once(':') else { continue };
        match (k.to_ascii_lowercase().as_str(), v.trim()) {
            ("content-length", v) => len = v.parse().ok()?,
            ("host", v) => host = v.into(),
            ("x-token", v) => auth = same(v, token),
            _ => {}
        }
    }
    let send_bytes = |code: &str, kind: &str, body: &[u8]| {
        let head = format!(
            "HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\
             X-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\n\
             Content-Security-Policy: default-src 'none'; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; font-src 'self'\r\n\r\n",
            body.len()
        );
        (&c).write_all(head.as_bytes()).and_then(|_| (&c).write_all(body)).ok()
    };
    let send = |code: &str, kind: &str, body: &str| send_bytes(code, &format!("{kind}; charset=utf-8"), body.as_bytes());
    if len > 1 << 20 {
        return send("413 Too Large", "text/plain", "");
    }
    // Read it all before answering anything: closing early resets the connection.
    let mut body = vec![0; len];
    r.set_limit(len as u64);
    r.read_exact(&mut body).ok()?;
    // A web page elsewhere can point its own name at 127.0.0.1; the Host header gives that away.
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return send("403 Forbidden", "text/plain", "Wrong host");
    }
    match (method.as_str(), path.as_str()) {
        ("GET", "/") => return send("200 OK", "text/html", PAGE),
        ("GET", "/tokens.css") => return send("200 OK", "text/css", TOKENS),
        ("GET", "/themes.json") => return send("200 OK", "application/json", THEMES),
        ("GET", "/icon.svg") => return send("200 OK", "image/svg+xml", ICON),
        ("GET", "/inter.woff2") => return send_bytes("200 OK", "font/woff2", FONT),
        _ if !auth => return send("401 Unauthorized", "text/plain", "Open the address that superfetcher printed"),
        _ => {}
    }
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    match (method.as_str(), path.as_str()) {
        ("GET", "/api/state") => {
            let g = q.lock().unwrap();
            let shown: Vec<Value> = g.items.iter().map(|i| {
                let mut i = i.clone();
                i.as_object_mut().map(|o| o.remove("headers"));
                i
            }).collect();
            let v = json!({"items": shown, "settings": g.settings, "version": env!("CARGO_PKG_VERSION")});
            drop(g);
            send("200 OK", "application/json", &v.to_string())
        }
        ("POST", "/api/add") => {
            let mut g = q.lock().unwrap();
            let mut n = 0;
            for u in body["urls"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                if u.starts_with("https://") || u.starts_with("http://") || crate::torrent::is_magnet(u) {
                    g.add(u);
                    n += 1;
                }
            }
            for i in body["items"].as_array().into_iter().flatten() {
                let Some(u) = i["url"].as_str().filter(|u| u.starts_with("https://") || u.starts_with("http://") || crate::torrent::is_magnet(u)) else { continue };
                g.add(u);
                if let Some(x) = g.items.iter_mut().rfind(|x| x["url"] == u) {
                    x["headers"] = i["headers"].clone();
                    x["audio"] = i["audio"].clone();
                    if let Some(n) = i["name"].as_str().filter(|n| !n.is_empty()) {
                        x["name"] = crate::net::clean_name(n).into();
                    }
                }
                n += 1;
            }
            g.save();
            send("200 OK", "application/json", &json!({"added": n}).to_string())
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
            if let Some(d) = body["dir"].as_str().map(str::trim).filter(|d| !d.is_empty()) {
                let d = d.strip_prefix('~').map_or(PathBuf::from(d), |r| home().join(r.trim_start_matches('/')));
                if !d.is_absolute() || fs::create_dir_all(&d).is_err() {
                    return send("400 Bad Request", "text/plain", "That folder cannot be used");
                }
                g.settings["dir"] = d.to_string_lossy().into();
            }
            g.save();
            send("200 OK", "application/json", "{}")
        }
        ("POST", "/api/act") => {
            act(&mut q.lock().unwrap(), body["id"].as_u64(), body["action"].as_str().unwrap_or(""));
            send("200 OK", "application/json", "{}")
        }
        _ => send("404 Not Found", "text/plain", ""),
    }
}

fn act(g: &mut Queue, id: Option<u64>, action: &str) {
    if action == "clear" {
        g.items.retain(|i| i["state"] != "done"); // the list only; files stay
        return g.save();
    }
    let Some(id) = id else { return };
    let Some(state) = g.item(id).and_then(|i| i["state"].as_str().map(String::from)) else { return };
    let hush = |g: &mut Queue| {
        if let Some(c) = g.running.get_mut(&id) {
            drop(c.stdin.take());
        }
    };
    match (action, state.as_str()) {
        ("pause", "active" | "waiting") => {
            g.item(id).unwrap()["state"] = "paused".into();
            hush(g);
        }
        // Not until the paused run has let go, or its end would be taken for this one's.
        ("resume", "paused" | "failed") if !g.running.contains_key(&id) => g.item(id).unwrap()["state"] = "waiting".into(),
        ("remove", _) => {
            hush(g);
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

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |x, (a, b)| x | (a ^ b)) == 0
}

fn random(buf: &mut [u8]) -> Res<()> {
    #[cfg(unix)]
    fs::File::open("/dev/urandom")?.read_exact(buf)?;
    #[cfg(not(unix))]
    for b in buf.chunks_mut(8) {
        // Seeded by the operating system for every RandomState.
        use std::hash::{BuildHasher, RandomState};
        let v = RandomState::new().hash_one(now()).to_le_bytes();
        b.copy_from_slice(&v[..b.len()]);
    }
    Ok(())
}

fn open(what: &str) {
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

fn call(port: u16, token: &str, method: &str, path: &str, body: &str) -> Option<String> {
    let mut c = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(1)).ok()?;
    c.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    write!(c, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Token: {token}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).ok()?;
    let mut s = String::new();
    c.read_to_string(&mut s).ok()?;
    s.starts_with("HTTP/1.1 200").then(|| s.split_once("\r\n\r\n").map(|x| x.1.into()))?
}
