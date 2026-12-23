//! Links to files on this computer, for anyone with a browser, anywhere.
//!
//! Nothing is uploaded to be kept. A small free relay (link/worker.js) passes pieces on
//! while somebody downloads. Each piece is locked with AES-128-GCM before it leaves, and the
//! key is after the # of the link, a part that browsers never send to any server.
use crate::{app, deliver, fetch::{STOP, throttle}, Opts, nearby::{Going, Transfer, oops, provider}, net::{clean_name, host}, ui::Ui, util::*};
use aws_lc_rs::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned, pki_types::ServerName};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    io::{ErrorKind, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    sync::{Arc, Mutex, atomic::{AtomicU64, Ordering::SeqCst}, mpsc},
    thread,
    time::{Duration, Instant},
};

/// Anybody can run their own: see link/. `SUPERFETCHER_RELAY` chooses it.
fn relay() -> String {
    std::env::var("SUPERFETCHER_RELAY").unwrap_or("https://fetchlink.pages.dev".into()).trim_end_matches('/').into()
}

const LANES: usize = 6;

/// Text that is safe in a link, from random bytes.
fn random(n: usize) -> Res<String> {
    let raw = app::key()?;
    let bytes: Vec<u8> = (0..n).filter_map(|i| u8::from_str_radix(raw.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    Ok(base64(&bytes).trim_end_matches('=').replace('+', "-").replace('/', "_"))
}

struct Lock(LessSafeKey);

impl Lock {
    fn new(text: &str) -> Option<Lock> {
        let key = unbase64(&text.replace('-', "+").replace('_', "/")).filter(|k| k.len() == 16)?;
        Some(Lock(LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key).ok()?)))
    }
    /// `what` is sealed in too, so the relay cannot swap one piece for another.
    fn shut(&self, what: &str, mut b: Vec<u8>) -> Res<Vec<u8>> {
        let mut iv = [0; 12];
        aws_lc_rs::rand::fill(&mut iv).map_err(oops)?;
        let tag = self.0.seal_in_place_separate_tag(Nonce::assume_unique_for_key(iv), Aad::from(what), &mut b).map_err(oops)?;
        Ok([&iv[..], &b, tag.as_ref()].concat())
    }
    fn open(&self, what: &str, b: &[u8]) -> Option<Vec<u8>> {
        let (iv, body) = b.split_at_checked(12)?;
        let mut body = body.to_vec();
        let n = self.0.open_in_place(Nonce::try_assume_unique_for_key(iv).ok()?, Aad::from(what), &mut body).ok()?.len();
        body.truncate(n);
        Some(body)
    }
}

// ---- Sharing

pub enum News {
    /// Somebody opened the page.
    Looked,
    /// Everything has been fetched once more.
    Taken(u64),
    /// Reachable or not.
    Online(bool),
}

pub struct Share {
    pub url: String,
    id: String,
    own: String,
    lock: Lock,
    pub files: Vec<Going>,
    card: String,
    piece: u64,
    pub sent: Arc<Transfer>,
    /// Pieces fetched since the last time all of them were.
    seen: Mutex<HashSet<(usize, u64)>>,
    times: AtomicU64,
    agent: ureq::Agent,
}

impl Share {
    pub fn new(name: &str, files: Vec<Going>) -> Res<Arc<Share>> {
        let (id, key) = (random(8)?.chars().take(10).collect::<String>(), random(16)?);
        let total: u64 = files.iter().map(|f| f.size).sum();
        // Bigger pieces are fewer questions for the relay; smaller ones show progress sooner.
        let piece = if total < 32 << 20 { 1 << 20 } else if total < 512 << 20 { 4 << 20 } else { 8 << 20 };
        let mut card = json!({"from": name, "piece": piece, "files": files.iter().map(|f| json!({"name": f.name, "size": f.size, "modified": f.modified()})).collect::<Vec<_>>()});
        if let [f] = &files[..] && let Some(t) = f.words() {
            card["text"] = t.into();
        }
        let agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_connect(Some(Duration::from_secs(15))).timeout_global(Some(Duration::from_secs(600)))
            .max_idle_connections_per_host(LANES * 2).build().into();
        Ok(Arc::new(Share { url: format!("{}/{id}#{key}", relay()), lock: Lock::new(&key).ok_or_else(|| oops("No key"))?, id, own: random(24)?, files, card: card.to_string(), piece,
            sent: Arc::new(Transfer { total, ..Default::default() }), seen: Mutex::default(), times: AtomicU64::new(0), agent }))
    }

    /// Answers whoever has the link, until `sent.stop`. Comes back by itself when the network does.
    pub fn run(self: &Arc<Self>, tell: impl Fn(News) + Send + Sync + 'static) -> Res<()> {
        let tell = Arc::new(tell);
        let (tx, rx) = mpsc::channel::<(String, String)>();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..LANES * 2 {
            let (me, rx, tell) = (self.clone(), rx.clone(), tell.clone());
            thread::spawn(move || loop {
                let Ok((n, what)) = ({ let r = rx.lock().unwrap(); r.recv() }) else { return };
                if me.sent.stop.load(SeqCst) {
                    return;
                }
                if me.give(&n, &what).is_some() {
                    match what.split_once('.') {
                        None => tell(News::Looked),
                        Some((f, p)) => if let Some(n) = me.counted(f.parse().unwrap_or(0), p.parse().unwrap_or(0)) { tell(News::Taken(n)) },
                    }
                }
            });
        }
        let (mut wait, mut first) = (500, true);
        while !self.sent.stop.load(SeqCst) {
            match Ear::open(&relay(), &self.id, &self.own) {
                Ok(mut ear) => {
                    tell(News::Online(true));
                    (wait, first) = (500, false);
                    while let Ok(m) = ear.next(&self.sent) {
                        if let Some((n, what)) = m.split_once(' ') {
                            let _ = tx.send((n.into(), what.into()));
                        }
                    }
                    if self.sent.stop.load(SeqCst) {
                        break;
                    }
                    tell(News::Online(false));
                }
                Err(e) if first => return Err(e),
                Err(_) => {}
            }
            for _ in 0..wait / 50 {
                if !self.sent.stop.load(SeqCst) { thread::sleep(Duration::from_millis(50)) }
            }
            wait = (wait * 2).min(8000);
        }
        Ok(())
    }

    fn give(&self, n: &str, what: &str) -> Option<()> {
        let body = self.read(what).and_then(|b| self.lock.shut(what, b).ok()).unwrap_or_default();
        let size = body.len();
        let r = self.agent.post(format!("{}/give/{}/{n}", relay(), self.id)).header("Content-Type", "application/octet-stream").send(&body[..]).ok()?;
        (size > 0 && r.status() == 200).then_some(())
    }

    /// What was asked for, if it is still the file that was shared.
    fn read(&self, what: &str) -> Option<Vec<u8>> {
        if what == "card" {
            return Some(self.card.clone().into_bytes());
        }
        let (f, p) = what.split_once('.')?;
        let (f, at) = (self.files.get(f.parse::<usize>().ok()?)?, p.parse::<u64>().ok()?.checked_mul(self.piece)?);
        let mut b = vec![0; self.piece.min(f.size.checked_sub(at).filter(|n| *n > 0)?) as usize];
        f.wait(at + b.len() as u64, &self.sent).ok()?;
        let file = fs::File::open(&f.path).ok()?;
        if f.changed(&file) {
            return None; // half of one and half of another helps nobody
        }
        read_at(&file, &mut b, at).ok()?;
        throttle(b.len());
        Some(b)
    }

    /// Notes a piece that arrived. Some(times) when that was the last one missing.
    fn counted(&self, f: usize, p: u64) -> Option<u64> {
        let mut seen = self.seen.lock().unwrap();
        if seen.insert((f, p)) {
            let n = self.files.get(f).map_or(0, |x| self.piece.min(x.size.saturating_sub(p * self.piece)));
            if self.sent.done.fetch_add(n, SeqCst) + n >= self.sent.total {
                seen.clear();
                self.sent.done.store(0, SeqCst);
                return Some(self.times.fetch_add(1, SeqCst) + 1);
            }
        }
        None
    }
}

trait Both: Read + Write + Send {}
impl<T: Read + Write + Send> Both for T {}

/// The open line on which the relay says what is wanted: just enough of a WebSocket for that.
struct Ear {
    line: Box<dyn Both>,
    got: Vec<u8>,
    heard: Instant,
    asked: Instant,
}

impl Ear {
    fn open(at: &str, id: &str, own: &str) -> Res<Ear> {
        let name = host(at);
        let tls = at.starts_with("https:");
        let (bare, port) = name.rsplit_once(':').and_then(|(h, p)| Some((h, p.parse().ok()?))).unwrap_or((name, if tls { 443 } else { 80 }));
        let away = |_| Fail { code: NETWORK, msg: "The relay for links cannot be reached".into() };
        let mut last = Err(std::io::Error::from(ErrorKind::NotFound));
        for a in (bare, port).to_socket_addrs().map_err(away)? {
            last = TcpStream::connect_timeout(&a, Duration::from_secs(8));
            if last.is_ok() { break }
        }
        let c = last.map_err(away)?;
        c.set_nodelay(true)?;
        c.set_read_timeout(Some(Duration::from_secs(15)))?;
        c.set_write_timeout(Some(Duration::from_secs(15)))?;
        let timer = c.try_clone()?;
        let mut line: Box<dyn Both> = if tls {
            let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            let conf = ClientConfig::builder_with_provider(provider()).with_safe_default_protocol_versions().map_err(oops)?.with_root_certificates(roots).with_no_client_auth();
            Box::new(StreamOwned::new(ClientConnection::new(Arc::new(conf), ServerName::try_from(bare.to_string()).map_err(oops)?).map_err(oops)?, c))
        } else {
            Box::new(c)
        };
        let key = base64(&unbase64(&random(16)?.replace('-', "+").replace('_', "/")).unwrap_or_default());
        write!(line, "GET /host/{id} HTTP/1.1\r\nHost: {name}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\nX-Own: {own}\r\nUser-Agent: superfetcher\r\n\r\n").map_err(away)?;
        line.flush().map_err(away)?;
        let (mut got, mut buf) = (vec![], [0; 2048]);
        let end = loop {
            if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") { break i + 4 }
            let n = line.read(&mut buf).map_err(away)?;
            if n == 0 || got.len() > 16384 { return fail(NETWORK, "The relay for links hung up") }
            got.extend_from_slice(&buf[..n]);
        };
        if !got.starts_with(b"HTTP/1.1 101") {
            let why = String::from_utf8_lossy(&got).lines().next().unwrap_or("").to_string();
            return fail(NETWORK, format!("The relay for links is busy ({}). Try again later", why.trim_start_matches("HTTP/1.1 ")));
        }
        got.drain(..end);
        timer.set_read_timeout(Some(Duration::from_millis(100)))?;
        Ok(Ear { line, got, heard: Instant::now(), asked: Instant::now() })
    }

    fn say(&mut self, kind: u8, b: &[u8]) -> std::io::Result<()> {
        // What a client says must be masked. It protects old proxies, not secrets, so any mask will do.
        let mask = [7, 31, 99, 200];
        let mut f = vec![0x80 | kind, 0x80 | b.len().min(125) as u8];
        f.extend(mask);
        f.extend(b.iter().take(125).enumerate().map(|(i, x)| x ^ mask[i % 4]));
        self.line.write_all(&f)?;
        self.line.flush()
    }

    /// The next thing the relay wants. An error means the line is gone, or we should stop.
    fn next(&mut self, t: &Transfer) -> std::io::Result<String> {
        let gone = || std::io::Error::from(ErrorKind::ConnectionAborted);
        let mut buf = [0; 4096];
        loop {
            if let [kind, len, ..] = self.got[..] {
                let (at, len) = match len & 127 {
                    126 if self.got.len() >= 4 => (4, u16::from_be_bytes([self.got[2], self.got[3]]) as usize),
                    n if n < 126 => (2, n as usize),
                    126 => (4, usize::MAX >> 1),
                    _ => return Err(gone()),
                };
                if self.got.len() >= at + len {
                    let b: Vec<u8> = self.got.drain(..at + len).skip(at).collect();
                    match kind & 15 {
                        1 if b != b"pong" => return String::from_utf8(b).map_err(|_| gone()),
                        8 => return Err(gone()),
                        9 => self.say(10, &b)?,
                        _ => {}
                    }
                    continue;
                }
            }
            if t.stop.load(SeqCst) {
                let _ = self.say(8, &[3, 232]);
                return Err(gone());
            }
            // A line that looks open may have been dead for long, after a nap for example.
            if self.asked.elapsed() > Duration::from_secs(20) {
                if self.heard < self.asked && self.heard.elapsed() > Duration::from_secs(35) {
                    return Err(gone());
                }
                self.asked = Instant::now();
                self.say(1, b"ping")?;
            }
            match self.line.read(&mut buf) {
                Ok(0) => return Err(gone()),
                Ok(n) => {
                    self.got.extend_from_slice(&buf[..n]);
                    self.heard = Instant::now();
                }
                Err(e) if [ErrorKind::WouldBlock, ErrorKind::TimedOut, ErrorKind::Interrupted].contains(&e.kind()) => {}
                Err(e) => return Err(e),
            }
        }
    }
}

// ---- Getting

/// (relay, id, key) if this is one of our links.
fn parts(url: &str) -> Option<(&str, &str, &str)> {
    let (front, key) = url.split_once('#')?;
    let (at, id) = front.rsplit_once('/')?;
    let word = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    // Other sites have links that look like this. Only the relay's own are ours.
    (word(id, 10) && word(key, 22) && at == relay()).then_some((at, id, key))
}

pub fn is(url: &str) -> bool {
    parts(url).is_some()
}

struct Get<'a> {
    at: &'a str,
    id: &'a str,
    lock: Lock,
    agent: ureq::Agent,
    net: AtomicU64,
    away: Mutex<Option<Instant>>,
}

impl Get<'_> {
    /// One piece, however often it takes. `patience`: how long nobody may answer.
    fn piece(&self, what: &str, most: u64, patience: Duration) -> Res<Vec<u8>> {
        let mut wait = 200;
        loop {
            if STOP.load(SeqCst) {
                return fail(PAUSED, "Paused");
            }
            let why = match self.agent.get(format!("{}/get/{}/{what}", self.at, self.id)).call() {
                Ok(mut r) if r.status() == 200 => {
                    let mut b = vec![];
                    let mut body = r.body_mut().with_config().limit(most + 64).reader();
                    let mut buf = vec![0; 64 << 10];
                    loop {
                        match body.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                b.extend_from_slice(&buf[..n]);
                                self.net.fetch_add(n as u64, SeqCst);
                                throttle(n);
                                if STOP.load(SeqCst) {
                                    return fail(PAUSED, "Paused");
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    if let Some(b) = self.lock.open(what, &b) {
                        *self.away.lock().unwrap() = None;
                        return Ok(b);
                    }
                    if b.len() as u64 == most + 28 && what != "card" || what == "card" && !b.is_empty() && wait > 400 {
                        return fail(CORRUPT, "This link is not complete, or somebody changed the file on the way");
                    }
                    "The connection was lost"
                }
                Ok(r) if r.status() == 410 => return fail(NOT_FOUND, "The file was changed or removed on the other computer"),
                Ok(_) => "The computer that shares this is off, or stopped sharing",
                Err(_) => "The relay for links cannot be reached",
            };
            let since = *self.away.lock().unwrap().get_or_insert_with(Instant::now);
            if since.elapsed() > patience {
                return fail(NETWORK, why);
            }
            for _ in 0..wait / 50 {
                if !STOP.load(SeqCst) { thread::sleep(Duration::from_millis(50)) }
            }
            wait = (wait * 2).min(3000);
        }
    }
}

pub fn get(url: &str, o: &Opts, dir: &Path) -> Res<()> {
    let (at, id, key) = parts(url).ok_or_else(|| oops("Not a link of ours"))?;
    let agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_connect(Some(Duration::from_secs(15))).timeout_recv_response(Some(Duration::from_secs(45)))
        .timeout_recv_body(Some(Duration::from_secs(600))).max_idle_connections_per_host(LANES).build().into();
    let g = Get { at, id, lock: Lock::new(key).ok_or_else(|| oops("Not a key"))?, agent, net: AtomicU64::new(0), away: Mutex::default() };
    let card: Value = serde_json::from_slice(&g.piece("card", 8 << 20, Duration::from_secs(5))?).map_err(oops)?;
    if let Some(t) = card["text"].as_str() {
        if o.json { println!("{}", json!({"event": "text", "from": card["from"], "text": t, "size": t.len()})) } else { println!("{t}") }
        return Ok(());
    }
    let size = card["piece"].as_u64().filter(|p| (1 << 16..=8 << 20).contains(p)).ok_or_else(|| oops("This link needs a newer Superfetcher"))?;
    let files: Vec<(String, u64)> = card["files"].as_array().into_iter().flatten().map(|f| (f["name"].as_str().unwrap_or("file").replace('\\', "/"), f["size"].as_u64().unwrap_or(0))).collect();
    if files.is_empty() {
        return fail(NOT_FOUND, "There is nothing in this link");
    }
    // Every part of a name is cleaned: nobody else decides where things go on this computer.
    let clean = |n: &str| n.split('/').filter(|p| !p.is_empty()).map(clean_name).collect::<Vec<_>>();
    let top = clean(&files[0].0).first().cloned().unwrap_or("file".into());
    let together = files.iter().all(|f| { let c = clean(&f.0); c.len() > 1 && c[0] == top });
    let label = if files.len() == 1 { clean(&files[0].0).pop().unwrap_or("file".into()) } else if together { top } else { format!("{} files", files.len()) };

    let shop = deliver::workshop(dir, url)?;
    let hold = deliver::hold(&shop)?;
    let made = shop.join(&label);
    let (mut open, mut used) = (vec![], HashSet::new());
    for (name, len) in &files {
        let p = match files.len() {
            1 => made.clone(),
            _ => clean(name).iter().skip(usize::from(together)).fold(made.clone(), |p, c| p.join(c)),
        };
        // Two names may have become one by cleaning
        let p = if used.insert(p.clone()) { p } else { p.with_file_name(format!("{}-{}", used.len(), p.file_name().unwrap_or_default().to_string_lossy())) };
        fs::create_dir_all(p.parent().unwrap_or(&shop))?;
        let f = fs::OpenOptions::new().create(true).truncate(false).write(true).open(&p)?;
        f.set_len(*len)?;
        open.push(f);
    }
    // Pieces that are here from last time
    let notes = shop.join("pieces.json");
    let done: HashSet<(usize, u64)> = fs::read(&notes).ok().and_then(|b| serde_json::from_slice::<Vec<(usize, u64)>>(&b).ok()).into_iter().flatten().collect();
    let len_of = |f: usize, p: u64| size.min(files[f].1 - p * size);
    let mut todo: Vec<(usize, u64)> = files.iter().enumerate().flat_map(|(f, x)| (0..x.1.div_ceil(size)).map(move |p| (f, p))).filter(|x| !done.contains(x)).collect();
    todo.reverse();
    let (total, had) = (files.iter().map(|f| f.1).sum::<u64>(), done.iter().filter(|x| x.0 < files.len() && x.1 * size < files[x.0].1).map(|x| len_of(x.0, x.1)).sum::<u64>());
    let mut ui = Ui::new(&label, o.json, o.quiet);
    let (todo, done, bad) = (Mutex::new(todo), Mutex::new(done), Mutex::new(None::<Fail>));
    let save = || {
        let all: Vec<_> = done.lock().unwrap().iter().copied().collect();
        open.iter().for_each(|f| drop(f.sync_data()));
        let new = notes.with_extension("new");
        if fs::write(&new, json!(all).to_string()).is_ok() { let _ = fs::rename(new, &notes); }
    };
    g.net.store(0, SeqCst);
    let lanes = match o.connections { 0 => LANES, n => n.min(LANES) };
    thread::scope(|s| {
        let jobs: Vec<_> = (0..lanes).map(|_| s.spawn(|| loop {
            if bad.lock().unwrap().is_some() {
                return;
            }
            let Some((f, p)) = todo.lock().unwrap().pop() else { return };
            let n = len_of(f, p);
            let r = g.piece(&format!("{f}.{p}"), n, Duration::from_secs(300)).and_then(|b| {
                if b.len() as u64 != n { return fail(CORRUPT, "A piece has the wrong size") }
                Ok(write_at(&open[f], &b, p * size)?)
            });
            match r {
                Ok(()) => drop(done.lock().unwrap().insert((f, p))),
                Err(e) => drop(bad.lock().unwrap().get_or_insert(e)),
            }
        })).collect();
        let mut kept = Instant::now();
        while !jobs.iter().all(|j| j.is_finished()) {
            let net = g.net.load(SeqCst);
            ui.progress((had + net).min(total), net, Some(total), lanes);
            if kept.elapsed() > Duration::from_secs(1) {
                save();
                kept = Instant::now();
            }
            thread::sleep(Duration::from_millis(30));
        }
    });
    if let Some(e) = bad.into_inner().unwrap() {
        save();
        if e.code != NOT_FOUND { ui.say("Stopped. Run it again to continue."); }
        return Err(e);
    }
    let _ = fs::remove_file(&notes);
    drop(open);
    drop(hold);
    deliver::hand_over(&mut ui, o, url, &shop, &made, dir, None, g.net.load(SeqCst))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks() {
        let k = Lock::new("AAECAwQFBgcICQoLDA0ODw").unwrap();
        let mut b = k.shut("0.1", b"hello".to_vec()).ok().unwrap();
        assert_eq!(k.open("0.1", &b).unwrap(), b"hello");
        assert!(k.open("0.2", &b).is_none(), "another place");
        b[14] ^= 1;
        assert!(k.open("0.1", &b).is_none(), "changed");
        assert!(k.open("0.1", &[1, 2]).is_none() && Lock::new("short").is_none());
    }

    #[test]
    fn knows_its_links() {
        let r = relay();
        assert!(is(&format!("{r}/AbCd_f-h12#AAECAwQFBgcICQoLDA0ODw")));
        for bad in ["/AbCd_f-h12", "/x#AAECAwQFBgcICQoLDA0ODw", "/a/AbCd_f-h12#AAECAwQFBgcICQoLDA0ODw"] {
            assert!(!is(&format!("{r}{bad}")));
        }
        assert!(!is("https://example.com/AbCd_f-h12#AAECAwQFBgcICQoLDA0ODw"));
    }
}
