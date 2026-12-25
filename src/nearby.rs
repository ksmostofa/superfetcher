//! Sending files to devices on the same network, and getting them.
//!
//! Speaks LocalSend's open protocol (github.com/localsend/protocol, version 2),
//! so everyone who has LocalSend, on any phone or computer, can already talk to us.
//! Between two Superfetchers a broken transfer goes on where it stopped.
//! Everything is encrypted, and nothing arrives without a yes.
use crate::{app, index::data_dir, util::*};
use rustls::{ClientConfig, DistinguishedName, ClientConnection, DigitallySignedStruct, ServerConfig, ServerConnection, SignatureScheme, StreamOwned,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, aws_lc_rs, verify_tls12_signature, verify_tls13_signature},
    server::danger::{ClientCertVerified, ClientCertVerifier},
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime}};
use serde_json::{Map, Value, json};
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst}},
    thread,
    time::{Duration, Instant, SystemTime},
};

#[path = "quick.rs"]
pub mod quick;

const PORT: u16 = 53317;
const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
const API: &str = "/api/localsend/v2/";
/// How long a broken transfer may take to come back.
const PATIENCE: Duration = Duration::from_secs(60);
/// Between two of us big files go in pieces, several at once, so a lost packet holds up only one.
const PIECE: u64 = 8 << 20;
const LANES: usize = 6;
/// How many small files go out before the first answer has to be back.
const AHEAD: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    pub name: String,
    pub model: String,
    pub kind: String,
    /// SHA-256 of its certificate.
    pub print: String,
    pub at: SocketAddr,
    pub https: bool,
    /// It proved to own that certificate, so the name can be trusted if we know it.
    pub sure: bool,
}

/// Somebody wants to give us files.
pub struct Offer {
    pub from: Peer,
    /// (name, size)
    pub files: Vec<(String, u64)>,
    /// A message rather than files. It is all here: saying yes is taking it.
    pub text: Option<String>,
    /// Shown on both sides, to compare.
    pub pin: Option<String>,
}

/// Longer messages go as a file.
pub const TEXT: usize = 64 << 10;

/// One transfer, either way. Whoever shows it reads it, and may set `stop`.
#[derive(Default)]
pub struct Transfer {
    pub total: u64,
    pub done: AtomicU64,
    pub stop: AtomicBool,
    /// A number that both sides show, where there is one.
    pub pin: Mutex<String>,
}

struct Coming {
    path: PathBuf, // under the folder, already made safe
    size: u64,
    token: String,
    part: PathBuf,
    have: Ranges,
    noted: Instant,
    done: bool,
}

impl Coming {
    fn notes(&self) -> PathBuf {
        self.part.with_extension("part.json")
    }
    /// Remembers which pieces are here, for after a crash. Small files are not worth it.
    fn note(&mut self) {
        if self.size > PIECE {
            let _ = fs::write(self.notes(), json!(self.have.0).to_string());
            self.noted = Instant::now();
        }
    }
    fn forget(&self) {
        let _ = fs::remove_file(&self.part);
        if self.size > PIECE {
            let _ = fs::remove_file(self.notes());
        }
    }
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
    /// Quick Share may knock as well
    quick: AtomicBool,
    open: AtomicBool,
    ask: Box<Ask>,
    tell: Box<Tell>,
}

pub fn oops(e: impl std::fmt::Display) -> Fail {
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

pub fn provider() -> Arc<CryptoProvider> {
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
pub fn addresses() -> Vec<Ipv4Addr> {
    use network_interface::{Addr, NetworkInterface, NetworkInterfaceConfig};
    NetworkInterface::show().unwrap_or_default().into_iter().flat_map(|i| i.addr).filter_map(|a| match a {
        Addr::V4(a) if !a.ip.is_loopback() && !a.ip.is_unspecified() => Some(a.ip),
        _ => None,
    }).collect()
}

/// Where devices were seen, the newest first.
fn met_before() -> Vec<SocketAddr> {
    let Some(f) = crate::index::data_dir().map(|d| d.join("met.json")) else { return vec![] };
    fs::read(f).ok().and_then(|b| serde_json::from_slice::<Vec<String>>(&b).ok()).unwrap_or_default().iter().filter_map(|a| a.parse().ok()).collect()
}

fn keep_in_mind(at: SocketAddr) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock();
    let mut all = met_before();
    if at.ip().is_loopback() || all.first() == Some(&at) {
        return;
    }
    all.retain(|a| *a != at);
    all.insert(0, at);
    all.truncate(12);
    if let Some(d) = crate::index::data_dir() {
        let _ = fs::write(d.join("met.json"), json!(all.iter().map(|a| a.to_string()).collect::<Vec<_>>()).to_string());
    }
}

/// Tailscale's own addresses: 100.64.0.0/10.
fn tail(a: Ipv4Addr) -> bool {
    a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64
}

/// The other devices in this person's Tailscale that are on now. Android keeps that to itself, so there the others knock.
fn tailnet() -> Vec<Ipv4Addr> {
    if cfg!(target_os = "android") || !addresses().into_iter().any(tail) {
        return vec![];
    }
    let mac = "/Applications/Tailscale.app/Contents/MacOS/Tailscale";
    let mut c = std::process::Command::new(if cfg!(target_os = "macos") && Path::new(mac).exists() { mac } else { "tailscale" });
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // no black window
    let Ok(o) = c.args(["status", "--json"]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output() else { return vec![] };
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or_default();
    own_devices(&v)
}

/// Only the person's own: a company's network may hold thousands of others.
fn own_devices(v: &Value) -> Vec<Ipv4Addr> {
    v["Peer"].as_object().into_iter().flatten().filter(|(_, p)| p["Online"] == true && p["UserID"] == v["Self"]["UserID"])
        .filter_map(|(_, p)| p["TailscaleIPs"].as_array()?.iter().find_map(|a| a.as_str()?.parse().ok())).take(20).collect()
}

/// Is a VPN on? It may keep devices on the same Wi-Fi from seeing each other.
pub fn vpn() -> bool {
    use network_interface::{Addr, NetworkInterface, NetworkInterfaceConfig};
    NetworkInterface::show().unwrap_or_default().iter().any(|i| ["tun", "wg", "ppp", "ipsec", "tailscale", "nordlynx", "proton"].iter().any(|n| i.name.starts_with(n)) && i.addr.iter().any(|a| matches!(a, Addr::V4(a) if !tail(a.ip))))
}

/// Calls to everyone are heard only on networks we have joined, and a phone or laptop moves between networks.
struct Groups {
    at: Ipv4Addr,
    joined: Vec<Ipv4Addr>,
    looked: Option<Instant>,
}

impl Groups {
    fn new(at: Ipv4Addr) -> Self {
        Groups { at, joined: vec![], looked: None }
    }
    /// Joins what is new. Cheap to call often.
    fn join<'a>(&mut self, s: impl Into<socket2::SockRef<'a>>) {
        if self.looked.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return;
        }
        self.looked = Some(Instant::now());
        let (s, now) = (s.into(), addresses());
        // A network that comes back has to be joined again.
        self.joined.retain(|a| now.contains(a));
        for a in now {
            if !self.joined.contains(&a) && s.join_multicast_v4(&self.at, &a).is_ok() {
                self.joined.push(a);
            }
        }
    }
}

impl Me {
    /// Becomes visible, listens, and calls out to the others.
    pub fn start(name: &str, ask: Box<Ask>, tell: Box<Tell>) -> Res<Arc<Me>> {
        let (cert, key) = identity()?;
        let print = print_of(&cert);
        let tls = ServerConfig::builder_with_provider(provider()).with_safe_default_protocol_versions().map_err(oops)?
            .with_client_cert_verifier(Arc::new(Homemade(provider()))).with_single_cert(vec![cert], key.into()).map_err(oops)?;
        // LocalSend itself may be running here. Then we take another port, and say so.
        let l = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT)).or_else(|_| TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)))?;
        let me = Arc::new(Me {
            name: name.into(), port: l.local_addr()?.port(), print, tls: Arc::new(tls), peers: Mutex::default(), session: Mutex::default(),
            asking: AtomicBool::new(false), quick: AtomicBool::new(false), open: AtomicBool::new(true), ask, tell,
        });
        let m = me.clone();
        thread::spawn(move || {
            static LIVE: AtomicUsize = AtomicUsize::new(0);
            for c in l.incoming() {
                if !m.open.load(SeqCst) {
                    return;
                }
                let Ok(c) = c else { thread::sleep(Duration::from_millis(20)); continue };
                if LIVE.fetch_add(1, SeqCst) >= 64 {
                    LIVE.fetch_sub(1, SeqCst);
                    continue;
                }
                let m = m.clone();
                thread::spawn(move || {
                    m.door(c);
                    LIVE.fetch_sub(1, SeqCst);
                });
            }
        });
        me.listen();
        me.call();
        Ok(me)
    }

    /// LocalSend's way works without this one, so nothing is said if it fails.
    pub fn with_quick_share(self: Arc<Self>, visible: bool) -> Arc<Me> {
        let _ = if visible { self.quick() } else { self.clone().signs(None) };
        self
    }

    /// Only to send: nobody can see or reach this one.
    pub fn hidden(name: &str) -> Res<Arc<Me>> {
        let (cert, key) = identity()?;
        let print = print_of(&cert);
        let tls = ServerConfig::builder_with_provider(provider()).with_safe_default_protocol_versions().map_err(oops)?
            .with_no_client_auth().with_single_cert(vec![cert], key.into()).map_err(oops)?;
        Ok(Arc::new(Me { name: name.into(), port: PORT, print, tls: Arc::new(tls), peers: Mutex::default(), session: Mutex::default(),
            asking: AtomicBool::new(false), quick: AtomicBool::new(false), open: AtomicBool::new(false), ask: Box::new(|_| None), tell: Box::new(|_| {}) }))
    }

    /// Somebody the running app has met.
    pub fn introduce(&self, v: &Value) {
        if let (Some(at), Some(text)) = (v["address"].as_str().and_then(|a| a.parse().ok()), v["name"].as_str()) {
            let get = |k: &str| v[k].as_str().unwrap_or("").to_string();
            self.peers.lock().unwrap().push((Peer { name: text.into(), model: get("app"), kind: get("kind"), print: get("id"), at, https: v["https"] != false, sure: false }, Instant::now()));
        }
    }

    pub fn close(&self) {
        self.open.store(false, SeqCst);
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)); // wakes it, so it sees that
    }

    fn card(&self) -> Value {
        json!({"alias": self.name, "version": "2.0", "deviceModel": "Superfetcher", "deviceType": if cfg!(target_os = "android") { "mobile" } else { "desktop" },
            "fingerprint": self.print.to_uppercase(), "port": self.port, "protocol": "https", "download": false})
    }

    /// Everyone seen lately, newest first.
    pub fn peers(&self) -> Vec<Peer> {
        let mut p = self.peers.lock().unwrap();
        p.retain(|x| x.1.elapsed() < Duration::from_secs(60));
        // The same device may be there twice. LocalSend's way can go on after a break, so that one stays.
        let known: Vec<IpAddr> = p.iter().filter(|x| x.0.model != quick::MODEL).map(|x| x.0.at.ip()).collect();
        p.iter().rev().filter(|x| x.0.model != quick::MODEL || !known.contains(&x.0.at.ip())).map(|x| x.0.clone()).collect()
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
            drop(all);
            keep_in_mind(p.at);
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
        let mut groups = Groups::new(GROUP);
        groups.join(&s);
        let s: UdpSocket = s.into();
        let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
        let me = self.clone();
        thread::spawn(move || {
            let mut buf = [0; 4096];
            while me.open.load(SeqCst) {
                groups.join(socket2::SockRef::from(&s));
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
            let known = me.clone();
            thread::spawn(move || known.knock());
            for wait in [0, 100, 500] {
                thread::sleep(Duration::from_millis(wait));
                me.shout(true);
            }
            thread::sleep(Duration::from_millis(500));
            if me.peers().iter().all(|p| p.model == quick::MODEL) {
                me.search();
            }
        });
    }

    /// Devices that calling out on the Wi-Fi does not reach: those we met before, and the person's own in
    /// Tailscale. Each one that answers learns of us too, so it is enough if one side can do this.
    fn knock(self: &Arc<Self>) {
        let here: Vec<IpAddr> = self.peers().iter().filter(|p| p.model != quick::MODEL).map(|p| p.at.ip()).collect();
        let mut all = met_before();
        all.extend(tailnet().into_iter().map(|ip| SocketAddr::from((ip, PORT))));
        all.sort();
        all.dedup();
        for at in all.into_iter().filter(|a| !here.contains(&a.ip()) && !addresses().iter().any(|m| a.ip() == *m)).take(40) {
            let me = self.clone();
            // The way there may lead around half the world.
            thread::spawn(move || drop(me.find_in(at, Duration::from_secs(5))));
        }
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
                let next = || all.lock().unwrap().pop(); // lets go of the list at once
                while let Some(ip) = next()
                    && me.open.load(SeqCst)
                {
                    let _ = me.find((ip, PORT).into());
                }
            });
        }
    }

    /// The device at this address.
    pub fn find(&self, at: SocketAddr) -> Res<Peer> {
        self.find_in(at, Duration::from_millis(700))
    }

    fn find_in(&self, at: SocketAddr, patience: Duration) -> Res<Peer> {
        let mut last = Fail { code: NETWORK, msg: format!("Nobody answers at {}", at.ip()) };
        for https in [true, false] {
            let p = Peer { name: String::new(), model: String::new(), kind: String::new(), print: String::new(), at, https, sure: false };
            match talk(&p, "register", &self.card(), patience) {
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

    /// One door for LocalSend and Quick Share, because a firewall often leaves only this one open.
    /// Quick Share begins with a length, whose first byte is always 0. Nothing in LocalSend's way does.
    fn door(&self, c: TcpStream) -> Option<()> {
        let _ = c.set_read_timeout(Some(Duration::from_secs(20)));
        let mut first = [0];
        if self.quick.load(SeqCst) && c.peek(&mut first).ok()? == 1 && first[0] == 0 {
            let from = c.peer_addr().ok()?;
            return self.quick_take(c, from).ok();
        }
        self.serve(c)
    }

    fn serve(&self, c: TcpStream) -> Option<()> {
        let ip = c.peer_addr().ok()?.ip();
        let _ = c.set_read_timeout(Some(Duration::from_secs(20)));
        let _ = c.set_write_timeout(Some(Duration::from_secs(20)));
        let _ = c.set_nodelay(true);
        let mut r = BufReader::with_capacity(256 << 10, StreamOwned::new(ServerConnection::new(self.tls.clone()).ok()?, c));
        while self.open.load(SeqCst) {
            self.one(&mut r, ip)?;
        }
        None
    }

    /// Answers one request. None means that the connection is of no more use.
    fn one(&self, r: &mut BufReader<StreamOwned<ServerConnection, TcpStream>>, ip: IpAddr) -> Option<()> {
        let (line, head) = head(r)?;
        let print = r.get_ref().conn.peer_certificates().and_then(|c| c.first()).map(|c| print_of(c));
        let last = head.get("connection").is_some_and(|c| c.eq_ignore_ascii_case("close"));
        let mut w = line.split(' ');
        let (method, target) = (w.next()?, w.next()?);
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let q: HashMap<&str, String> = query.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (k, percent_decode(v))).collect();
        let long = head.get("content-length").and_then(|l| l.parse::<u64>().ok());
        let what = path.strip_prefix(API).unwrap_or("");
        if method == "POST" && what == "upload" {
            let mut body: Box<dyn Read> = if head.get("transfer-encoding").is_some_and(|t| t.contains("chunked")) { Box::new(Chunks { r: &mut *r, left: 0, over: false }) } else { Box::new((&mut *r).take(long?)) };
            let code = self.take(&q, ip, &mut body);
            drop(body);
            reply(r.get_mut(), code, None)?;
            // After trouble part of the file is still on its way, and would be taken for a question.
            return (code == 200 && !last).then_some(());
        }
        let mut body = vec![];
        if head.get("transfer-encoding").is_some_and(|t| t.contains("chunked")) {
            Chunks { r: &mut *r, left: 0, over: false }.take(32 << 20).read_to_end(&mut body).ok()?;
        } else {
            let long = long.unwrap_or(0);
            if long > 32 << 20 {
                return reply(r.get_mut(), 413, None).and(None);
            }
            r.take(long).read_to_end(&mut body).ok()?;
        }
        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let (code, answer) = match (method, what) {
            ("GET", "info") => (200, Some(self.card())),
            ("POST", "register") => {
                self.met(&body, ip);
                (200, Some(self.card()))
            }
            ("POST", "prepare-upload") => match peer(&body["info"], ip) {
                // What the connection proves counts, not what the letter says.
                Some(p) => self.offered(&body, Peer { sure: print.is_some(), print: print.unwrap_or(p.print), ..p }),
                None => (400, None),
            },
            ("POST", "cancel") => {
                let s = self.session.lock().unwrap().take_if(|s| s.from.at.ip() == ip && q.get("sessionId").is_none_or(|i| *i == s.id));
                if let Some(s) = s {
                    s.what.stop.store(true, SeqCst);
                    s.files.values().for_each(Coming::forget);
                    (self.tell)(News::Ends(&s.from, Err(format!("{} cancelled", s.from.name))));
                }
                (200, None)
            }
            // Ours only: how much of this file arrived before the line broke?
            ("GET", "have") => {
                let mut g = self.session.lock().unwrap();
                match g.as_mut().filter(|s| s.from.at.ip() == ip && q.get("sessionId") == Some(&s.id)).and_then(|s| { s.moved = Instant::now(); s.files.get(q.get("fileId")?) }).filter(|f| q.get("token") == Some(&f.token)) {
                    Some(f) => (200, Some(json!({"have": f.have.0}))),
                    None => (403, None),
                }
            }
            _ => (404, None),
        };
        reply(r.get_mut(), code, answer)?;
        (!last).then_some(())
    }

    fn offered(&self, body: &Value, from: Peer) -> (u16, Option<Value>) {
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
        let text = files.values().next().filter(|f| files.len() == 1 && f["fileType"].as_str().is_some_and(|k| k.starts_with("text")))
            .and_then(|f| f["preview"].as_str().filter(|p| p.len() <= TEXT && f["size"] == p.len() as u64)).map(String::from);
        let r = self.decide(from, list, text);
        self.asking.store(false, SeqCst);
        r
    }

    fn decide(&self, from: Peer, list: Vec<(String, PathBuf, u64, String)>, text: Option<String>) -> (u16, Option<Value>) {
        {
            let mut g = self.session.lock().unwrap();
            if g.as_ref().is_some_and(|s| s.moved.elapsed() < if s.from.at.ip() == from.at.ip() { Duration::from_secs(3) } else { PATIENCE }) {
                return (409, None);
            }
            if let Some(s) = g.take() {
                (self.tell)(News::Ends(&s.from, Err("The connection was lost".into())));
            }
        }
        let offer = Offer { files: list.iter().map(|f| (f.1.to_string_lossy().into_owned(), f.2)).collect(), from: from.clone(), text, pin: None };
        let Some(dir) = (self.ask)(&offer) else { return (403, None) };
        if offer.text.is_some() {
            return (204, None);
        }
        let ours = from.model == "Superfetcher";
        let (mut files, mut tokens, mut have) = (HashMap::new(), Map::new(), Map::new());
        let Ok(id) = app::key() else { return (500, None) };
        let what = Arc::new(Transfer { total: list.iter().map(|f| f.2).sum(), ..Default::default() });
        for (fid, path, size, mark) in list {
            let Ok(token) = app::key() else { return (500, None) };
            let name = path.file_name().unwrap_or_default().to_string_lossy().chars().take(60).collect::<String>();
            let part = dir.join(format!(".{name}.{}.part", &mark[..10]));
            tokens.insert(fid.clone(), token.clone().into());
            let mut f = Coming { path, size, token, part, have: Ranges::default(), noted: Instant::now(), done: false };
            if ours && size > PIECE && f.part.is_file()
                && let Some(v) = fs::read(f.notes()).ok().and_then(|b| serde_json::from_slice::<Vec<(u64, u64)>>(&b).ok())
            {
                v.iter().for_each(|r| f.have.add(r.0.min(size), r.1.min(size)));
                what.done.fetch_add(f.have.total(), SeqCst);
                have.insert(fid.clone(), json!(f.have.0));
            } else {
                f.forget();
            }
            files.insert(fid, f);
        }
        (self.tell)(News::Begins(&offer, what.clone()));
        *self.session.lock().unwrap() = Some(Session { id: id.clone(), from, dir, files, moved: Instant::now(), what });
        let mut v = json!({"sessionId": id, "files": tokens});
        if ours {
            v["have"] = have.into();
        }
        (200, Some(v))
    }

    /// One file comes in, or a piece of one.
    fn take(&self, q: &HashMap<&str, String>, ip: IpAddr, body: &mut dyn Read) -> u16 {
        let get = |k: &str| q.get(k).cloned().unwrap_or_default();
        let (sid, fid, from) = (get("sessionId"), get("fileId"), get("from").parse::<u64>().unwrap_or(0));
        let (part, end, what) = {
            let mut g = self.session.lock().unwrap();
            let Some(s) = g.as_mut().filter(|s| s.id == sid && s.from.at.ip() == ip) else { return 403 };
            let Some(f) = s.files.get(&fid).filter(|f| f.token == get("token")) else { return 403 };
            if f.done {
                return 409;
            }
            (f.part.clone(), get("to").parse().unwrap_or(f.size).min(f.size), s.what.clone())
        };
        let r = (|| -> Result<(), String> {
            let _ = part.parent().map(fs::create_dir_all);
            let f = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&part).map_err(|e| e.to_string())?;
            let (mut buf, mut at) = (vec![0; (256 << 10).min(end.saturating_sub(from) as usize + 1)], from);
            loop {
                let n = body.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    return if at < end { Err("The connection closed early".into()) } else { Ok(()) };
                }
                if what.stop.load(SeqCst) {
                    return Err("Stopped".into());
                }
                if at + n as u64 > end {
                    return Err("More arrived than was promised".into());
                }
                write_at(&f, &buf[..n], at).map_err(|e| if e.kind() == std::io::ErrorKind::StorageFull { "The disk is full".into() } else { e.to_string() })?;
                let mut g = self.session.lock().unwrap();
                let Some(s) = g.as_mut().filter(|s| s.id == sid) else { return Err("Stopped".into()) };
                s.moved = Instant::now();
                let Some(c) = s.files.get_mut(&fid) else { return Err("Stopped".into()) };
                let before = c.have.total();
                c.have.add(at, at + n as u64);
                what.done.fetch_add(c.have.total() - before, SeqCst);
                at += n as u64;
                if c.noted.elapsed() > Duration::from_secs(1) {
                    c.note();
                }
            }
        })();
        let mut g = self.session.lock().unwrap();
        let Some(s) = g.as_mut().filter(|s| s.id == sid) else { return 403 };
        let (ours, dir) = (s.from.model == "Superfetcher", s.dir.clone());
        let Some(f) = s.files.get_mut(&fid) else { return 403 };
        if let Err(why) = r {
            f.note();
            if ours && !what.stop.load(SeqCst) && why != "The disk is full" {
                return 500; // the rest may still come
            }
            let from = s.from.clone();
            s.files.values().filter(|f| !ours && !f.done).for_each(Coming::forget);
            *g = None;
            drop(g);
            (self.tell)(News::Ends(&from, Err(why)));
            return 500;
        }
        if f.done || f.have.total() < f.size {
            return 200; // other pieces are still coming
        }
        let folder = dir.join(f.path.parent().unwrap_or(Path::new("")));
        let to = crate::deliver::free_name(&folder, &f.path.file_name().unwrap_or_default().to_string_lossy());
        if fs::create_dir_all(&folder).is_err() || crate::deliver::rename(&f.part, &to).is_err() {
            return 500;
        }
        f.done = true;
        f.forget();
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

    /// Sends files, and returns once the other side has them all.
    pub fn send(&self, to: &Peer, files: &[Going], pin: &str, t: &Arc<Transfer>) -> Res<usize> {
        if to.model == quick::MODEL {
            return self.quick_send(to, files, t, None);
        }
        let list: Map<String, Value> = files.iter().enumerate().map(|(i, f)| {
            let id = format!("f{i}");
            let mut v = json!({"id": id, "fileName": f.name, "size": f.size, "fileType": kind(&f.name), "metadata": {"modified": f.modified}});
            if let Some(t) = &f.text {
                v["preview"] = t.0.as_str().into();
            }
            (id, v)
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
        let mut todo = VecDeque::new();
        for (i, f) in files.iter().enumerate() {
            if v["files"][format!("f{i}")].is_null() {
                continue; // they chose only some of the files
            }
            let have = ranges(&v["have"][format!("f{i}")]);
            t.done.fetch_add(have.total(), SeqCst);
            // Others know no pieces: the whole file or nothing.
            let step = if ours { PIECE } else { u64::MAX };
            if f.size == 0 {
                todo.push_back((i, 0, 0));
            }
            for (a, b) in have.gaps(f.size) {
                (0..(b - a).div_ceil(step)).for_each(|n| todo.push_back((i, a + n * step, b.min((a + n * step).saturating_add(step)))));
            }
        }
        let lanes = if ours { LANES } else { 4 }.min(todo.len());
        let job = Job { to, files, sid: percent(&sid), tokens: &v["files"], ours, t, todo: Mutex::new(todo), moved: Mutex::new(Instant::now()) };
        let trouble: Mutex<Option<Fail>> = Mutex::default();
        thread::scope(|s| {
            for _ in 0..lanes {
                s.spawn(|| {
                    if let Err(e) = job.lane(&trouble) {
                        trouble.lock().unwrap().get_or_insert(e);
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

fn ranges(v: &Value) -> Ranges {
    let mut r = Ranges::default();
    for x in v.as_array().into_iter().flatten() {
        r.add(x[0].as_u64().unwrap_or(0), x[1].as_u64().unwrap_or(0));
    }
    r
}

/// (which file, from, to)
type Piece = (usize, u64, u64);

struct Job<'a> {
    to: &'a Peer,
    files: &'a [Going],
    sid: String,
    tokens: &'a Value,
    ours: bool,
    t: &'a Transfer,
    todo: Mutex<VecDeque<Piece>>,
    /// When the other side last confirmed something.
    moved: Mutex<Instant>,
}

impl Job<'_> {
    fn key(&self, i: usize) -> String {
        format!("sessionId={}&fileId=f{i}&token={}", self.sid, percent(self.tokens[format!("f{i}")].as_str().unwrap_or("")))
    }

    /// One connection, carrying pieces until there are none left.
    fn lane(&self, trouble: &Mutex<Option<Fail>>) -> Res<()> {
        let mut line: Option<BufReader<Box<dyn Line>>> = None;
        // Sent, but not yet confirmed. Small files spend their time waiting for
        // answers, so between two of us the next ones leave before those are back.
        let mut open: VecDeque<Piece> = VecDeque::new();
        loop {
            if trouble.lock().unwrap().is_some() {
                return Ok(());
            }
            let next = self.todo.lock().unwrap().pop_front();
            if next.is_none() && open.is_empty() {
                return Ok(());
            }
            let mut sent = 0;
            let r = (|| -> Res<()> {
                if line.is_none() {
                    let (l, _) = connect(self.to, Duration::from_secs(30)).map_err(|e| Fail { code: if e.code == NOT_FOUND { NETWORK } else { e.code }, ..e })?;
                    line = Some(BufReader::new(l));
                }
                let l = line.as_mut().unwrap();
                if let Some(p) = next {
                    open.push_back(p);
                    self.put(l.get_mut(), p, &mut sent)?;
                }
                while !open.is_empty() && (next.is_none() || open.len() >= if self.ours { AHEAD } else { 1 }) {
                    let name = &self.to.name;
                    match answer(l)?.0 {
                        200 | 204 => {}
                        403 => return fail(PAUSED, format!("{name} stopped it")),
                        500 if self.ours => return fail(NETWORK, format!("The connection to {name} was lost")),
                        500 => return fail(DISK, format!("{name} could not save {}", self.files[open[0].0].name)),
                        c => return fail(CORRUPT, format!("{name} answered {c} to {}", self.files[open[0].0].name)),
                    }
                    open.pop_front();
                    *self.moved.lock().unwrap() = Instant::now();
                }
                Ok(())
            })();
            let Err(e) = r else { continue };
            line = None;
            let stop = || self.t.stop.load(SeqCst) || crate::fetch::STOP.load(SeqCst);
            if !self.ours || e.code != NETWORK || stop() {
                return Err(e);
            }
            // Ask what did arrive, as soon as the network is back, and send the rest.
            let mut waiting: Vec<Piece> = open.drain(..).collect();
            let last = waiting.len();
            waiting.sort();
            let mut known: Option<(usize, Ranges)> = None;
            for (n, (i, a, b)) in waiting.into_iter().enumerate() {
                while known.as_ref().is_none_or(|k| k.0 != i) {
                    if stop() {
                        return fail(PAUSED, "Stopped");
                    }
                    match get(self.to, &format!("have?{}", self.key(i))) {
                        Ok((200, v, _)) => known = Some((i, ranges(&v["have"]))),
                        Ok((403, ..)) => return fail(PAUSED, format!("{} stopped it", self.to.name)),
                        _ if self.moved.lock().unwrap().elapsed() > PATIENCE => return Err(e),
                        _ => thread::sleep(Duration::from_millis(300)),
                    }
                }
                let have = &known.as_ref().unwrap().1;
                let left = have.gaps_in(a, b);
                let went = if n + 1 == last && sent > 0 { sent.min(b - a) } else { b - a };
                let missing: u64 = left.iter().map(|g| g.1 - g.0).sum();
                self.t.done.fetch_sub(went.saturating_sub(b - a - missing).min(self.t.done.load(SeqCst)), SeqCst);
                let mut todo = self.todo.lock().unwrap();
                if a == b {
                    todo.push_front((i, a, b));
                }
                left.into_iter().for_each(|g| todo.push_front((i, g.0, g.1)));
            }
            if self.moved.lock().unwrap().elapsed() > PATIENCE {
                return Err(e);
            }
        }
    }

    fn put(&self, s: &mut Box<dyn Line>, (i, a, b): Piece, sent: &mut u64) -> Res<()> {
        let f = &self.files[i];
        let lost = |_| Fail { code: NETWORK, msg: format!("The connection to {} was lost", self.to.name) };
        f.wait(1.min(f.size), self.t)?;
        let mut src = fs::File::open(&f.path)?;
        src.seek(SeekFrom::Start(a))?;
        let which = if (a, b) == (0, f.size) { String::new() } else { format!("&from={a}&to={b}") };
        // The greeting and the first bytes leave together.
        let head = format!("POST {API}upload?{}{which} HTTP/1.1\r\nHost: {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n\r\n", self.key(i), self.to.at, kind(&f.name), b - a);
        let mut buf = vec![0; (256 << 10).min(b - a) as usize + head.len()];
        buf[..head.len()].copy_from_slice(head.as_bytes());
        let (mut had, mut left) = (head.len(), b - a);
        loop {
            if self.t.stop.load(SeqCst) || crate::fetch::STOP.load(SeqCst) {
                return fail(PAUSED, "Stopped");
            }
            let room = (buf.len() - had).min(left as usize);
            f.wait(b - left + room as u64, self.t)?;
            src.read_exact(&mut buf[had..had + room]).map_err(|_| Fail { code: DISK, msg: format!("{} changed while it was sent", f.name) })?;
            s.write_all(&buf[..had + room]).map_err(lost)?;
            *sent += room as u64;
            left -= room as u64;
            self.t.done.fetch_add(room as u64, SeqCst);
            crate::fetch::throttle(room);
            had = 0;
            if left == 0 {
                return s.flush().map_err(lost);
            }
        }
    }
}

pub struct Going {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    modified: String,
    /// How much of it is here, if it is still being brought.
    here: Option<Arc<AtomicU64>>,
    /// A message. It is a file too, for whoever wants it as one.
    text: Option<Arc<Note>>,
}

pub struct Note(String, PathBuf);
impl Drop for Note {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.1);
    }
}

impl Going {
    pub fn text(t: &str) -> Res<Self> {
        if t.trim().is_empty() || t.len() > TEXT {
            return fail(USAGE, if t.len() > TEXT { "That text is too long. Send it as a file" } else { "There is no text" });
        }
        let dir = crate::index::data_dir().unwrap_or_else(std::env::temp_dir);
        fs::create_dir_all(&dir)?;
        let path = dir.join(format!("message-{}.txt", &app::key()?[..12]));
        app::write_private(&path, t)?;
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Ok(Going { path: path.clone(), name: "message.txt".into(), size: t.len() as u64, modified: date(now), here: None, text: Some(Arc::new(Note(t.into(), path))) })
    }
    pub fn staged(path: PathBuf, name: &str, size: u64, modified: u64, here: Arc<AtomicU64>) -> Self {
        Going { path, name: name.into(), size, modified: date(modified), here: Some(here), text: None }
    }
    pub fn modified(&self) -> &str {
        &self.modified
    }
    /// The words, if this is a message.
    pub fn words(&self) -> Option<&str> {
        self.text.as_ref().map(|n| n.0.as_str())
    }
    /// Is this another file than the one that was chosen?
    pub fn changed(&self, f: &fs::File) -> bool {
        self.here.is_none() && self.text.is_none() && f.metadata().is_ok_and(|m| {
            m.len() != self.size || m.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).is_some_and(|d| date(d.as_secs()) != self.modified)
        })
    }
    /// Waits until `to` is here.
    pub fn wait(&self, to: u64, t: &Transfer) -> Res<()> {
        while let Some(h) = self.here.as_ref().map(|h| h.load(SeqCst)).filter(|h| *h < to || *h == u64::MAX) {
            if h == u64::MAX {
                return fail(DISK, format!("{} could not be read", self.name));
            }
            if t.stop.load(SeqCst) {
                return fail(PAUSED, "Stopped");
            }
            thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}

/// Files, and everything in folders, with the names they get on the other side.
pub fn gather(what: &[PathBuf]) -> Res<Vec<Going>> {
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
            out.push(Going { path: p.into(), name, size: m.len(), modified: date(secs), here: None, text: None });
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
        at: (ip, v["port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(PORT)).into(), https: v["protocol"] != "http", sure: false,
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
    write!(w, "HTTP/1.1 {code} {}\r\n{kind}Content-Length: {}\r\n\r\n{body}", if code < 300 { "OK" } else { "No" }, body.len()).ok()?;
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
            // After the last piece come notes that nobody uses, and an empty line.
            while self.over {
                line.clear();
                if (&mut self.r).take(1024).read_line(&mut line)? == 0 || line.trim().is_empty() {
                    break;
                }
            }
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

impl ClientCertVerifier for Homemade {
    fn client_auth_mandatory(&self) -> bool {
        false // older LocalSends show none
    }
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(&self, _: &CertificateDer, _: &[CertificateDer], _: UnixTime) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        ServerCertVerifier::verify_tls12_signature(self, m, c, d)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        ServerCertVerifier::verify_tls13_signature(self, m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        ServerCertVerifier::supported_verify_schemes(self)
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
    static TLS: Mutex<Option<Arc<ClientConfig>>> = Mutex::new(None);
    let tls = {
        let mut g = TLS.lock().unwrap();
        match &*g {
            Some(t) => t.clone(),
            None => {
                let (v, (cert, key)) = (provider(), identity()?);
                g.insert(Arc::new(ClientConfig::builder_with_provider(v.clone()).with_safe_default_protocol_versions().map_err(oops)?
                    .dangerous().with_custom_certificate_verifier(Arc::new(Homemade(v))).with_client_auth_cert(vec![cert], key.into()).map_err(oops)?)).clone()
            }
        }
    };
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

fn answer(r: &mut impl BufRead) -> Res<(u16, Value)> {
    let (line, h) = head(r).ok_or(Fail { code: NETWORK, msg: "The connection was lost".into() })?;
    let code = line.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let mut body = vec![];
    let _ = if h.get("transfer-encoding").is_some_and(|t| t.contains("chunked")) {
        Chunks { r, left: 0, over: false }.take(32 << 20).read_to_end(&mut body)
    } else {
        r.take(h.get("content-length").and_then(|l| l.parse().ok()).unwrap_or(0).min(32 << 20)).read_to_end(&mut body)
    };
    Ok((code, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

/// Asks a device something. Returns the code, the answer, and its fingerprint.
fn talk(p: &Peer, what: &str, body: &Value, patience: Duration) -> Res<(u16, Value, String)> {
    let (mut s, print) = connect(p, patience)?;
    let body = if body.is_null() { String::new() } else { body.to_string() };
    write!(s, "POST {API}{what} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", p.at, body.len()).and_then(|_| s.flush())?;
    answer(&mut BufReader::new(s)).map(|(c, v)| (c, v, print))
}

fn get(p: &Peer, what: &str) -> Res<(u16, Value, String)> {
    let (mut s, print) = connect(p, Duration::from_secs(5))?;
    write!(s, "GET {API}{what} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", p.at).and_then(|_| s.flush())?;
    answer(&mut BufReader::new(s)).map(|(c, v)| (c, v, print))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_my_own_devices() {
        let v = json!({"Self": {"UserID": 1}, "Peer": {"a": {"UserID": 1, "Online": true, "TailscaleIPs": ["fd7a::1", "100.108.2.3"]}, "b": {"UserID": 2, "Online": true, "TailscaleIPs": ["100.1.1.1"]}, "c": {"UserID": 1, "Online": false, "TailscaleIPs": ["100.1.1.2"]}}});
        assert_eq!(own_devices(&v), [Ipv4Addr::new(100, 108, 2, 3)]);
        assert!(own_devices(&Value::Null).is_empty() && tail(Ipv4Addr::new(100, 108, 2, 3)) && !tail(Ipv4Addr::new(100, 1, 1, 1)));
    }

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
        // Nothing may be left over for the next question on this connection.
        let mut two = &b"1\r\na\r\n0\r\n\r\nGET / HTTP/1.1\r\nA: b\r\n\r\n"[..];
        Chunks { r: &mut two, left: 0, over: false }.read_to_string(&mut s).unwrap();
        assert_eq!(head(&mut two).unwrap().0, "GET / HTTP/1.1");
    }
}
