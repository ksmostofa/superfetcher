//! The app's side of nearby.rs: who is there, who asks, what is moving.
//!
//! The page hands us files as a stream, because a browser never tells where a file is.
//! They wait in the outbox, and leave from there while the rest is still coming in.
use crate::{app::{Queue, Shared, key, notify, now}, index::data_dir, nearby::*, util::*};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicU64, Ordering::SeqCst}, mpsc},
    thread,
    time::{Duration, Instant},
};

pub struct Near {
    pub me: Arc<Me>,
    called: Instant,
    /// The question on the screen, and where the answer goes.
    ask: Option<(u64, Value, mpsc::Sender<bool>)>,
}

/// Something on its way out, kept so that it can be tried again.
pub struct Out {
    to: Peer,
    files: Vec<Going>,
    pin: String,
}

pub fn outbox() -> Option<PathBuf> {
    data_dir().map(|d| d.join("outbox"))
}

/// What the page needs to know. Looks around again now and then while somebody watches.
pub fn view(g: &mut Queue) -> Value {
    let name = g.settings["name"].as_str().map_or_else(device_name, String::from);
    let Some(n) = &mut g.near else { return json!({"on": false, "name": name}) };
    if n.called.elapsed() > Duration::from_secs(12) {
        n.called = Instant::now();
        n.me.call();
    }
    json!({"on": true, "name": name, "peers": n.me.peers().iter().map(crate::share::show).collect::<Vec<_>>(), "ask": n.ask.as_ref().map(|a| &a.1), "vpn": vpn()})
}

pub fn turn(q: &Shared, on: bool) -> Res<()> {
    let mut g = q.lock().unwrap();
    if on == g.near.is_some() {
        return Ok(());
    }
    g.settings["nearby"] = on.into();
    g.save();
    if !on {
        if let Some(n) = g.near.take() {
            n.me.close();
        }
        return Ok(());
    }
    let name = g.settings["name"].as_str().map_or_else(device_name, String::from);
    let (q1, q2) = (q.clone(), q.clone());
    let current: Mutex<(u64, Option<PathBuf>)> = Mutex::default();
    let me = Me::start(&name, Box::new(move |f| ask(&q1, f)), Box::new(move |n| match n {
        News::Begins(f, t) => *current.lock().unwrap() = (begin(&q2, &names(&f.files), t, json!({"from": f.from.name})), None),
        News::Got(p) => current.lock().unwrap().1 = Some(p.into()),
        News::Ends(_, r) => {
            let (id, path) = std::mem::take(&mut *current.lock().unwrap());
            end(&q2, id, r, path);
        }
    }))?.with_quick_share(true);
    g.near = Some(Near { me, called: Instant::now(), ask: None });
    Ok(())
}

fn names(files: &[(String, u64)]) -> String {
    match files {
        [one] => one.0.rsplit('/').next().unwrap_or("").into(),
        // A folder keeps its name
        [first, ..] => match first.0.split_once('/') {
            Some((d, _)) if files.iter().all(|f| f.0.split_once('/').is_some_and(|x| x.0 == d)) => d.into(),
            _ => format!("{} files", files.len()),
        },
        [] => String::new(),
    }
}

/// Puts the question on the screen and waits for the answer.
fn ask(q: &Shared, f: &Offer) -> Option<PathBuf> {
    if let Some(t) = &f.text {
        note(&mut q.lock().unwrap(), t, json!({"from": f.from.name}));
        notify(&format!("{} sent you a message", f.from.name), &t.chars().take(200).collect::<String>());
        return Some(PathBuf::new());
    }
    let (tx, rx) = mpsc::channel();
    let id = {
        let mut g = q.lock().unwrap();
        let dir = PathBuf::from(g.settings["dir"].as_str().unwrap_or("."));
        if f.from.sure && g.settings["known"][&f.from.print].is_string() {
            return Some(dir);
        }
        let id = g.next;
        g.next += 1;
        let total: u64 = f.files.iter().map(|x| x.1).sum();
        let v = json!({"id": id, "from": f.from.name, "sure": f.from.sure, "print": f.from.print, "what": names(&f.files), "count": f.files.len(), "size": total, "pin": f.pin});
        g.near.as_mut()?.ask = Some((id, v, tx));
        id
    };
    notify(&format!("{} wants to send you something", f.from.name), &names(&f.files));
    let yes = rx.recv_timeout(Duration::from_secs(180)).unwrap_or(false);
    let mut g = q.lock().unwrap();
    if let Some(n) = &mut g.near {
        n.ask.take_if(|a| a.0 == id);
    }
    yes.then(|| g.settings["dir"].as_str().unwrap_or(".").into())
}

pub fn answer(g: &mut Queue, id: u64, yes: bool, always: bool) {
    let Some((_, v, tx)) = g.near.as_mut().and_then(|n| n.ask.take_if(|a| a.0 == id)) else { return };
    if yes && always && v["sure"] == true && let Some(p) = v["print"].as_str() {
        g.settings["known"][p] = v["from"].clone();
        g.save();
    }
    let _ = tx.send(yes);
}

/// A new line in the list, kept up to date until `end`.
pub fn begin(q: &Shared, name: &str, t: Arc<Transfer>, more: Value) -> u64 {
    let mut g = q.lock().unwrap();
    let id = g.next;
    g.next += 1;
    let mut i = json!({"id": id, "name": name, "state": "active", "done": 0, "total": t.total, "added": now(), "url": ""});
    more.as_object().into_iter().flatten().for_each(|(k, v)| i[k] = v.clone());
    g.items.push(i);
    watch(q, &mut g, id, t);
    id
}

fn watch(q: &Shared, g: &mut Queue, id: u64, t: Arc<Transfer>) {
    g.moving.insert(id, t.clone());
    let q = q.clone();
    thread::spawn(move || {
        let (mut last, mut at, mut speed) = (t.done.load(SeqCst), Instant::now(), 0.);
        loop {
            thread::sleep(Duration::from_millis(250));
            let mut g = q.lock().unwrap();
            if !g.moving.get(&id).is_some_and(|x| Arc::ptr_eq(x, &t)) {
                return;
            }
            let done = t.done.load(SeqCst);
            let new = done.saturating_sub(last) as f64 / at.elapsed().as_secs_f64();
            speed = if speed == 0. { new } else { speed * 0.7 + new * 0.3 };
            (last, at) = (done, Instant::now());
            if let Some(i) = g.item(id) {
                i["done"] = done.into();
                if let Ok(p) = t.pin.lock() && !p.is_empty() {
                    i["pin"] = json!(*p);
                }
                i["bytes_per_second"] = (speed as u64).into();
                i["seconds_left"] = if speed > 1000. { json!((t.total.saturating_sub(done) as f64 / speed) as u64) } else { Value::Null };
            }
        }
    });
}

pub fn end(q: &Shared, id: u64, r: Result<(), String>, path: Option<PathBuf>) {
    let mut g = q.lock().unwrap();
    let t = g.moving.remove(&id);
    let Some(i) = g.item(id) else { return };
    let (name, to) = (i["name"].as_str().unwrap_or("").to_string(), i["to"].as_str().map(String::from));
    match r {
        Ok(()) => {
            i["state"] = "done".into();
            i["size"] = i["total"].clone();
            i["done"] = i["total"].clone();
            i["finished"] = now().into();
            if let Some(p) = path {
                i["path"] = json!(p);
            }
            g.outs.remove(&id).into_iter().for_each(|o| clear(&o.files));
            match to {
                Some(to) => notify(&format!("Sent to {to}"), &name),
                None => notify("Received", &name),
            }
        }
        Err(e) => {
            i["state"] = "failed".into();
            i["error"] = if t.is_some_and(|t| t.stop.load(SeqCst)) { "Stopped".into() } else { e.into() };
        }
    }
    g.save();
}

fn clear(files: &[Going]) {
    let Some(b) = outbox() else { return };
    files.iter().filter(|f| f.path.starts_with(&b)).for_each(|f| drop(fs::remove_file(&f.path)));
}

/// Forgets a transfer for good: stops it, and empties its place in the outbox.
pub fn drop_it(g: &mut Queue, id: u64) {
    if let Some(t) = g.moving.get(&id) {
        t.stop.store(true, SeqCst);
    }
    if let Some(o) = g.outs.remove(&id) {
        clear(&o.files);
    }
    if let (Some(p), Some(b)) = (g.item(id).filter(|i| i["to"] == "your phone").and_then(|i| i["path"].as_str().map(PathBuf::from)), outbox()) && p.starts_with(&b) {
        let _ = fs::remove_file(p);
    }
}

fn place(key: &str, n: usize) -> Option<PathBuf> {
    // The page makes the key up, so it must not be able to name any other file.
    (key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit())).then(|| outbox().map(|b| b.join(format!("{key}-{n}"))))?
}

fn grown(q: &Shared, key: &str, n: usize) -> Arc<AtomicU64> {
    q.lock().unwrap().staged.entry(format!("{key}-{n}")).or_default().clone()
}

/// One file from the page into the outbox.
pub fn stage(q: &Shared, key: &str, n: usize, body: &mut dyn Read, len: u64) -> Option<()> {
    let p = place(key, n)?;
    fs::create_dir_all(p.parent()?).ok()?;
    let here = grown(q, key, n);
    let r = pour(body, &p, len, |at| here.store(at, SeqCst));
    if r.is_none() {
        here.store(u64::MAX, SeqCst); // whoever waits for the rest should know
    }
    r
}

fn pour(body: &mut dyn Read, to: &Path, len: u64, mut told: impl FnMut(u64)) -> Option<()> {
    let mut f = fs::File::create(to).ok()?;
    let (mut buf, mut at) = (vec![0; 256 << 10], 0);
    while at < len {
        let n = body.read(&mut buf).ok().filter(|n| *n > 0)?;
        f.write_all(&buf[..n]).ok()?;
        at += n as u64;
        told(at);
    }
    Some(())
}

/// A file from a phone's browser, straight into the download folder.
pub fn put(q: &Shared, name: &str, body: &mut dyn Read, len: u64) -> Option<()> {
    let dir = PathBuf::from(q.lock().unwrap().settings["dir"].as_str()?);
    let name = crate::net::clean_name(name);
    let part = dir.join(format!(".{}.{}.part", name.chars().take(60).collect::<String>(), &key().ok()?[..10]));
    let t = Arc::new(Transfer { total: len, ..Default::default() });
    let id = begin(q, &name, t.clone(), json!({"from": "your phone"}));
    let mut body = Halt { body, t: &t };
    let r = pour(&mut body, &part, len, |at| t.done.store(at, SeqCst));
    let to = r.and_then(|_| {
        let to = crate::deliver::free_name(&dir, &name);
        crate::deliver::rename(&part, &to).ok().map(|_| to)
    });
    if to.is_none() {
        let _ = fs::remove_file(&part);
    }
    end(q, id, to.as_ref().map(|_| ()).ok_or("The connection to the phone was lost".into()), to.clone());
    to.map(|_| ())
}

struct Halt<'a> {
    body: &'a mut dyn Read,
    t: &'a Transfer,
}

impl Read for Halt<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        if self.t.stop.load(SeqCst) { Err(std::io::ErrorKind::Interrupted.into()) } else { self.body.read(b) }
    }
}

/// Starts sending: files the page is bringing (`key` and `files`), or ones on this computer (`paths`).
pub fn send(q: &Shared, body: &Value) -> Res<Value> {
    if body["to"] == "link" {
        return linked(q, body);
    }
    if body["to"] == "web" {
        return shelf(q, body);
    }
    let me = q.lock().unwrap().near.as_ref().map(|n| n.me.clone()).ok_or(Fail { code: USAGE, msg: "Turn on nearby devices first".into() })?;
    let to = crate::share::pick(&me, body["to"].as_str().unwrap_or(""), Duration::from_secs(3))?;
    let files = chosen(q, body)?;
    let t = Arc::new(Transfer { total: files.iter().map(|f| f.size).sum(), ..Default::default() });
    let id = begin(q, &title(&files), t.clone(), json!({"to": to.name}));
    go(q, me, id, Out { to, files, pin: body["pin"].as_str().unwrap_or("").into() }, t);
    Ok(json!({"id": id}))
}

fn title(files: &[Going]) -> String {
    names(&files.iter().map(|f| (f.name.clone(), f.size)).collect::<Vec<_>>())
}

/// What is to be sent, wherever it comes from.
fn chosen(q: &Shared, body: &Value) -> Res<Vec<Going>> {
    let mut files = vec![];
    for (n, f) in body["files"].as_array().into_iter().flatten().enumerate() {
        let (key, name) = (body["key"].as_str().unwrap_or(""), f["name"].as_str().unwrap_or("file"));
        let path = place(key, n).ok_or(Fail { code: USAGE, msg: "Unknown files".into() })?;
        files.push(Going::staged(path, name, f["size"].as_u64().unwrap_or(0), f["modified"].as_u64().unwrap_or(0) / 1000, grown(q, key, n)));
    }
    let paths: Vec<PathBuf> = body["paths"].as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect();
    if !paths.is_empty() {
        files.extend(gather(&paths)?);
    }
    if let Some(t) = body["text"].as_str().filter(|t| !t.is_empty()) {
        files.push(Going::text(t)?);
    }
    if files.is_empty() {
        return fail(USAGE, "Choose a file first");
    }
    Ok(files)
}

/// A link for anyone, which works while the app runs and the line in the list is there.
fn linked(q: &Shared, body: &Value) -> Res<Value> {
    let files = chosen(q, body)?;
    let name = q.lock().unwrap().settings["name"].as_str().map_or_else(device_name, String::from);
    let (what, s) = (title(&files), crate::link::Share::new(&name, files)?);
    let id = {
        let mut g = q.lock().unwrap();
        let id = g.next;
        g.next += 1;
        g.items.push(json!({"id": id, "name": what, "state": "active", "done": 0, "size": s.sent.total, "added": now(), "url": "", "link": s.url, "times": 0}));
        g.moving.insert(id, s.sent.clone());
        id
    };
    let (tx, rx) = mpsc::channel();
    let (q1, q2, tx2, link) = (q.clone(), q.clone(), Mutex::new(tx.clone()), s.url.clone());
    thread::spawn(move || {
        let r = s.run(move |n| {
            let mut g = q1.lock().unwrap();
            let Some(i) = g.item(id) else { return };
            match n {
                crate::link::News::Online(on) => {
                    i["away"] = (!on).into();
                    let _ = tx2.lock().unwrap().send(Ok(()));
                }
                crate::link::News::Taken(times) => {
                    i["times"] = times.into();
                    notify("Downloaded from your link", i["name"].as_str().unwrap_or(""));
                }
                crate::link::News::Looked => {}
            }
        });
        clear(&s.files);
        let mut g = q2.lock().unwrap();
        g.moving.remove(&id);
        g.items.retain(|i| i["id"] != id); // a link that does nothing is only in the way
        g.save();
        let _ = tx.send(r);
    });
    match rx.recv_timeout(Duration::from_secs(20)) {
        Ok(Err(f)) => Err(f),
        _ => Ok(json!({"id": id, "link": link})),
    }
}

/// Lays files out for a phone that comes with nothing but a browser.
/// A message in the list. The oldest make room, so nobody can fill it up.
pub fn note(g: &mut Queue, text: &str, more: Value) {
    let old: Vec<Value> = g.items.iter().filter(|i| i["text"].is_string()).map(|i| i["id"].clone()).collect();
    if old.len() >= 50 {
        g.items.retain(|i| i["id"] != old[0]);
    }
    let first: String = text.trim().lines().next().unwrap_or("").chars().take(120).collect();
    let mut i = json!({"id": g.next, "name": first, "text": text, "state": "done", "size": text.len(), "added": now(), "finished": now(), "url": ""});
    more.as_object().into_iter().flatten().for_each(|(k, v)| i[k] = v.clone());
    g.next += 1;
    g.items.push(i);
    g.save();
}

fn shelf(q: &Shared, body: &Value) -> Res<Value> {
    let mut g = q.lock().unwrap();
    if let Some(t) = body["text"].as_str().filter(|t| !t.trim().is_empty() && t.len() <= TEXT) {
        note(&mut g, t, json!({"to": "your phone"}));
    }
    for (n, f) in body["files"].as_array().into_iter().flatten().enumerate() {
        let from = place(body["key"].as_str().unwrap_or(""), n).filter(|p| p.is_file()).ok_or(Fail { code: USAGE, msg: "The file did not arrive".into() })?;
        let name = crate::net::clean_name(f["name"].as_str().unwrap_or("file"));
        // The phone names the file after what it finds here.
        let dir = from.with_extension("d");
        fs::create_dir_all(&dir)?;
        let to = dir.join(&name);
        fs::rename(&from, &to)?;
        let (id, size) = (g.next, fs::metadata(&to)?.len());
        g.next += 1;
        g.items.push(json!({"id": id, "name": name, "state": "done", "size": size, "total": size, "done": size, "added": now(), "finished": now(), "url": "", "to": "your phone", "path": to}));
    }
    g.save();
    Ok(json!({"id": 0}))
}

fn go(q: &Shared, me: Arc<Me>, id: u64, o: Out, t: Arc<Transfer>) {
    let q = q.clone();
    thread::spawn(move || {
        let r = me.send(&o.to, &o.files, &o.pin, &t);
        q.lock().unwrap().outs.insert(id, o);
        end(&q, id, r.map(|_| ()).map_err(|f| f.msg), None);
        let mut g = q.lock().unwrap();
        if g.item(id).is_none() {
            drop_it(&mut g, id); // it was taken off the list meanwhile
        }
    });
}

/// Once more. Between two of us it goes on where it stopped.
pub fn again(q: &Shared, id: u64) -> Res<()> {
    let mut g = q.lock().unwrap();
    let (Some(me), Some(o)) = (g.near.as_ref().map(|n| n.me.clone()), g.outs.remove(&id)) else { return fail(USAGE, "Send it again from the start") };
    let t = Arc::new(Transfer { total: o.files.iter().map(|f| f.size).sum(), ..Default::default() });
    if let Some(i) = g.item(id) {
        i["state"] = "active".into();
        i["error"] = Value::Null;
        i["done"] = 0.into();
    }
    // It may have another address by now.
    let to = me.peers().into_iter().find(|p| p.print == o.to.print).unwrap_or(o.to);
    watch(q, &mut g, id, t.clone());
    drop(g);
    go(q, me, id, Out { to, ..o }, t);
    Ok(())
}
