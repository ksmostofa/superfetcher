//! The queue and the agent server, driven the way a browser or an agent would.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const SIZE: usize = 6 << 20;

/// Serves SIZE bytes of a fixed pattern at about 3 MB/s per connection.
fn files() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    thread::spawn(move || {
        for c in l.incoming().flatten() {
            thread::spawn(move || {
                let mut r = BufReader::new(&c);
                let (mut a, mut b, mut line, mut first) = (0, SIZE - 1, String::new(), String::new());
                r.read_line(&mut first).ok()?;
                while r.read_line(&mut line).ok()? > 2 {
                    if let Some(x) = line.to_lowercase().strip_prefix("range: bytes=") {
                        let (x, y) = x.trim().split_once('-')?;
                        (a, b) = (x.parse().ok()?, y.parse::<usize>().ok()?.min(SIZE - 1));
                    }
                    line.clear();
                }
                let mut w = &c;
                if first.contains("missing") {
                    return w.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").ok();
                }
                write!(w, "HTTP/1.1 206 Partial\r\nETag: \"v1\"\r\nConnection: close\r\nContent-Range: bytes {a}-{b}/{SIZE}\r\nContent-Length: {}\r\n\r\n", b - a + 1).ok()?;
                let all: Vec<u8> = (a..=b).map(|i| (i % 251) as u8).collect();
                for part in all.chunks(32 << 10) {
                    w.write_all(part).ok()?;
                    thread::sleep(Duration::from_millis(10));
                }
                Some(())
            });
        }
    });
    base
}

struct App {
    child: Child,
    port: u16,
    token: String,
    dir: PathBuf,
}

impl App {
    fn start(dir: PathBuf) -> App {
        App::with(dir, &[])
    }
    fn with(dir: PathBuf, more: &[(&str, &str)]) -> App {
        fs::create_dir_all(dir.join("out")).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_superfetcher")).args(["app", "--no-open"])
            .env("XDG_DATA_HOME", dir.join("data")).env("HOME", &dir).env("SUPERFETCHER_SILENT", "1").envs(more.iter().copied()).stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
        let (a, token) = line.trim().split_once("/#").unwrap();
        App { child, port: a.rsplit(':').next().unwrap().parse().unwrap(), token: token.into(), dir }
    }
    fn raw(&self, method: &str, path: &str, host: &str, token: &str, body: &str) -> (u16, String) {
        let mut c = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        write!(c, "{method} {path} HTTP/1.1\r\nHost: {host}\r\nX-Token: {token}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut s = String::new();
        c.read_to_string(&mut s).unwrap();
        (s[9..12].parse().unwrap(), s.split_once("\r\n\r\n").unwrap().1.into())
    }
    fn call(&self, method: &str, path: &str, body: Value) -> Value {
        let body = if body.is_null() { String::new() } else { body.to_string() };
        let (code, text) = self.raw(method, path, &format!("127.0.0.1:{}", self.port), &self.token, &body);
        assert_eq!(code, 200, "{text}");
        serde_json::from_str(&text).unwrap()
    }
    fn wait(&self, n: usize, state: &str) -> Value {
        let t = Instant::now();
        loop {
            let s = self.call("GET", "/api/state", Value::Null);
            if s["items"][n]["state"] == state {
                return s["items"][n].clone();
            }
            assert!(t.elapsed() < Duration::from_secs(25), "never {state}: {s}");
            thread::sleep(Duration::from_millis(50));
        }
    }
}
impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn temp(n: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("superfetcher-app-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn intact(p: &str) -> bool {
    let b = fs::read(p).unwrap();
    b.len() == SIZE && b.iter().enumerate().all(|(i, x)| *x == (i % 251) as u8)
}

#[test]
fn queue_pause_resume_restart() {
    let (base, dir) = (files(), temp("queue"));
    let mut app = App::start(dir.clone());
    app.call("POST", "/api/settings", json!({"dir": app.dir.join("out"), "at_once": 2}));
    app.call("POST", "/api/add", json!({"urls": [format!("{base}/a.bin"), format!("{base}/missing"), format!("{base}/b.bin"), "file:///etc/passwd"]}));
    app.wait(0, "active");
    app.call("POST", "/api/act", json!({"id": 1, "action": "pause"}));
    app.wait(0, "paused");
    assert_eq!(app.wait(1, "failed")["error"], "The server has no such file");
    assert!(intact(app.wait(2, "done")["path"].as_str().unwrap()));
    assert_eq!(app.wait(0, "paused")["state"], "paused", "a pause must hold");
    app.call("POST", "/api/act", json!({"id": 1, "action": "resume"}));
    app.wait(0, "active");
    // Killed outright: the queue comes back and carries on.
    app.child.kill().unwrap();
    app.child.wait().unwrap();
    let app = App::start(dir.clone());
    let done = app.wait(0, "done");
    assert!(intact(done["path"].as_str().unwrap()));
    assert_eq!(app.call("GET", "/api/state", Value::Null)["items"].as_array().unwrap().len(), 3, "file:// must be refused");
    app.call("POST", "/api/act", json!({"action": "clear"}));
    assert!(intact(done["path"].as_str().unwrap()), "clearing the list keeps the files");
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn what_waits_can_change_places() {
    let (base, dir) = (files(), temp("order"));
    let app = App::start(dir.clone());
    app.call("POST", "/api/settings", json!({"dir": app.dir.join("out"), "at_once": 1}));
    app.call("POST", "/api/add", json!({"urls": (["a", "b", "c", "d"].map(|n| format!("{base}/{n}.bin")))}));
    app.wait(0, "active");
    let order = || app.call("GET", "/api/state", Value::Null)["items"].as_array().unwrap().iter().map(|i| i["id"].as_u64().unwrap()).collect::<Vec<_>>();
    let act = |b: Value| { app.call("POST", "/api/act", b); order() };
    assert_eq!(act(json!({"id": 4, "action": "first"})), [1, 4, 2, 3], "never before one that runs");
    assert_eq!(act(json!({"id": 4, "action": "down"})), [1, 2, 4, 3]);
    assert_eq!(act(json!({"id": 3, "action": "up"})), [1, 2, 3, 4]);
    assert_eq!(act(json!({"id": 2, "action": "last"})), [1, 3, 4, 2]);
    assert_eq!(act(json!({"id": 2, "action": "move", "to": 3})), [1, 2, 3, 4]);
    for (id, a) in [(2, "up"), (4, "down"), (1, "last"), (9, "first")] {
        assert_eq!(act(json!({"id": id, "action": a})), [1, 2, 3, 4], "{id} {a}");
    }
    act(json!({"id": 4, "action": "first"}));
    app.wait(1, "done");
    let s = app.call("GET", "/api/state", Value::Null);
    assert!(s["items"][1]["id"] == 4 && s["items"][3]["state"] == "waiting", "the one put first came first: {s}");
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_site_can_have_its_own_rules() {
    let (base, dir) = (files(), temp("rules"));
    let app = App::start(dir.clone());
    app.call("POST", "/api/settings", json!({"dir": app.dir.join("out"), "at_once": 5}));
    let own = app.dir.join("own");
    for (k, v) in [("at-once", "1"), ("limit", "3M"), ("dir", own.to_str().unwrap())] {
        app.call("POST", "/api/rule", json!({"at": "127.0.0.1", "key": k, "value": v}));
    }
    app.call("POST", "/api/rule", json!({"at": "*.later", "key": "hours", "value": "mon 00:00-00:01"}));
    app.call("POST", "/api/rule", json!({"at": "*.later", "key": "hours", "value": "default"}));
    app.call("POST", "/api/add", json!({"urls": [format!("{base}/a.bin"), format!("{base}/b.bin")]}));
    app.wait(0, "active");
    thread::sleep(Duration::from_millis(500));
    let s = app.call("GET", "/api/state", Value::Null);
    assert_eq!((s["items"][1]["state"].as_str(), s["settings"]["rules"].as_array().unwrap().len()), (Some("waiting"), 1), "one at a time there: {s}");
    let begun = Instant::now();
    let done = app.wait(1, "done");
    assert!(done["path"].as_str().unwrap().starts_with(own.to_str().unwrap()), "in its own folder: {done}");
    assert!(begun.elapsed() > Duration::from_secs(2), "and no faster than allowed");
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

/// With stand-ins for xclip and pbpaste, so that nobody's own clipboard is touched.
#[test]
#[cfg(unix)]
fn copied_links_are_taken_only_when_asked() {
    use std::os::unix::fs::PermissionsExt;
    let (base, dir) = (files(), temp("clip"));
    let copy = |t: &str| { fs::write(dir.join("new"), t).unwrap(); fs::rename(dir.join("new"), dir.join("board")).unwrap() };
    for n in ["xclip", "pbpaste"] {
        fs::write(dir.join(n), format!("#!/bin/sh\nexec cat '{}'\n", dir.join("board").display())).unwrap();
        fs::set_permissions(dir.join(n), fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
    let app = App::with(dir.clone(), &[("PATH", &path), ("DISPLAY", ":9"), ("WAYLAND_DISPLAY", "")]);
    app.call("POST", "/api/settings", json!({"dir": app.dir.join("out")}));
    let count = || app.call("GET", "/api/state", Value::Null)["items"].as_array().unwrap().len();
    let rest = || thread::sleep(Duration::from_millis(2500));
    copy(&format!("{base}/before.bin"));
    rest();
    assert_eq!(count(), 0, "off until asked for");
    app.call("POST", "/api/clipboard", json!({"on": true}));
    rest();
    assert_eq!(count(), 0, "what was copied before does not count");
    copy("my password");
    rest();
    copy(&format!("{base}/page"));
    rest();
    assert_eq!(count(), 0);
    copy(&format!("{base}/a.bin\n"));
    assert!(intact(app.wait(0, "done")["path"].as_str().unwrap()));
    app.call("POST", "/api/clipboard", json!({"on": false}));
    copy(&format!("{base}/b.bin"));
    rest();
    assert_eq!(count(), 1, "off means off");
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn at_night_only_what_cannot_wait_starts() {
    let (base, dir) = (files(), temp("night"));
    let app = App::start(dir.clone());
    // Wherever this runs, pretend that it is noon there.
    let hour = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() / 3600 % 24) as i64;
    app.call("POST", "/api/settings", json!({"dir": app.dir.join("out"), "night": true, "zone": (hour - 12) * 60}));
    app.call("POST", "/api/add", json!({"urls": [format!("{base}/a.bin"), format!("{base}/b.bin")]}));
    app.call("POST", "/api/act", json!({"id": 2, "action": "resume"}));
    app.wait(1, "done");
    assert_eq!(app.wait(0, "waiting")["state"], "waiting");
    // Two in the morning.
    let zone = if hour > 16 { hour - 26 } else { hour - 2 } * 60;
    let minutes = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() / 60) as i64 - zone;
    let today = (minutes / 1440 + 3) % 7 + 1; // Monday is 1
    // But not on this day.
    app.call("POST", "/api/settings", json!({"zone": zone, "days": "1234567".replace(&today.to_string(), "")}));
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert_eq!(app.wait(0, "waiting")["state"], "waiting");
    app.call("POST", "/api/settings", json!({"days": today.to_string()}));
    app.wait(0, "done");
    assert_eq!(app.call("GET", "/api/state", json!(null))["settings"]["sum"]["files"], 2);
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn only_the_owner_gets_in() {
    let app = App::start(temp("auth"));
    let own = format!("127.0.0.1:{}", app.port);
    let add = r#"{"urls":["http://x.y/z"]}"#;
    assert_eq!(app.raw("GET", "/", &own, "", "").0, 200);
    assert_eq!(app.raw("GET", "/api/state", &own, "", "").0, 401);
    assert_eq!(app.raw("POST", "/api/add", &own, "wrong", add).0, 401);
    assert_eq!(app.raw("GET", "/", "evil.example", "", "").0, 403);
    assert_eq!(app.raw("POST", "/api/add", "evil.example", &app.token, add).0, 403);
    #[cfg(unix)]
    for f in ["app.json", "queue.json"] {
        use std::os::unix::fs::PermissionsExt;
        app.call("POST", "/api/act", json!({"action": "clear"}));
        assert_eq!(fs::metadata(app.dir.join("data/superfetcher").join(f)).unwrap().permissions().mode() & 0o77, 0);
    }
    let _ = fs::remove_dir_all(&app.dir);
}

#[test]
fn agents_can_download() {
    let (base, dir) = (files(), temp("mcp"));
    let mut c = Command::new(env!("CARGO_BIN_EXE_superfetcher")).arg("mcp").env("XDG_DATA_HOME", dir.join("data"))
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut w = c.stdin.take().unwrap();
    for m in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "download", "arguments": {"url": format!("{base}/a.bin"), "output": dir.join("a.bin")}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "download", "arguments": {"url": format!("{base}/missing"), "directory": dir}}}),
    ] {
        writeln!(w, "{m}").unwrap();
    }
    let mut got = vec![Value::Null; 5];
    for line in BufReader::new(c.stdout.take().unwrap()).lines().take(4) {
        let v: Value = serde_json::from_str(&line.unwrap()).unwrap();
        got[v["id"].as_u64().unwrap() as usize] = v["result"].clone();
    }
    drop(w);
    assert!(c.wait().unwrap().success());
    assert_eq!(got[1]["serverInfo"]["name"], "superfetcher");
    assert_eq!(got[2]["tools"][0]["name"], "download");
    assert_eq!(got[3]["structuredContent"]["size"], SIZE);
    assert!(intact(dir.join("a.bin").to_str().unwrap()));
    assert_eq!(got[4]["isError"], true);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn agents_can_do_what_people_can() {
    let (base, dir) = (files(), temp("agent"));
    let app = App::start(dir.clone());
    app.call("POST", "/api/settings", json!({"dir": dir.join("out")}));
    let mut c = Command::new(env!("CARGO_BIN_EXE_superfetcher")).arg("mcp").env("XDG_DATA_HOME", dir.join("data")).env("SUPERFETCHER_SILENT", "1")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let (mut w, mut r) = (c.stdin.take().unwrap(), BufReader::new(c.stdout.take().unwrap()));
    let mut tool = |name: &str, a: Value| -> Value {
        writeln!(w, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": a}})).unwrap();
        let mut l = String::new();
        r.read_line(&mut l).unwrap();
        serde_json::from_str::<Value>(&l).unwrap()["result"].clone()
    };
    assert_eq!(tool("settings", json!({"key": "limit", "value": "2M"}))["structuredContent"]["limit"], 2_000_000);
    assert_eq!(tool("settings", json!({"key": "limit", "value": "off"}))["structuredContent"]["limit"], 0);
    assert_eq!(tool("settings", json!({"key": "colour", "value": "red"}))["isError"], true);
    assert_eq!(tool("add", json!({"urls": [format!("{base}/a.bin"), format!("{base}/b.bin")]}))["structuredContent"]["added"], 2);
    assert_eq!(tool("add", json!({"urls": ["--fresh"]}))["isError"], true, "not a link, and never an option");
    assert_eq!(tool("control", json!({"action": "pause"}))["structuredContent"]["ids"].as_array().unwrap().len(), 2);
    let states = |v: Value| v["structuredContent"]["items"].as_array().unwrap().iter().map(|i| i["state"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(states(tool("list", json!({}))), ["paused", "paused"]);
    let begun = Instant::now();
    loop {
        tool("control", json!({"action": "resume"}));
        thread::sleep(Duration::from_millis(300));
        if states(tool("list", json!({}))).iter().all(|s| s == "done") { break }
        assert!(begun.elapsed() < Duration::from_secs(30));
    }
    assert!(intact(dir.join("out/a.bin").to_str().unwrap()) && intact(dir.join("out/b.bin").to_str().unwrap()));
    assert_eq!(tool("control", json!({"action": "remove", "ids": [99]}))["isError"], true);
    assert_eq!(tool("answer", json!({"accept": true}))["isError"], true, "nobody is asking");
    assert_eq!(tool("rm", json!({}))["isError"], true);
    tool("control", json!({"action": "clear"}));
    assert_eq!(states(tool("list", json!({}))).len(), 0);
    drop(tool);
    drop(w);
    assert!(c.wait().unwrap().success());
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[test]
#[cfg(unix)]
fn a_browser_can_hand_over_a_download_with_its_login() {
    let (base, dir) = (files(), temp("browser"));
    let app = App::start(dir.clone());
    app.call("POST", "/api/settings", json!({"dir": dir.join("out")}));
    let talk = |from: &str, m: Value| -> Value {
        let mut c = Command::new(env!("CARGO_BIN_EXE_superfetcher")).arg(from).env("XDG_DATA_HOME", dir.join("data")).env("SUPERFETCHER_SILENT", "1")
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let m = m.to_string();
        let mut w = c.stdin.take().unwrap();
        let _ = w.write_all(&(m.len() as u32).to_ne_bytes());
        let _ = w.write_all(m.as_bytes());
        let mut b = vec![];
        c.stdout.take().unwrap().read_to_end(&mut b).unwrap();
        c.wait().unwrap();
        assert_eq!(u32::from_ne_bytes(b[..4].try_into().unwrap()) as usize, b.len() - 4);
        serde_json::from_slice(&b[4..]).unwrap()
    };
    let m = json!({"add": [{"url": format!("{base}/a.bin"), "name": "Nice name.bin", "headers": {"Cookie": "secret=1"}}]});
    assert_eq!(talk("chrome-extension://someoneelse/", m.clone())["ok"], false);
    let manifest: Value = serde_json::from_str(include_str!("../extension/manifest.json")).unwrap();
    assert!(manifest["key"].is_string());
    assert_eq!(talk("chrome-extension://nhenbolfnmbiadhppbakcglekcgkepam/", m)["ok"], true);
    let seen = app.call("GET", "/api/state", Value::Null).to_string();
    assert!(!seen.contains("secret=1"), "logins must not reach the page");
    app.wait(0, "done");
    thread::sleep(Duration::from_millis(300));
    assert!(!fs::read_to_string(dir.join("data/superfetcher/queue.json")).unwrap().contains("secret=1"), "logins must not outlive the download");
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_phone_can_add_and_collect_but_not_control_the_computer() {
    let (base, dir) = (files(), temp("phone"));
    let app = App::start(dir.clone());
    app.call("POST", "/api/settings", json!({"dir": dir.join("out")}));
    assert!(app.call("GET", "/api/state", Value::Null)["door"].is_null(), "off until asked for");
    app.call("POST", "/api/phone", json!({"on": true}));
    let door = app.call("GET", "/api/state", Value::Null)["door"].as_str().unwrap().to_string();
    let (at, key) = door.strip_prefix("http://").unwrap().split_once("/#").unwrap();
    let ask = |method: &str, path: &str, host: &str, key: &str, body: Value| -> (u16, Vec<u8>) {
        let mut c = TcpStream::connect(at).unwrap();
        let body = body.to_string();
        write!(c, "{method} {path} HTTP/1.1\r\nHost: {host}\r\nX-Token: {key}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut b = vec![];
        c.read_to_end(&mut b).unwrap();
        let i = b.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        (std::str::from_utf8(&b[9..12]).unwrap().parse().unwrap(), b[i + 4..].to_vec())
    };
    assert_ne!(key, app.token, "phones get their own key");
    assert_eq!(ask("GET", "/api/state", at, "", json!({})).0, 401);
    assert_eq!(ask("GET", "/api/state", at, &app.token, json!({})).0, 401);
    assert_eq!(ask("GET", "/api/state", "evil.example", key, json!({})).0, 403);
    assert_eq!(ask("POST", "/api/settings", at, key, json!({"dir": "/tmp"})).0, 403);
    assert_eq!(ask("POST", "/api/phone", at, key, json!({"on": true})).0, 403);
    for a in ["remove", "clear", "open", "folder"] {
        assert_eq!(ask("POST", "/api/act", at, key, json!({"id": 1, "action": a})).0, 403);
    }
    assert_eq!(ask("POST", "/api/add", at, key, json!({"urls": [format!("{base}/a.bin")]})).0, 200);
    app.wait(0, "done");
    let (code, r) = ask("POST", "/api/save", at, key, json!({"id": 1}));
    assert_eq!(code, 200);
    let link = serde_json::from_slice::<Value>(&r).unwrap()["at"].as_str().unwrap().to_string();
    let (code, got) = ask("GET", &link, at, "", json!({}));
    assert!(code == 200 && got.len() == SIZE && got.iter().enumerate().all(|(i, x)| *x == (i % 251) as u8));
    assert_eq!(ask("GET", "/file/guess", at, "", json!({})).0, 404);
    app.call("POST", "/api/phone", json!({"on": false}));
    thread::sleep(Duration::from_millis(300));
    assert!(TcpStream::connect(at).is_err(), "off means off");
    drop(app);
    let _ = fs::remove_dir_all(dir);
}

/// The race plays out everyday trouble without the internet, and we have to come through all of it.
#[test]
fn race_trouble() {
    let home = std::env::temp_dir().join(format!("sf-race-{}", std::process::id()));
    fs::create_dir_all(&home).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_superfetcher")).args(["race", "--trouble", "--json"]).env("XDG_DATA_HOME", &home).env("LOCALAPPDATA", &home).output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["phase"], "done");
    for t in v["trouble"].as_array().unwrap() {
        assert_eq!(t["tools"]["Superfetcher"]["state"], "ok", "{}", t["about"]);
    }
    assert_eq!(v["trouble"].as_array().unwrap().len(), 7);
    assert!(!home.join("superfetcher/race").exists(), "leaves nothing behind");
    fs::remove_dir_all(home).unwrap();
}
