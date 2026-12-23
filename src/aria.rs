//! The questions aria2 answers, so that programs and browser buttons made for aria2 (AriaNg and many others) work with us.
//! On this computer only. aria2 lets any web page in when no secret is set; here there always is one.
use crate::{app::{self, Queue, Shared}, util::*};
use serde_json::{Map, Value, json};
use std::{io::{BufRead, BufReader, Read, Write}, net::{TcpListener, TcpStream}, path::{Path, PathBuf}, thread, time::Duration};

const PORT: u16 = 6800;
const METHODS: [&str; 26] = ["aria2.addUri", "aria2.remove", "aria2.forceRemove", "aria2.pause", "aria2.forcePause", "aria2.pauseAll", "aria2.forcePauseAll", "aria2.unpause", "aria2.unpauseAll",
    "aria2.tellStatus", "aria2.tellActive", "aria2.tellWaiting", "aria2.tellStopped", "aria2.getUris", "aria2.getFiles", "aria2.getOption", "aria2.getGlobalOption", "aria2.changeGlobalOption",
    "aria2.getGlobalStat", "aria2.purgeDownloadResult", "aria2.removeDownloadResult", "aria2.getVersion", "aria2.getSessionInfo", "aria2.saveSession", "system.multicall", "system.listMethods"];

/// Turns it on or off and remembers the choice.
pub fn turn(q: &Shared, on: bool) -> Res<()> {
    let old = q.lock().unwrap().settings["aria2"].as_str().map(String::from);
    for _ in 0..20 {
        // Turned off a moment ago: let the old one close its door first.
        if !on || old.is_some() || !q.lock().unwrap().aria { break }
        thread::sleep(Duration::from_millis(30));
    }
    let mut g = q.lock().unwrap();
    if !on {
        g.settings["aria2"] = Value::Null;
        g.save();
        return Ok(());
    }
    if g.aria { return Ok(()) }
    let l = TcpListener::bind(("127.0.0.1", port())).or_else(|_| fail(USAGE, format!("Another program uses port {}. Is aria2 running?", port())))?;
    l.set_nonblocking(true)?;
    let secret = match old { Some(s) => s, None => app::key()?[..24].to_string() };
    g.settings["aria2"] = secret.as_str().into();
    g.aria = true;
    g.save();
    drop(g);
    let q = q.clone();
    thread::spawn(move || {
        while q.lock().unwrap().settings["aria2"] == secret.as_str() {
            match l.accept() {
                Ok((c, _)) => {
                    let _ = c.set_nonblocking(false);
                    let (q, secret) = (q.clone(), secret.clone());
                    thread::spawn(move || serve(&q, c, &secret));
                }
                Err(_) => thread::sleep(Duration::from_millis(60)),
            }
        }
        q.lock().unwrap().aria = false;
    });
    Ok(())
}

pub fn port() -> u16 {
    std::env::var("SUPERFETCHER_ARIA2_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(PORT)
}

fn serve(q: &Shared, c: TcpStream, secret: &str) -> Option<()> {
    let _ = c.set_read_timeout(Some(Duration::from_secs(30)));
    let mut r = BufReader::new(&c);
    // Programs ask every second; they may do so over one connection.
    loop {
        let (mut line, mut len, mut close) = (String::new(), 0usize, false);
        r.by_ref().take(8 << 10).read_line(&mut line).ok().filter(|n| *n > 0)?;
        let (method, at) = { let mut w = line.split(' '); (w.next()?.to_string(), w.next()?.to_string()) };
        for _ in 0..100 {
            line.clear();
            if r.by_ref().take(16 << 10).read_line(&mut line).ok()? <= 2 { break }
            match line.split_once(':').map(|(k, v)| (k.to_ascii_lowercase(), v.trim())) {
                Some((k, v)) if k == "content-length" => len = v.parse().ok()?,
                Some((k, v)) if k == "connection" => close = v.eq_ignore_ascii_case("close"),
                _ => {}
            }
        }
        if len > 4 << 20 { return None }
        let mut body = vec![0; len];
        r.read_exact(&mut body).ok()?;
        let said = match (method.as_str(), at.split('?').next() == Some("/jsonrpc")) {
            ("OPTIONS", _) => String::new(),
            ("POST", true) => match serde_json::from_slice(&body) {
                Ok(Value::Array(all)) => Value::Array(all.iter().map(|v| answer(q, v, secret)).collect()).to_string(),
                Ok(v) => answer(q, &v, secret).to_string(),
                Err(_) => json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "Parse error."}}).to_string(),
            },
            _ => { let _ = (&c).write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"); return None }
        };
        let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json-rpc\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: content-type\r\nAccess-Control-Allow-Methods: POST, OPTIONS\r\nCache-Control: no-store\r\n\r\n", said.len());
        (&c).write_all((head + &said).as_bytes()).ok()?;
        if close { return None }
    }
}

fn answer(q: &Shared, v: &Value, secret: &str) -> Value {
    let args = v["params"].as_array().cloned().unwrap_or_default();
    match run(q, v["method"].as_str().unwrap_or(""), args, secret) {
        Ok(r) => json!({"jsonrpc": "2.0", "id": v["id"], "result": r}),
        Err(e) => json!({"jsonrpc": "2.0", "id": v["id"], "error": {"code": 1, "message": e}}),
    }
}

fn run(q: &Shared, method: &str, mut a: Vec<Value>, secret: &str) -> Result<Value, String> {
    if method == "system.listMethods" { return Ok(json!(METHODS)) }
    if method == "system.multicall" {
        // Each call brings its own secret.
        return Ok(a.first().and_then(Value::as_array).into_iter().flatten().map(|c| {
            let name = c["methodName"].as_str().unwrap_or("");
            let r = if name == "system.multicall" { Err("Recursive system.multicall forbidden.".into()) } else { run(q, name, c["params"].as_array().cloned().unwrap_or_default(), secret) };
            r.map_or_else(|e| json!({"code": 1, "message": e}), |v| json!([v]))
        }).collect());
    }
    let known = a.first().and_then(|t| t.as_str()?.strip_prefix("token:")).is_some_and(|t| app::same(t, secret));
    if !known {
        thread::sleep(Duration::from_millis(200));
        return Err("Unauthorized".into());
    }
    a.remove(0);
    let mut g = q.lock().unwrap();
    let id = a.first().and_then(Value::as_str).and_then(|s| u64::from_str_radix(s, 16).ok());
    let find = |g: &Queue| id.and_then(|id| g.items.iter().find(|i| i["id"] == id).cloned()).ok_or(format!("GID {} is not found", a.first().and_then(Value::as_str).unwrap_or("")));
    let state = |i: &Value| i["state"].as_str().unwrap_or("").to_string();
    let done = |i: &Value| ["done", "failed"].contains(&i["state"].as_str().unwrap_or(""));
    let each = |g: &mut Queue, from: &[&str], action: &str| {
        let ids: Vec<u64> = g.items.iter().filter(|i| from.contains(&i["state"].as_str().unwrap_or(""))).filter_map(|i| i["id"].as_u64()).collect();
        ids.into_iter().for_each(|id| app::act(g, Some(id), action));
    };
    Ok(match method {
        "aria2.addUri" => {
            // Several addresses here mean mirrors of one file. We take the first and find our own way.
            let url = a.first().and_then(|u| u[0].as_str()).filter(|u| app::fits(u)).ok_or("No link that Superfetcher takes")?.to_string();
            let o = a.get(1).cloned().unwrap_or(Value::Null);
            let mut heads = Map::new();
            let list = match &o["header"] { Value::Array(l) => l.iter().filter_map(Value::as_str).collect(), Value::String(s) => s.lines().collect(), _ => vec![] };
            for (k, v) in list.iter().filter_map(|h| h.split_once(':')) { heads.insert(k.trim().into(), v.trim().into()); }
            for (k, to) in [("referer", "Referer"), ("user-agent", "User-Agent")] { if let Some(v) = o[k].as_str().filter(|v| !v.is_empty()) { heads.insert(to.into(), v.into()); } }
            let dir = o["dir"].as_str().filter(|d| !d.is_empty()).map(PathBuf::from);
            if let Some(d) = &dir && (!d.is_absolute() || std::fs::create_dir_all(d).is_err()) { return Err("That folder cannot be used".into()) }
            let id = g.add(&url);
            let i = g.item(id).ok_or("Not added")?;
            if !heads.is_empty() { i["headers"] = heads.into(); }
            if let Some(d) = dir { i["dir"] = d.to_string_lossy().into(); }
            if let Some(n) = o["out"].as_str().and_then(|n| Path::new(n).file_name()).map(|n| crate::net::clean_name(&n.to_string_lossy())).filter(|n| !n.is_empty()) {
                (i["name"], i["out"]) = (n.as_str().into(), n.into());
            }
            if o["pause"] == "true" || o["pause"] == true { i["state"] = "paused".into(); }
            g.save();
            json!(gid(id))
        }
        "aria2.remove" | "aria2.forceRemove" | "aria2.pause" | "aria2.forcePause" | "aria2.unpause" | "aria2.removeDownloadResult" => {
            find(&g)?;
            app::act(&mut g, id, match method { "aria2.unpause" => "resume", "aria2.pause" | "aria2.forcePause" => "pause", _ => "remove" });
            if method == "aria2.removeDownloadResult" { json!("OK") } else { a[0].clone() }
        }
        "aria2.pauseAll" | "aria2.forcePauseAll" => { each(&mut g, &["active", "waiting"], "pause"); json!("OK") }
        "aria2.unpauseAll" => { each(&mut g, &["paused"], "resume"); json!("OK") }
        "aria2.purgeDownloadResult" => { app::act(&mut g, None, "clear"); json!("OK") }
        "aria2.tellStatus" => status(&find(&g)?, a.get(1)),
        "aria2.tellActive" => g.items.iter().filter(|i| state(i) == "active").map(|i| status(i, a.first())).collect(),
        "aria2.tellWaiting" | "aria2.tellStopped" => {
            let mut all: Vec<&Value> = g.items.iter().filter(|i| if method == "aria2.tellStopped" { done(i) } else { ["waiting", "paused"].contains(&i["state"].as_str().unwrap_or("")) }).collect();
            // From the end when the start is negative.
            let from = a.first().and_then(Value::as_i64).unwrap_or(0);
            if from < 0 { all.reverse() }
            let skip = if from < 0 { -1 - from } else { from } as usize;
            all.into_iter().skip(skip).take(a.get(1).and_then(Value::as_u64).unwrap_or(1000) as usize).map(|i| status(i, a.get(2))).collect()
        }
        "aria2.getUris" => json!([{"uri": find(&g)?["url"], "status": "used"}]),
        "aria2.getFiles" => status(&find(&g)?, None)["files"].clone(),
        "aria2.getOption" => json!({"dir": find(&g)?["dir"]}),
        "aria2.getGlobalOption" => json!({"dir": g.settings["dir"], "max-concurrent-downloads": g.settings["at_once"].to_string(), "max-overall-download-limit": g.settings["limit"].to_string()}),
        "aria2.changeGlobalOption" => {
            let text = |k: &str| match &a[0][k] { Value::String(s) => Some(s.clone()), Value::Number(n) => Some(n.to_string()), _ => None };
            if a.is_empty() { return Err("What should change?".into()) }
            if let Some(n) = text("max-concurrent-downloads").and_then(|n| n.parse::<u64>().ok()) { g.settings["at_once"] = n.clamp(1, 10).into(); }
            if let Some(n) = text("max-overall-download-limit") { g.settings["limit"] = if n == "0" { 0 } else { crate::speed(&n).ok_or("Not a speed")? }.into(); g.share_limit(); }
            if let Some(d) = text("dir") {
                if !Path::new(&d).is_absolute() || std::fs::create_dir_all(&d).is_err() { return Err("That folder cannot be used".into()) }
                g.settings["dir"] = d.into();
            }
            g.save();
            json!("OK")
        }
        "aria2.getGlobalStat" => {
            let n = |f: &dyn Fn(&str) -> bool| g.items.iter().filter(|i| f(i["state"].as_str().unwrap_or(""))).count().to_string();
            let speed: u64 = g.items.iter().filter(|i| state(i) == "active").filter_map(|i| i["bytes_per_second"].as_u64()).sum();
            let stopped = n(&|s| s == "done" || s == "failed");
            json!({"downloadSpeed": speed.to_string(), "uploadSpeed": "0", "numActive": n(&|s| s == "active"), "numWaiting": n(&|s| s == "waiting" || s == "paused"), "numStopped": stopped, "numStoppedTotal": stopped})
        }
        "aria2.getVersion" => json!({"version": "1.37.0", "enabledFeatures": ["BitTorrent", "HTTPS", "Metalink"], "program": format!("Superfetcher {}", env!("CARGO_PKG_VERSION"))}),
        "aria2.getSessionInfo" => json!({"sessionId": "superfetcher"}),
        "aria2.saveSession" => { g.save(); json!("OK") }
        m => return Err(format!("{m} is not something Superfetcher does")),
    })
}

fn gid(id: u64) -> String {
    format!("{id:016x}")
}

/// One download the way aria2 describes it: every number is text.
fn status(i: &Value, keys: Option<&Value>) -> Value {
    let n = |k: &str| i[k].as_u64().unwrap_or(0).to_string();
    let state = match i["state"].as_str().unwrap_or("") { "active" => "active", "waiting" => "waiting", "paused" => "paused", "done" => "complete", _ => "error" };
    let dir = i["dir"].as_str().unwrap_or("");
    let path = i["path"].as_str().map_or_else(|| Path::new(dir).join(i["name"].as_str().unwrap_or("")).to_string_lossy().into_owned(), String::from);
    let mut v = json!({"gid": gid(i["id"].as_u64().unwrap_or(0)), "status": state, "totalLength": n("total"), "completedLength": n("done"), "uploadLength": "0", "uploadSpeed": "0",
        "downloadSpeed": if state == "active" { n("bytes_per_second") } else { "0".into() }, "connections": if state == "active" { n("connections") } else { "0".into() },
        "dir": dir, "pieceLength": "1048576", "numPieces": i["total"].as_u64().unwrap_or(0).div_ceil(1 << 20).to_string(),
        "files": [{"index": "1", "path": path, "length": n("total"), "completedLength": n("done"), "selected": "true", "uris": [{"uri": i["url"], "status": "used"}]}]});
    if state == "error" { v["errorCode"] = "1".into(); v["errorMessage"] = i["error"].clone(); }
    if state == "complete" { v["errorCode"] = "0".into(); }
    if let Some(k) = keys.and_then(Value::as_array).filter(|k| !k.is_empty()) { v.as_object_mut().unwrap().retain(|n, _| k.iter().any(|k| k == n)); }
    v
}
