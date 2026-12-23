//! Sending files to devices on the same network, and getting them.
//!
//! Speaks LocalSend's open protocol (github.com/localsend/protocol, version 2),
//! so everyone who has LocalSend, on any phone or computer, can already talk to us.
//! Between two Superfetchers a broken transfer goes on where it stopped.
//! Everything is encrypted, and nothing arrives without a yes.
use crate::{app, index::data_dir, util::*};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, ServerConfig, ServerConnection, SignatureScheme, StreamOwned,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, aws_lc_rs, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime}};
use serde_json::{Map, Value, json};
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst}},
    thread,
    time::{Duration, Instant, SystemTime},
};

const PORT: u16 = 53317;
const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
const API: &str = "/api/localsend/v2/";
/// How long a broken transfer may take to come back.
const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    pub name: String,
    pub model: String,
    pub kind: String,
    /// SHA-256 of its certificate.
    pub print: String,
    pub at: SocketAddr,
    pub https: bool,
}

/// Somebody wants to give us files.
pub struct Offer {
    pub from: Peer,
    /// (name, size)
    pub files: Vec<(String, u64)>,
}

/// One transfer, either way. Whoever shows it reads it, and may set `stop`.
#[derive(Default)]
pub struct Transfer {
    pub total: u64,
    pub done: AtomicU64,
    pub stop: AtomicBool,
}

struct Coming {
    path: PathBuf, // under the folder, already made safe
    size: u64,
    token: String,
    part: PathBuf,
    done: bool,
    busy: bool,
}

struct Session {
    id: String,
    from: Peer,
    dir: PathBuf,
    files: HashMap<String, Coming>,
    moved: Instant,
    what: Arc<Transfer>,
}

/// What to do with an offer: a folder to put it in, or no.
type Ask = dyn Fn(&Offer) -> Option<PathBuf> + Send + Sync;
/// Told when an accepted offer begins, with every finished file, and at the end.
type Tell = dyn Fn(News) + Send + Sync;
pub enum News<'a> {
    Begins(&'a Offer, Arc<Transfer>),
    Got(&'a Path),
    Ends(&'a Peer, Result<(), String>),
}

/// This device on the network.
pub struct Me {
    pub name: String,
    pub port: u16,
    print: String,
    tls: Arc<ServerConfig>,
    peers: Mutex<Vec<(Peer, Instant)>>,
    session: Mutex<Option<Session>>,
    /// Somebody is being asked right now.
    asking: AtomicBool,
    open: AtomicBool,
    ask: Box<Ask>,
    tell: Box<Tell>,
}

fn oops(e: impl std::fmt::Display) -> Fail {
    Fail { code: NETWORK, msg: e.to_string() }
}

/// This device's certificate, made once. Its fingerprint is how others know it again.
fn identity() -> Res<(CertificateDer<'static>, PrivatePkcs8KeyDer<'static>)> {
    let place = data_dir().map(|d| d.join("nearby.json"));
    if let Some(v) = place.as_ref().and_then(|p| fs::read(p).ok()).and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        && let (Some(c), Some(k)) = (v["cert"].as_str().and_then(unbase64), v["key"].as_str().and_then(unbase64))
    {
        return Ok((c.into(), k.into()));
    }
    let key = rcgen::KeyPair::generate().map_err(oops)?;
    let mut p = rcgen::CertificateParams::new(vec![]).map_err(oops)?;
    p.distinguished_name.push(rcgen::DnType::CommonName, "Superfetcher");
    p.not_before = rcgen::date_time_ymd(2020, 1, 1);
    p.not_after = rcgen::date_time_ymd(2120, 1, 1);
    let cert = p.self_signed(&key).map_err(oops)?;
    if let Some(p) = place {
        let _ = p.parent().map(fs::create_dir_all);
        app::write_private(&p, &json!({"cert": base64(cert.der()), "key": base64(&key.serialize_der())}).to_string())?;
    }
    Ok((cert.der().clone(), key.serialize_der().into()))
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(aws_lc_rs::default_provider())
}

fn print_of(cert: &[u8]) -> String {
    let mut h = Sha::new();
    h.update(cert);
    h.hex()
}

pub fn device_name() -> String {
    let read = |p: &str| fs::read_to_string(p).ok();
    ["COMPUTERNAME", "SUPERFETCHER_NAME"].iter().rev().find_map(|k| std::env::var(k).ok())
        .or_else(|| read("/etc/hostname"))
        .or_else(|| String::from_utf8(std::process::Command::new("hostname").output().ok()?.stdout).ok())
        .map(|n| n.trim().trim_end_matches(".local").to_string()).filter(|n| !n.is_empty()).unwrap_or("Superfetcher".into())
}

/// This computer's own addresses on local networks.
fn addresses() -> Vec<Ipv4Addr> {
    use network_interface::{Addr, NetworkInterface, NetworkInterfaceConfig};
    NetworkInterface::show().unwrap_or_default().into_iter().flat_map(|i| i.addr).filter_map(|a| match a {
        Addr::V4(a) if !a.ip.is_loopback() && !a.ip.is_unspecified() => Some(a.ip),
        _ => None,
    }).collect()
}

impl Me {
    /// Becomes visible, listens, and calls out to the others.
    pub fn start(name: &str, ask: Box<Ask>, tell: Box<Tell>) -> Res<Arc<Me>> {
        let (cert, key) = identity()?;
        let print = print_of(&cert);
        let tls = ServerConfig::builder_with_provider(provider()).with_safe_default_protocol_versions().map_err(oops)?
            .with_no_client_auth().with_single_cert(vec![cert], key.into()).map_err(oops)?;
        // LocalSend itself may be running here. Then we take another port, and say so.
        let l = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT)).or_else(|_| TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)))?;
        let me = Arc::new(Me {
            name: name.into(), port: l.local_addr()?.port(), print, tls: Arc::new(tls), peers: Mutex::default(), session: Mutex::default(),
            asking: AtomicBool::new(false), open: AtomicBool::new(true), ask, tell,
        });
        l.set_nonblocking(true)?;
        let m = me.clone();
        thread::spawn(move || {
            static LIVE: AtomicUsize = AtomicUsize::new(0);
            while m.open.load(SeqCst) {
                match l.accept() {
                    Ok((c, _)) if LIVE.load(SeqCst) < 64 => {
                        let _ = c.set_nonblocking(false);
                        let m = m.clone();
                        LIVE.fetch_add(1, SeqCst);
                        thread::spawn(move || {
                            m.serve(c);
                            LIVE.fetch_sub(1, SeqCst);
                        });
                    }
                    Ok(_) => {}
                    Err(_) => thread::sleep(Duration::from_millis(20)),
                }
            }
        });
        me.listen();
        me.call();
        Ok(me)
    }

    pub fn close(&self) {
        self.open.store(false, SeqCst);
    }

    fn card(&self) -> Value {
        json!({"alias": self.name, "version": "2.0", "deviceModel": "Superfetcher", "deviceType": "desktop",
            "fingerprint": self.print, "port": self.port, "protocol": "https", "download": false})
    }

    /// Everyone seen lately, newest first.
    pub fn peers(&self) -> Vec<Peer> {
        let mut p = self.peers.lock().unwrap();
        p.retain(|x| x.1.elapsed() < Duration::from_secs(60));
        p.iter().rev().map(|x| x.0.clone()).collect()
    }

    fn met(&self, card: &Value, ip: IpAddr) -> Option<Peer> {
        let p = peer(card, ip)?;
        if p.print == self.print {
            return None;
        }
        let mut all = self.peers.lock().unwrap();
        // The same device may be on Wi-Fi and cable at once; the first address that worked stays.
        if let Some(old) = all.iter_mut().find(|o| o.0.print == p.print) {
            if old.1.elapsed() > Duration::from_secs(20) {
                old.0.at = p.at;
            }
            old.1 = Instant::now();
        } else if all.len() < 200 {
            all.push((p.clone(), Instant::now()));
        }
        Some(p)
    }

    /// Hears the others call.
    fn listen(self: &Arc<Self>) {
        let Ok(s) = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)) else { return };
        let _ = s.set_reuse_address(true); // LocalSend may be listening as well
        #[cfg(all(unix, not(target_os = "solaris")))]
        let _ = s.set_reuse_port(true);
        if s.bind(&SockAddr::from(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, PORT))).is_err() {
            return; // the search by address still finds everyone
        }
        for a in addresses() {
            let _ = s.join_multicast_v4(&GROUP, &a);
        }
        let s: UdpSocket = s.into();
        let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
        let me = self.clone();
        thread::spawn(move || {
            let mut buf = [0; 4096];
            while me.open.load(SeqCst) {
                let Ok((n, from)) = s.recv_from(&mut buf) else { continue };
                let Ok(v) = serde_json::from_slice::<Value>(&buf[..n]) else { continue };
                if let Some(p) = me.met(&v, from.ip())
                    && v["announce"] == true
                {
                    let me = me.clone();
                    thread::spawn(move || {
                        if talk(&p, "register", &me.card(), Duration::from_secs(3)).is_err() {
                            me.shout(false);
                        }
                    });
                }
            }
        });
    }

    fn shout(&self, announce: bool) {
        let mut v = self.card();
        v["announce"] = announce.into();
        for a in addresses() {
            if let Ok(s) = UdpSocket::bind((a, 0)) {
                let _ = s.send_to(v.to_string().as_bytes(), (GROUP, PORT));
            }
        }
    }

    /// Asks who is there. Many routers drop such calls, so if nobody
    /// answers, every address of the network is asked by itself.
    pub fn call(self: &Arc<Self>) {
        let me = self.clone();
        thread::spawn(move || {
            for wait in [0, 100, 500] {
                thread::sleep(Duration::from_millis(wait));
                me.shout(true);
            }
            thread::sleep(Duration::from_millis(500));
            if me.peers().is_empty() {
                me.search();
            }
        });
    }

    fn search(self: &Arc<Self>) {
        let mine = addresses();
        // Only home-like networks: private addresses, and the 254 around ours.
        let all: Vec<Ipv4Addr> = mine.iter().filter(|a| a.is_private() || a.is_link_local()).take(3)
            .flat_map(|a| { let o = a.octets(); (1..255).map(move |n| Ipv4Addr::new(o[0], o[1], o[2], n)) }).filter(|a| !mine.contains(a)).collect();
        let all = Arc::new(Mutex::new(all));
        for _ in 0..48 {
            let (me, all) = (self.clone(), all.clone());
            thread::spawn(move || {
                while let Some(ip) = { let x = all.lock().unwrap().pop(); x }
                    && me.open.load(SeqCst)
                {
                    let _ = me.find((ip, PORT).into());
                }
            });
        }
    }

    /// The device at this address.
    pub fn find(&self, at: SocketAddr) -> Res<Peer> {
        let mut last = Fail { code: NETWORK, msg: format!("Nobody answers at {}", at.ip()) };
        for https in [true, false] {
            let p = Peer { name: String::new(), model: String::new(), kind: String::new(), print: String::new(), at, https };
            match talk(&p, "register", &self.card(), Duration::from_millis(700)) {
                Ok((200, mut v, print)) => {
                    v["port"] = at.port().into();
                    v["protocol"] = if https { "https" } else { "http" }.into();
                    if https {
                        v["fingerprint"] = print.into();
                    }
                    if let Some(p) = self.met(&v, at.ip()) {
                        return Ok(p);
                    }
                }
                Err(f) if f.code == NOT_FOUND => return Err(last), // nothing listens there
                Err(f) => last = f,
                _ => {}
            }
        }
        Err(last)
    }

    fn serve(&self, c: TcpStream) -> Option<()> {
        let ip = c.peer_addr().ok()?.ip();
        let _ = c.set_read_timeout(Some(Duration::from_secs(20)));
        let _ = c.set_write_timeout(Some(Duration::from_secs(20)));
        let _ = c.set_nodelay(true);
        let mut r = BufReader::with_capacity(256 << 10, StreamOwned::new(ServerConnection::new(self.tls.clone()).ok()?, c));
        let (line, head) = head(&mut r)?;
        let mut w = line.split(' ');
        let (method, target) = (w.next()?, w.next()?);
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let q: HashMap<&str, String> = query.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (k, percent_decode(v))).collect();
        let long = head.get("content-length").and_then(|l| l.parse::<u64>().ok());
        let what = path.strip_prefix(API).unwrap_or("");
        if method == "POST" && what == "upload" {
            let mut body: Box<dyn Read> = if head.get("transfer-encoding").is_some_and(|t| t.contains("chunked")) { Box::new(Chunks { r: &mut r, left: 0, over: false }) } else { Box::new((&mut r).take(long?)) };
            let code = self.take(&q, ip, &mut body);
            drop(body);
            return reply(r.get_mut(), code, None);
        }
        let mut body = vec![];
        if head.get("transfer-encoding").is_some_and(|t| t.contains("chunked")) {
            Chunks { r: &mut r, left: 0, over: false }.take(4 << 20).read_to_end(&mut body).ok()?;
        } else {
            (&mut r).take(long.unwrap_or(0).min(4 << 20)).read_to_end(&mut body).ok()?;
        }
        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let (code, answer) = match (method, what) {
            ("GET", "info") => (200, Some(self.card())),
            ("POST", "register") => {
                self.met(&body, ip);
                (200, Some(self.card()))
            }
            ("POST", "prepare-upload") => self.offered(&body, ip),
            ("POST", "cancel") => {
                let s = self.session.lock().unwrap().take_if(|s| s.from.at.ip() == ip && q.get("sessionId").is_none_or(|i| *i == s.id));
                if let Some(s) = s {
                    s.what.stop.store(true, SeqCst);
                    s.files.values().for_each(|f| drop(fs::remove_file(&f.part)));
                    (self.tell)(News::Ends(&s.from, Err(format!("{} cancelled", s.from.name))));
                }
                (200, None)
            }
            // Ours only: how much of this file arrived before the line broke?
            ("GET", "have") => {
                let mut g = self.session.lock().unwrap();
                match g.as_mut().filter(|s| s.from.at.ip() == ip && q.get("sessionId") == Some(&s.id)).and_then(|s| { s.moved = Instant::now(); s.files.get(q.get("fileId")?) }).filter(|f| q.get("token") == Some(&f.token)) {
                    Some(f) => (200, Some(json!({"bytes": if f.done { f.size } else { fs::metadata(&f.part).map_or(0, |m| m.len()) }}))),
                    None => (403, None),
                }
            }
            _ => (404, None),
        };
        reply(r.get_mut(), code, answer)
    }

    fn offered(&self, body: &Value, ip: IpAddr) -> (u16, Option<Value>) {
        let Some(from) = peer(&body["info"], ip) else { return (400, None) };
        let Some(files) = body["files"].as_object().filter(|f| !f.is_empty()) else { return (400, None) };
        let mut list = vec![];
        for (id, f) in files {
            let (Some(name), Some(size)) = (f["fileName"].as_str().and_then(safe), f["size"].as_u64()) else { return (400, None) };
            // The same file from the same device goes on where it stopped, even days later.
            let mark = print_of(format!("{}\n{}\n{size}\n{}", from.print, name.display(), f["metadata"]["modified"]).as_bytes());
            list.push((id.clone(), name, size, mark));
        }
        // One at a time, but a transfer that has died does not block the next.
        if self.asking.swap(true, SeqCst) {
            return (409, None);
        }
        let r = self.decide(from, list);
        self.asking.store(false, SeqCst);
        r
    }

    fn decide(&self, from: Peer, list: Vec<(String, PathBuf, u64, String)>) -> (u16, Option<Value>) {
        {
            let mut g = self.session.lock().unwrap();
            if g.as_ref().is_some_and(|s| s.moved.elapsed() < if s.from.at.ip() == from.at.ip() { Duration::from_secs(3) } else { PATIENCE }) {
                return (409, None);
            }
            if let Some(s) = g.take() {
                (self.tell)(News::Ends(&s.from, Err("The connection was lost".into())));
            }
        }
        let offer = Offer { files: list.iter().map(|f| (f.1.to_string_lossy().into_owned(), f.2)).collect(), from: from.clone() };
        let Some(dir) = (self.ask)(&offer) else { return (403, None) };
        let ours = from.model == "Superfetcher";
        let (mut files, mut tokens, mut have) = (HashMap::new(), Map::new(), Map::new());
        let Ok(id) = app::key() else { return (500, None) };
        let what = Arc::new(Transfer { total: list.iter().map(|f| f.2).sum(), ..Default::default() });
        for (fid, path, size, mark) in list {
            let Ok(token) = app::key() else { return (500, None) };
            let name = path.file_name().unwrap_or_default().to_string_lossy().chars().take(60).collect::<String>();
            let part = dir.join(format!(".{name}.{}.part", &mark[..10]));
            if ours && let Ok(m) = fs::metadata(&part) && m.len() <= size {
                have.insert(fid.clone(), m.len().into());
                what.done.fetch_add(m.len(), SeqCst);
            } else {
                let _ = fs::remove_file(&part);
            }
            tokens.insert(fid.clone(), token.clone().into());
            files.insert(fid, Coming { path, size, token, part, done: false, busy: false });
        }
        (self.tell)(News::Begins(&offer, what.clone()));
        *self.session.lock().unwrap() = Some(Session { id: id.clone(), from, dir, files, moved: Instant::now(), what });
        let mut v = json!({"sessionId": id, "files": tokens});
        if ours {
            v["have"] = have.into();
        }
        (200, Some(v))
    }

    /// One file comes in.
    fn take(&self, q: &HashMap<&str, String>, ip: IpAddr, body: &mut dyn Read) -> u16 {
        let get = |k: &str| q.get(k).cloned().unwrap_or_default();
        let (sid, fid, from) = (get("sessionId"), get("fileId"), get("from").parse::<u64>().unwrap_or(0));
        let (part, size, what) = {
            let mut g = self.session.lock().unwrap();
            let Some(s) = g.as_mut().filter(|s| s.id == sid && s.from.at.ip() == ip) else { return 403 };
            let what = s.what.clone();
            let Some(f) = s.files.get_mut(&fid).filter(|f| f.token == get("token")) else { return 403 };
            if f.done || f.busy {
                return 409;
            }
            f.busy = true;
            (f.part.clone(), f.size, what)
        };
        let r = (|| -> Result<(), String> {
            let _ = part.parent().map(fs::create_dir_all);
            let mut f = fs::OpenOptions::new().write(true).create(true).truncate(false).open(&part).map_err(|e| e.to_string())?;
            let had = f.metadata().map_err(|e| e.to_string())?.len();
            if from > had {
                return Err("It would leave a gap".into());
            }
            f.set_len(from).and_then(|_| f.seek(SeekFrom::Start(from))).map_err(|e| e.to_string())?;
            what.done.fetch_sub((had - from).min(what.done.load(SeqCst)), SeqCst);
            let (mut buf, mut at, mut told) = (vec![0; 256 << 10], from, Instant::now());
            loop {
                let n = body.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                if what.stop.load(SeqCst) {
                    return Err("Stopped".into());
                }
                at += n as u64;
                if at > size {
                    return Err("More arrived than was promised".into());
                }
                f.write_all(&buf[..n]).map_err(|e| if e.kind() == std::io::ErrorKind::StorageFull { "The disk is full".into() } else { e.to_string() })?;
                what.done.fetch_add(n as u64, SeqCst);
                if told.elapsed() > Duration::from_millis(500) {
                    told = Instant::now();
                    self.session.lock().unwrap().as_mut().map(|s| s.moved = told);
                }
            }
            if at < size { Err("The connection closed early".into()) } else { Ok(()) }
        })();
        let mut g = self.session.lock().unwrap();
        let Some(s) = g.as_mut().filter(|s| s.id == sid) else { return 403 };
        s.moved = Instant::now();
        let (ours, dir) = (s.from.model == "Superfetcher", s.dir.clone());
        let Some(f) = s.files.get_mut(&fid) else { return 403 };
        f.busy = false;
        if let Err(why) = r {
            if ours && !what.stop.load(SeqCst) && why != "The disk is full" {
                return 500; // the rest may still come
            }
            let from = s.from.clone();
            s.files.values().filter(|_| !ours).for_each(|f| drop(fs::remove_file(&f.part)));
            *g = None;
            drop(g);
            (self.tell)(News::Ends(&from, Err(why)));
            return 500;
        }
        let folder = dir.join(f.path.parent().unwrap_or(Path::new("")));
        let to = crate::deliver::free_name(&folder, &f.path.file_name().unwrap_or_default().to_string_lossy());
        if fs::create_dir_all(&folder).is_err() || crate::deliver::rename(&f.part, &to).is_err() {
            return 500;
        }
        f.done = true;
        let over = s.files.values().all(|f| f.done).then(|| s.from.clone());
        if over.is_some() {
            *g = None;
        }
        drop(g);
        (self.tell)(News::Got(&to));
        if let Some(p) = over {
            (self.tell)(News::Ends(&p, Ok(())));
        }
        200
    }

    /// Sends files and folders, and returns once the other side has them all.
    pub fn send(&self, to: &Peer, what: &[PathBuf], pin: &str, t: &Transfer) -> Res<usize> {
        let files = gather(what)?;
        let list: Map<String, Value> = files.iter().enumerate().map(|(i, f)| {
            let id = format!("f{i}");
            (id.clone(), json!({"id": id, "fileName": f.name, "size": f.size, "fileType": kind(&f.name), "metadata": {"modified": f.modified}}))
        }).collect();
        let ask = json!({"info": self.card(), "files": list});
        let path = if pin.is_empty() { "prepare-upload".into() } else { format!("prepare-upload?pin={}", percent(pin)) };
        // A person has to say yes, which takes as long as it takes.
        let (code, v, _) = talk(to, &path, &ask, Duration::from_secs(600))?;
        match code {
            200 => {}
            204 => return Ok(files.len()),
            401 => return fail(USAGE, format!("{} wants a PIN: add --pin", to.name)),
            403 => return fail(PAUSED, format!("{} said no", to.name)),
            409 => return fail(NETWORK, format!("{} is busy with another transfer", to.name)),
            429 => return fail(NETWORK, "Too many wrong PINs. Wait a little"),
            c => return fail(NETWORK, format!("{} answered {c}", to.name)),
        }
        let sid = v["sessionId"].as_str().unwrap_or("").to_string();
        let ours = v["have"].is_object();
        let next = AtomicUsize::new(0);
        let trouble: Mutex<Option<Fail>> = Mutex::default();
        // Small files spend their time on greetings, so a few go at once.
        thread::scope(|s| {
            for _ in 0..files.len().min(4) {
                s.spawn(|| {
                    while let Some((i, f)) = { let i = next.fetch_add(1, SeqCst); files.get(i).map(|f| (i, f)) }
                        && trouble.lock().unwrap().is_none()
                    {
                        let id = format!("f{i}");
                        // They may have chosen only some of the files.
                        let Some(token) = v["files"][&id].as_str() else { continue };
                        let key = format!("sessionId={}&fileId={id}&token={}", percent(&sid), percent(token));
                        let mut from = v["have"][&id].as_u64().unwrap_or(0);
                        t.done.fetch_add(from, SeqCst);
                        let mut last = Instant::now();
                        loop {
                            let before = t.done.load(SeqCst);
                            let Err(e) = upload(to, &key, f, from, t) else { break };
                            if t.done.load(SeqCst) > before + (1 << 20) {
                                last = Instant::now();
                            }
                            if !ours || t.stop.load(SeqCst) || e.code != NETWORK || last.elapsed() > PATIENCE {
                                trouble.lock().unwrap().get_or_insert(e);
                                return;
                            }
                            thread::sleep(Duration::from_millis(400));
                            if let Ok((200, v, _)) = get(to, &format!("have?{key}")) {
                                let have = v["bytes"].as_u64().unwrap_or(0);
                                if have >= f.size && f.size > 0 {
                                    break; // only its thanks got lost
                                }
                                from = have;
                            }
                        }
                    }
                });
            }
        });
        if let Some(e) = trouble.into_inner().unwrap() {
            let _ = talk(to, &format!("cancel?sessionId={}", percent(&sid)), &Value::Null, Duration::from_secs(3));
            return Err(e);
        }
        Ok(v["files"].as_object().map_or(0, |f| f.len()))
    }
}

struct Going {
    path: PathBuf,
    name: String,
    size: u64,
    modified: String,
}

/// Files, and everything in folders, with the names they get on the other side.
fn gather(what: &[PathBuf]) -> Res<Vec<Going>> {
    fn walk(p: &Path, name: String, out: &mut Vec<Going>) -> Res<()> {
        let m = fs::metadata(p).map_err(|_| Fail { code: NOT_FOUND, msg: format!("There is no {}", p.display()) })?;
        if m.is_dir() {
            let mut all: Vec<_> = fs::read_dir(p)?.flatten().filter(|e| !e.path().is_symlink()).collect();
            all.sort_by_key(|e| e.file_name());
            for e in all {
                walk(&e.path(), format!("{name}/{}", e.file_name().to_string_lossy()), out)?;
            }
        } else if m.is_file() {
            let secs = m.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            out.push(Going { path: p.into(), name, size: m.len(), modified: date(secs) });
        }
        Ok(())
    }
    let mut out = vec![];
    for p in what {
        let full = fs::canonicalize(p).map_err(|_| Fail { code: NOT_FOUND, msg: format!("There is no {}", p.display()) })?;
        walk(&full, full.file_name().unwrap_or_default().to_string_lossy().into_owned(), &mut out)?;
    }
    if out.is_empty() { fail(NOT_FOUND, "There are no files in there") } else { Ok(out) }
}

pub fn total(what: &[PathBuf]) -> Res<(usize, u64)> {
    gather(what).map(|f| (f.len(), f.iter().map(|f| f.size).sum()))
}

/// Seconds since 1970 as 2026-12-23T08:15:00Z.
fn date(secs: u64) -> String {
    let (days, s) = ((secs / 86400) as i64 + 719468, secs % 86400);
    let era = days / 146097;
    let doe = days - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", yoe + era * 400 + i64::from(m <= 2), s / 3600, s / 60 % 60, s % 60)
}

/// A name from outside, kept inside our folder: no "..", no roots, nothing hidden on top.
fn safe(name: &str) -> Option<PathBuf> {
    let mut p = PathBuf::new();
    for c in Path::new(&name.replace('\\', "/")).components() {
        match c {
            Component::Normal(n) => p.push(crate::net::clean_name(n.to_str()?)),
            Component::CurDir | Component::RootDir => {}
            _ => return None,
        }
    }
    (p.file_name().is_some() && p.components().count() <= 32).then_some(p)
}

fn kind(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "apk" => "application/vnd.android.package-archive",
        _ => "application/octet-stream",
    }
}

fn peer(v: &Value, ip: IpAddr) -> Option<Peer> {
    // Names come from strangers and are shown on screen.
    let text = |k: &str| v[k].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(60).collect::<String>();
    let name = Some(text("alias")).filter(|n| !n.is_empty())?;
    Some(Peer {
        name, model: text("deviceModel"), kind: text("deviceType"), print: v["fingerprint"].as_str()?.chars().take(128).collect::<String>().to_lowercase(),
        at: (ip, v["port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(PORT)).into(), https: v["protocol"] != "http",
    })
}

fn percent(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

// ---- The little HTTP this needs ----

fn head(r: &mut impl BufRead) -> Option<(String, HashMap<String, String>)> {
    let mut r = r.take(32 << 10);
    let (mut line, mut first, mut all) = (String::new(), String::new(), HashMap::new());
    loop {
        line.clear();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let l = line.trim_end();
        if l.is_empty() {
            return Some((first, all));
        }
        if first.is_empty() {
            first = l.into();
        } else if let Some((k, v)) = l.split_once(':') {
            all.insert(k.trim().to_ascii_lowercase(), v.trim().into());
        }
    }
}

fn reply(w: &mut impl Write, code: u16, v: Option<Value>) -> Option<()> {
    let body = v.map_or(String::new(), |v| v.to_string());
    let kind = if body.is_empty() { "" } else { "Content-Type: application/json; charset=utf-8\r\n" };
    write!(w, "HTTP/1.1 {code} {}\r\n{kind}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", if code < 300 { "OK" } else { "No" }, body.len()).ok()?;
    w.flush().ok()
}

/// A body whose length is told piece by piece.
struct Chunks<R> {
    r: R,
    left: u64,
    over: bool,
}

impl<R: BufRead> Read for Chunks<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let bad = || std::io::Error::from(std::io::ErrorKind::InvalidData);
        let mut line = String::new();
        while self.left == 0 && !self.over {
            line.clear();
            if (&mut self.r).take(1024).read_line(&mut line)? == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            let l = line.trim();
            if l.is_empty() {
                continue; // the end of the piece before
            }
            self.left = u64::from_str_radix(l.split(';').next().unwrap_or(""), 16).map_err(|_| bad())?;
            self.over = self.left == 0;
        }
        if self.over {
            return Ok(0);
        }
        let n = buf.len().min(self.left as usize);
        let n = self.r.read(&mut buf[..n])?;
        self.left -= n as u64;
        Ok(n)
    }
}

/// Accepts any certificate, because these are home-made. Whose it is is checked right after, by its fingerprint.
#[derive(Debug)]
struct Homemade(Arc<CryptoProvider>);

impl ServerCertVerifier for Homemade {
    fn verify_server_cert(&self, _: &CertificateDer, _: &[CertificateDer], _: &ServerName, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

trait Line: Read + Write + Send {}
impl<T: Read + Write + Send> Line for T {}

/// A connection to a device, and the fingerprint it proved to have.
fn connect(p: &Peer, patience: Duration) -> Res<(Box<dyn Line>, String)> {
    let c = TcpStream::connect_timeout(&p.at, patience.min(Duration::from_secs(5))).map_err(|_| Fail { code: NOT_FOUND, msg: format!("{} does not answer", if p.name.is_empty() { p.at.ip().to_string() } else { p.name.clone() }) })?;
    let _ = c.set_read_timeout(Some(patience));
    let _ = c.set_write_timeout(Some(Duration::from_secs(20)));
    let _ = c.set_nodelay(true);
    if !p.https {
        return Ok((Box::new(c), String::new()));
    }
    static TLS: std::sync::OnceLock<Arc<ClientConfig>> = std::sync::OnceLock::new();
    let tls = TLS.get_or_init(|| {
        let v = provider();
        Arc::new(ClientConfig::builder_with_provider(v.clone()).with_safe_default_protocol_versions().unwrap()
            .dangerous().with_custom_certificate_verifier(Arc::new(Homemade(v))).with_no_client_auth())
    });
    let mut s = StreamOwned::new(ClientConnection::new(tls.clone(), ServerName::IpAddress(p.at.ip().into())).map_err(oops)?, c);
    while s.conn.is_handshaking() {
        s.conn.complete_io(&mut s.sock).map_err(oops)?;
    }
    let print = s.conn.peer_certificates().and_then(|c| c.first()).map_or(String::new(), |c| print_of(c));
    if !p.print.is_empty() && p.print != print {
        return fail(CORRUPT, format!("Something else answers in place of {}. Nothing was sent", p.name));
    }
    Ok((Box::new(s), print))
}

fn answer(s: Box<dyn Line>) -> Res<(u16, Value)> {
    let mut r = BufReader::new(s);
    let (line, h) = head(&mut r).ok_or(Fail { code: NETWORK, msg: "The connection was lost".into() })?;
    let code = line.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let mut body = vec![];
    let _ = if h.get("transfer-encoding").is_some_and(|t| t.contains("chunked")) {
        Chunks { r: &mut r, left: 0, over: false }.take(4 << 20).read_to_end(&mut body)
    } else {
        r.take(h.get("content-length").and_then(|l| l.parse().ok()).unwrap_or(0).min(4 << 20)).read_to_end(&mut body)
    };
    Ok((code, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

/// Asks a device something. Returns the code, the answer, and its fingerprint.
fn talk(p: &Peer, what: &str, body: &Value, patience: Duration) -> Res<(u16, Value, String)> {
    let (mut s, print) = connect(p, patience)?;
    let body = if body.is_null() { String::new() } else { body.to_string() };
    write!(s, "POST {API}{what} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", p.at, body.len()).and_then(|_| s.flush())?;
    answer(s).map(|(c, v)| (c, v, print))
}

fn get(p: &Peer, what: &str) -> Res<(u16, Value, String)> {
    let (mut s, print) = connect(p, Duration::from_secs(5))?;
    write!(s, "GET {API}{what} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", p.at).and_then(|_| s.flush())?;
    answer(s).map(|(c, v)| (c, v, print))
}

fn upload(p: &Peer, key: &str, f: &Going, from: u64, t: &Transfer) -> Res<()> {
    let lost = |_| Fail { code: NETWORK, msg: format!("The connection to {} was lost", p.name) };
    let mut src = fs::File::open(&f.path)?;
    src.seek(SeekFrom::Start(from))?;
    let (mut s, _) = connect(p, Duration::from_secs(30)).map_err(|e| Fail { code: if e.code == NOT_FOUND { NETWORK } else { e.code }, ..e })?;
    let tail = if from > 0 { format!("&from={from}") } else { String::new() };
    write!(s, "POST {API}upload?{key}{tail} HTTP/1.1\r\nHost: {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", p.at, kind(&f.name), f.size - from).map_err(lost)?;
    let (mut buf, mut left) = (vec![0; 256 << 10], f.size - from);
    while left > 0 {
        if t.stop.load(SeqCst) || crate::fetch::STOP.load(SeqCst) {
            return fail(PAUSED, "Stopped");
        }
        let n = src.read(&mut buf[..(256 << 10).min(left) as usize])?;
        if n == 0 {
            return fail(DISK, format!("{} got shorter while it was sent", f.name));
        }
        if s.write_all(&buf[..n]).is_err() {
            // They may have said why before they hung up.
            return fail(NETWORK, format!("The connection to {} was lost", p.name));
        }
        left -= n as u64;
        t.done.fetch_add(n as u64, SeqCst);
        crate::fetch::throttle(n);
    }
    s.flush().map_err(lost)?;
    match answer(s)?.0 {
        200 | 204 => Ok(()),
        403 => fail(PAUSED, format!("{} stopped it", p.name)),
        409 => fail(NETWORK, "Busy"), // it has not noticed yet that the old connection is gone
        500 => fail(NETWORK, format!("{} could not save {}", p.name, f.name)),
        c => fail(CORRUPT, format!("{} answered {c} to {}", p.name, f.name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_inside() {
        assert_eq!(safe("a/b.txt"), Some(PathBuf::from("a/b.txt")));
        assert_eq!(safe("/etc/passwd"), Some(PathBuf::from("etc/passwd")));
        for bad in ["../x", "a/../../x", "a\\..\\..\\x", "", "/"] {
            assert_eq!(safe(bad), None, "{bad}");
        }
    }

    #[test]
    fn dates() {
        assert_eq!(date(0), "1970-01-01T00:00:00Z");
        assert_eq!(date(1798013700), "2026-12-23T08:15:00Z");
    }

    #[test]
    fn chunks() {
        let mut s = String::new();
        Chunks { r: &b"4\r\nWiki\r\n5;x=1\r\npedia\r\n0\r\n\r\n"[..], left: 0, over: false }.read_to_string(&mut s).unwrap();
        assert_eq!(s, "Wikipedia");
    }
}
