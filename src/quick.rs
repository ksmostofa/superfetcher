//! Quick Share, the sending that is built into Android and Samsung phones and Chromebooks.
//!
//! A phone needs no app: we show up in its own share menu. Written from the public notes
//! of NearDrop (github.com/grishka/NearDrop, PROTOCOL.md) and Google's open UKEY2 paper.
//! The way in is three letters deep: messages in the "protocol buffers" format, inside
//! an encrypted envelope, inside a frame with its length in front.
use super::*;
use ::aws_lc_rs::{agreement, cipher, digest, hmac, rand::{SecureRandom, SystemRandom}};

/// The first six bytes of SHA-256("NearbySharing"). Android looks for exactly this.
const KIND: &str = "_FC9F5ED42C8A._tcp.local";
pub const MODEL: &str = "Quick Share";
const CHUNK: usize = 512 << 10;
const MOST: usize = 8 << 20;
const QUIET: Duration = Duration::from_secs(40);
type Bytes = Vec<u8>;

// ---- Messages: numbered fields, each a number or bytes.

#[derive(Default)]
struct Msg(Bytes);

impl Msg {
    fn var(&mut self, mut n: u64) {
        while n > 127 {
            self.0.push(n as u8 | 128);
            n >>= 7;
        }
        self.0.push(n as u8);
    }
    fn n(mut self, field: u64, v: u64) -> Self {
        self.var(field << 3);
        self.var(v);
        self
    }
    fn b(mut self, field: u64, v: impl AsRef<[u8]>) -> Self {
        self.var(field << 3 | 2);
        self.var(v.as_ref().len() as u64);
        self.0.extend_from_slice(v.as_ref());
        self
    }
}

impl AsRef<[u8]> for Msg {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// What was received, still in one piece.
#[derive(Clone, Copy, Default)]
struct Got<'a>(&'a [u8]);

enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

impl<'a> Got<'a> {
    fn var(&mut self) -> Option<u64> {
        let mut n = 0;
        for i in 0..10 {
            let (&b, rest) = self.0.split_first()?;
            self.0 = rest;
            n |= u64::from(b & 127).checked_shl(i * 7)?;
            if b < 128 {
                return Some(n);
            }
        }
        None
    }
    fn next(&mut self) -> Option<(u64, Field<'a>)> {
        let key = self.var()?;
        let mut take = |n: usize| {
            let (a, b) = self.0.split_at_checked(n)?;
            self.0 = b;
            Some(Field::Bytes(a))
        };
        let v = match key & 7 {
            1 => take(8)?,
            5 => take(4)?,
            2 => {
                let n = usize::try_from(self.var()?).ok()?;
                let (a, b) = self.0.split_at_checked(n)?;
                self.0 = b;
                Field::Bytes(a)
            }
            0 => Field::Number(self.var()?),
            _ => return None,
        };
        Some((key >> 3, v))
    }
    fn all(mut self, field: u64) -> impl Iterator<Item = &'a [u8]> {
        std::iter::from_fn(move || self.next()).filter_map(move |(k, v)| match v { Field::Bytes(b) if k == field => Some(b), _ => None })
    }
    /// The bytes in a field, or none at all.
    fn b(self, field: u64) -> &'a [u8] {
        self.all(field).last().unwrap_or(&[])
    }
    fn at(self, field: u64) -> Got<'a> {
        Got(self.b(field))
    }
    fn n(mut self, field: u64) -> u64 {
        std::iter::from_fn(|| self.next()).filter_map(|(k, v)| match v { Field::Number(n) if k == field => Some(n), _ => None }).last().unwrap_or(0)
    }
    fn s(self, field: u64) -> String {
        String::from_utf8_lossy(self.b(field)).into_owned()
    }
}

// ---- Keys

fn random<const N: usize>() -> Res<[u8; N]> {
    let mut b = [0; N];
    SystemRandom::new().fill(&mut b).map_err(oops)?;
    Ok(b)
}

fn mac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut c = hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA256, key));
    parts.iter().for_each(|p| c.update(p));
    c.sign().as_ref().try_into().expect("32 bytes")
}

/// HKDF-SHA256. One block is always enough here.
fn derive(from: &[u8], salt: &[u8], info: &[u8]) -> [u8; 32] {
    mac(&mac(if salt.is_empty() { &[0; 32] } else { salt }, &[from]), &[info, &[1]])
}

fn sha(b: &[u8]) -> [u8; 32] {
    digest::digest(&digest::SHA256, b).as_ref().try_into().expect("32 bytes")
}

fn url64(b: &[u8]) -> String {
    base64(b).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

fn unurl64(s: &str) -> Option<Bytes> {
    unbase64(&s.replace('-', "+").replace('_', "/"))
}

/// Both sides can show this number. If it is the same, nobody sits in between.
fn pin_of(auth: &[u8]) -> String {
    let (mut hash, mut times) = (0i32, 1i32);
    for b in auth {
        hash = (hash + i32::from(*b as i8) * times) % 9973;
        times = times * 31 % 9973;
    }
    format!("{:04}", hash.abs())
}

/// A point on the curve in Google's envelope, where a number that starts high gets a zero in front.
fn wrap(point: &[u8]) -> Msg {
    let part = |b: &[u8]| if b[0] > 127 { [&[0], b].concat() } else { b.to_vec() };
    Msg::default().n(1, 1).b(2, Msg::default().b(1, part(&point[1..33])).b(2, part(&point[33..65])))
}

fn unwrap(b: &[u8]) -> Option<Bytes> {
    let p = Got(b).at(2);
    let mut out = vec![4];
    for x in [p.b(1), p.b(2)] {
        let x = &x[x.iter().take_while(|b| **b == 0).count()..];
        out.resize(out.len() + 32usize.checked_sub(x.len())?, 0);
        out.extend_from_slice(x);
    }
    Some(out)
}

struct Secret {
    auth: [u8; 32],
    next: [u8; 32],
}

fn agree(mine: &agreement::PrivateKey, theirs: &[u8], said: &[u8]) -> Res<Secret> {
    let theirs = unwrap(theirs).ok_or_else(|| oops("Their key makes no sense"))?;
    let shared = agreement::agree(mine, agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, theirs), oops("The keys do not fit"), |k| Ok(sha(k)))?;
    Ok(Secret { auth: derive(&shared, b"UKEY2 v1 auth", said), next: derive(&shared, b"UKEY2 v1 next", said) })
}

// ---- The wire

fn lost(_: std::io::Error) -> Fail {
    Fail { code: NETWORK, msg: "The connection was lost".into() }
}

fn put(c: &mut TcpStream, b: &[u8]) -> Res<()> {
    c.write_all(&[&(b.len() as u32).to_be_bytes(), b].concat()).map_err(lost)
}

/// Whoever presses Stop should not have to wait for a connection that has gone quiet.
fn stoppable(c: &TcpStream, t: &Arc<Transfer>) -> Res<Arc<()>> {
    let (c, t, alive) = (c.try_clone()?, t.clone(), Arc::new(()));
    let still = Arc::downgrade(&alive);
    thread::spawn(move || while still.strong_count() > 0 {
        thread::sleep(Duration::from_millis(100));
        if t.stop.load(SeqCst) {
            thread::sleep(Duration::from_millis(300)); // time to say goodbye
            let _ = c.shutdown(std::net::Shutdown::Both);
            return;
        }
    });
    Ok(alive)
}

fn get(c: &mut TcpStream) -> Res<Bytes> {
    let mut n = [0; 4];
    c.read_exact(&mut n).map_err(lost)?;
    let n = u32::from_be_bytes(n) as usize;
    if n > MOST {
        return fail(NETWORK, "That is no Quick Share message");
    }
    let mut b = vec![0; n];
    c.read_exact(&mut b).map_err(lost)?;
    Ok(b)
}

/// The outer envelope of everything but the key exchange.
fn frame(kind: u64, field: u64, body: Msg) -> Msg {
    Msg::default().n(1, 1).b(2, Msg::default().n(1, kind).b(field, body))
}

struct Out {
    c: TcpStream,
    lock: cipher::PaddedBlockEncryptingKey,
    sign: [u8; 32],
    count: u64,
}

impl Out {
    fn send(&mut self, m: &Msg) -> Res<()> {
        self.count += 1;
        let mut body = Msg::default().b(1, m).n(2, self.count).0;
        let iv = random::<16>()?;
        self.lock.less_safe_encrypt(&mut body, cipher::EncryptionContext::Iv128(iv.into())).map_err(oops)?;
        let head = Msg::default().n(1, 1).n(2, 2).b(5, iv).b(6, Msg::default().n(1, 13).n(2, 1));
        let both = Msg::default().b(1, head).b(2, body);
        let sign = mac(&self.sign, &[&both.0]);
        put(&mut self.c, &Msg::default().b(1, both).b(2, sign).0)?;
        Ok(())
    }
    fn part(&mut self, id: u64, kind: u64, total: u64, at: u64, body: &[u8], last: bool) -> Res<()> {
        let head = Msg::default().n(1, id).n(2, kind).n(3, total);
        self.send(&frame(3, 4, Msg::default().n(1, 1).b(2, head).b(3, Msg::default().n(1, last.into()).n(2, at).b(3, body))))
    }
    /// Android sends the whole message, and then an empty one to say that this was all.
    fn say(&mut self, kind: u64, field: u64, body: Msg) -> Res<()> {
        self.bytes(u64::from_be_bytes(random()?) >> 1, &frame(kind, field, body).0)
    }
    fn bytes(&mut self, id: u64, b: &[u8]) -> Res<()> {
        self.part(id, 1, b.len() as u64, 0, b, false)?;
        self.part(id, 1, b.len() as u64, b.len() as u64, &[], true)
    }
}

/// A connection after the key exchange.
struct Line {
    c: TcpStream,
    out: Arc<Mutex<Out>>,
    lock: cipher::PaddedBlockDecryptingKey,
    sign: [u8; 32],
    count: u64,
    /// Messages that are still coming in.
    open: HashMap<u64, Bytes>,
    auth: [u8; 32],
}

/// A piece of a file or of a text.
struct Piece {
    id: u64,
    at: u64,
    body: Bytes,
    last: bool,
}

enum Came {
    Note(Bytes),
    Piece(Piece),
    Over,
}

impl Line {
    fn new(c: TcpStream, s: &Secret, client: bool) -> Res<Line> {
        let key = |who: &str| derive(&s.next, &sha_hex("82AA55A0D397F88346CA1CEE8D3909B95F13FA7DEB1D4AB38376B8256DA85510"), who.as_bytes());
        let (mine, theirs) = if client { (key("client"), key("server")) } else { (key("server"), key("client")) };
        let salt = sha(b"SecureMessage");
        let aes = |k: &[u8]| cipher::UnboundCipherKey::new(&cipher::AES_256, &derive(k, &salt, b"ENC:2")).map_err(oops);
        let out = Out { c: c.try_clone()?, lock: cipher::PaddedBlockEncryptingKey::cbc_pkcs7(aes(&mine)?).map_err(oops)?, sign: derive(&mine, &salt, b"SIG:1"), count: 0 };
        let out = Arc::new(Mutex::new(out));
        // Android hangs up on whoever is silent for long, even while it is sending.
        let alive = Arc::downgrade(&out);
        thread::spawn(move || loop {
            for _ in 0..80 {
                thread::sleep(Duration::from_millis(100));
                if alive.strong_count() == 0 {
                    return;
                }
            }
            let Some(o) = alive.upgrade() else { return };
            if o.lock().unwrap().send(&frame(5, 6, Msg::default())).is_err() {
                return;
            }
        });
        Ok(Line { c, out, lock: cipher::PaddedBlockDecryptingKey::cbc_pkcs7(aes(&theirs)?).map_err(oops)?, sign: derive(&theirs, &salt, b"SIG:1"), count: 0, open: HashMap::new(), auth: s.auth })
    }

    fn out(&self) -> std::sync::MutexGuard<'_, Out> {
        self.out.lock().unwrap()
    }

    /// The next thing that matters. `files`: payloads to hand on as they come, not to collect.
    fn next(&mut self, files: &dyn Fn(u64) -> bool) -> Res<Came> {
        loop {
            let all = get(&mut self.c)?;
            let m = Got(&all);
            let both = m.b(1);
            if !same(&mac(&self.sign, &[both]), m.b(2)) {
                return fail(CORRUPT, "A message was changed on the way");
            }
            let iv: [u8; 16] = Got(both).at(1).b(5).try_into().map_err(oops)?;
            let mut body = Got(both).b(2).to_vec();
            let text = self.lock.decrypt(&mut body, cipher::DecryptionContext::Iv128(iv.into())).map_err(oops)?;
            self.count += 1;
            // Out of order means that someone repeats what was said before.
            if Got(text).n(2) != self.count {
                return fail(CORRUPT, "A message is missing");
            }
            let v = Got(text).at(1).at(2);
            match v.n(1) {
                3 => {
                    let p = v.at(4);
                    let (head, chunk) = (p.at(2), p.at(3));
                    let (id, last) = (head.n(1), chunk.n(1) & 1 == 1);
                    if p.n(1) == 2 {
                        return Ok(Came::Over); // they stopped it
                    }
                    if files(id) {
                        return Ok(Came::Piece(Piece { id, at: chunk.n(2), body: chunk.b(3).to_vec(), last }));
                    }
                    let b = self.open.entry(id).or_default();
                    b.extend_from_slice(chunk.b(3));
                    if b.len() > MOST {
                        return fail(NETWORK, "That message is too long");
                    }
                    if last {
                        return Ok(Came::Note(self.open.remove(&id).unwrap_or_default()));
                    }
                }
                6 => return Ok(Came::Over),
                _ => {} // still there, or offers a way that we do not have
            }
        }
    }

    /// The next message of one kind.
    fn note(&mut self, kind: u64) -> Res<Bytes> {
        loop {
            match self.next(&|_| false)? {
                Came::Note(b) if Got(&b).at(2).n(1) == kind => return Ok(b),
                Came::Note(b) if Got(&b).at(2).n(1) == 6 => return fail(PAUSED, "The other side stopped it"),
                Came::Note(_) | Came::Piece(_) => {}
                Came::Over => return fail(PAUSED, "The other side hung up"),
            }
        }
    }

    /// Both show papers that only Google could check, so these are made up. `proof`: we scanned a code.
    fn papers(&mut self, proof: Option<Bytes>) -> Res<()> {
        let mut p = Msg::default().b(1, random::<72>()?).b(2, random::<6>()?);
        if let Some(b) = proof {
            p = p.b(4, b);
        }
        self.out().say(3, 4, p)?;
        self.note(3)?;
        self.out().say(4, 5, Msg::default().n(1, 3))?;
        self.note(4).map(drop)
    }
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |x, (a, b)| x | (a ^ b)) == 0
}

fn sha_hex(s: &str) -> Bytes {
    (0..s.len() / 2).filter_map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()).collect()
}

/// Who we are, in Google's few bytes: what kind of device, 16 bytes for account holders, the name.
fn info(name: &str) -> Res<Bytes> {
    let mut end = name.len().min(120);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let kind = if cfg!(target_os = "android") { 1 } else { 3u8 };
    Ok([&[kind << 1], &random::<16>()?[..], &[end as u8], &name.as_bytes()[..end]].concat())
}

struct Info {
    name: Option<String>,
    phone: bool,
    /// What it got from our code, if it scanned one.
    code: Option<Bytes>,
}

fn read_info(b: &[u8]) -> Option<Info> {
    let (first, mut rest) = (*b.first()?, b.get(17..)?);
    let mut name = None;
    if first & 16 == 0 {
        let n = *rest.first()? as usize;
        name = Some(String::from_utf8_lossy(rest.get(1..=n)?).chars().filter(|c| !c.is_control()).collect());
        rest = &rest[n + 1..];
    }
    let mut code = None;
    while let [kind, n, more @ ..] = rest {
        let v = more.get(..*n as usize)?;
        if *kind == 1 {
            code = Some(v.to_vec());
        }
        rest = &more[*n as usize..];
    }
    Some(Info { name, phone: matches!(first >> 1 & 7, 1 | 2 | 5), code })
}

// ---- The two sides of the key exchange

const NEXT: &str = "AES_256_CBC-HMAC_SHA256";

fn greet() -> Msg {
    // Yes, and on this system. Zero is a yes too, for older ones.
    frame(2, 3, Msg::default().n(1, 0).n(3, 1).b(4, Msg::default().n(1, 100)))
}

fn answer(mut c: TcpStream) -> Res<(Line, Info)> {
    c.set_read_timeout(Some(QUIET))?;
    c.set_write_timeout(Some(QUIET))?;
    c.set_nodelay(true)?;
    let hello = get(&mut c)?;
    let who = read_info(Got(&hello).at(2).at(2).b(6)).ok_or_else(|| oops("They did not say who they are"))?;
    let m1 = get(&mut c)?;
    let first = Got(&m1).at(2);
    let promise = first.all(3).find(|p| Got(p).n(1) == 100).map(|p| Got(p).b(2).to_vec());
    let (2, 1, Some(promise)) = (Got(&m1).n(1), first.n(1), promise) else { return fail(NETWORK, "They speak another version of Quick Share") };
    let key = agreement::PrivateKey::generate(&agreement::ECDH_P256).map_err(oops)?;
    let public = key.compute_public_key().map_err(oops)?;
    let m2 = Msg::default().n(1, 3).b(2, Msg::default().n(1, 1).b(2, random::<32>()?).n(3, 100).b(4, wrap(public.as_ref()))).0;
    put(&mut c, &m2)?;
    let m3 = get(&mut c)?;
    // They had to choose their key before seeing ours, so nobody can fish for a matching number.
    if Got(&m3).n(1) != 4 || !same(digest::digest(&digest::SHA512, &m3).as_ref(), &promise) {
        return fail(CORRUPT, "Their key is not the one they promised");
    }
    let s = agree(&key, Got(&m3).at(2).b(1), &[m1, m2].concat())?;
    put(&mut c, &greet().0)?;
    get(&mut c)?;
    Ok((Line::new(c, &s, false)?, who))
}

fn knock(mut c: TcpStream, name: &str) -> Res<Line> {
    c.set_read_timeout(Some(QUIET))?;
    c.set_write_timeout(Some(QUIET))?;
    c.set_nodelay(true)?;
    let hello = Msg::default().b(1, letters()?).b(2, name).n(4, 1).n(5, 5).b(6, info(name)?).n(8, 10_000).n(9, 30_000);
    put(&mut c, &frame(1, 2, hello).0)?;
    let key = agreement::PrivateKey::generate(&agreement::ECDH_P256).map_err(oops)?;
    let public = key.compute_public_key().map_err(oops)?;
    let m3 = Msg::default().n(1, 4).b(2, Msg::default().b(1, wrap(public.as_ref()))).0;
    let promise = Msg::default().n(1, 100).b(2, digest::digest(&digest::SHA512, &m3));
    let m1 = Msg::default().n(1, 2).b(2, Msg::default().n(1, 1).b(2, random::<32>()?).b(3, promise).b(4, NEXT)).0;
    put(&mut c, &m1)?;
    let m2 = get(&mut c)?;
    if Got(&m2).n(1) != 3 {
        return fail(NETWORK, "They speak another version of Quick Share");
    }
    put(&mut c, &m3)?;
    let s = agree(&key, Got(&m2).at(2).b(4), &[&m1[..], &m2].concat())?;
    // Some wait for our yes before they give theirs.
    put(&mut c, &greet().0)?;
    let yes = get(&mut c)?;
    let r = Got(&yes).at(2).at(3);
    if r.n(3) == 2 || r.n(3) == 0 && r.n(1) != 0 {
        return fail(PAUSED, "The other side said no");
    }
    Line::new(c, &s, true)
}

/// Four letters by which others tell us apart.
fn letters() -> Res<String> {
    Ok(random::<4>()?.iter().map(|b| b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"[*b as usize % 32] as char).collect())
}

// ---- Getting

struct File {
    path: PathBuf,
    part: PathBuf,
    size: u64,
    got: u64,
    file: Option<fs::File>,
}

struct Free<'a>(&'a AtomicBool);

impl Drop for Free<'_> {
    fn drop(&mut self) {
        self.0.store(false, SeqCst);
    }
}

impl Me {
    /// Shows up in Android's share menu, and takes what comes from there.
    pub(super) fn quick(self: &Arc<Self>) -> Res<()> {
        self.quick.store(true, SeqCst);
        self.clone().signs(Some(self.port))
    }

    fn busy(&self) -> bool {
        self.session.lock().unwrap().as_ref().is_some_and(|s| s.moved.elapsed() < PATIENCE)
    }

    pub(super) fn quick_take(&self, c: TcpStream, from: SocketAddr) -> Res<()> {
        let (mut l, who) = answer(c)?;
        let pin = pin_of(&l.auth);
        l.papers(None)?;
        let intro = l.note(1)?;
        let intro = Got(&intro).at(2).at(2);
        let peer = Peer { name: who.name.filter(|n| !n.is_empty()).unwrap_or("A phone".into()), model: MODEL.into(), kind: if who.phone { "mobile" } else { "desktop" }.into(), print: String::new(), at: from, https: true, sure: false };
        let say = |l: &Line, status: u64| l.out().say(2, 3, Msg::default().n(1, status));
        let texts: Vec<u64> = intro.all(2).map(|t| Got(t).n(4)).collect();
        let mut files = HashMap::new();
        let mut names = vec![];
        for f in intro.all(1).map(Got) {
            let name = match f.s(7) { d if d.is_empty() => f.s(1), d => format!("{d}/{}", f.s(1)) };
            let Some(path) = safe(&name) else { return say(&l, 2) };
            names.push((path.to_string_lossy().into_owned(), f.n(4)));
            files.insert(f.n(3), File { path, part: PathBuf::new(), size: f.n(4), got: 0, file: None });
        }
        if files.is_empty() && !texts.is_empty() {
            // A message. It cannot do harm, so it is shown and not asked about.
            say(&l, 1)?;
            let mut text = Bytes::new();
            for _ in &texts {
                if let Came::Note(b) = l.next(&|_| false)? {
                    text.extend_from_slice(&b);
                    text.push(b'\n');
                }
            }
            let text = String::from_utf8_lossy(&text).trim().chars().take(TEXT).collect::<String>();
            (self.ask)(&Offer { from: peer, files: vec![("message.txt".into(), text.len() as u64)], text: Some(text), pin: None });
            return l.out().send(&frame(6, 7, Msg::default()));
        }
        if files.is_empty() {
            return say(&l, 4); // Wi-Fi passwords and apps
        }
        // One at a time, like everything that needs a yes.
        if self.busy() || self.asking.swap(true, SeqCst) {
            return say(&l, 2);
        }
        let _free = Free(&self.asking);
        let offer = Offer { from: peer, files: names, text: None, pin: Some(pin) };
        let Some(dir) = (self.ask)(&offer) else { return say(&l, 2) };
        say(&l, 1)?;
        let t = Arc::new(Transfer { total: files.values().map(|f| f.size).sum(), ..Default::default() });
        (self.tell)(News::Begins(&offer, t.clone()));
        let alive = stoppable(&l.c, &t)?;
        let r = self.fill(&mut l, &dir, &mut files, &t);
        drop(alive);
        for f in files.values().filter(|f| f.file.is_some()) {
            let _ = fs::remove_file(&f.part);
        }
        let _ = l.out().send(&frame(6, 7, Msg::default()));
        if r.is_ok() {
            let _ = l.c.set_read_timeout(Some(Duration::from_secs(2)));
            while l.next(&|_| false).is_ok_and(|c| !matches!(c, Came::Over)) {}
        }
        (self.tell)(News::Ends(&offer.from, r.map_err(|e| if t.stop.load(SeqCst) { "Stopped".into() } else { e.msg })));
        Ok(())
    }

    fn fill(&self, l: &mut Line, dir: &Path, files: &mut HashMap<u64, File>, t: &Transfer) -> Res<()> {
        let ids: Vec<u64> = files.keys().copied().collect();
        let mut left = files.len();
        while left > 0 {
            if t.stop.load(SeqCst) {
                return fail(PAUSED, "Stopped");
            }
            let p = match l.next(&|id| ids.contains(&id))? {
                Came::Piece(p) => p,
                Came::Note(b) if Got(&b).at(2).n(1) != 6 => continue,
                _ => return fail(PAUSED, "The other side stopped it"),
            };
            let Some(f) = files.get_mut(&p.id) else { continue };
            let n = p.body.len() as u64;
            if p.at != f.got || f.got + n > f.size {
                return fail(CORRUPT, "The pieces do not fit together");
            }
            if f.file.is_none() {
                if f.got > 0 {
                    continue; // it was done
                }
                let name = f.path.file_name().unwrap_or_default().to_string_lossy().chars().take(60).collect::<String>();
                f.part = dir.join(format!(".{name}.{}.part", &app::key()?[..10]));
                f.file = Some(fs::File::create(&f.part)?);
            }
            f.file.as_mut().expect("just made").write_all(&p.body)?;
            f.got += n;
            t.done.fetch_add(n, SeqCst);
            if p.last || f.got == f.size {
                if f.got != f.size {
                    return fail(CORRUPT, format!("{} did not arrive whole", f.path.display()));
                }
                f.file = None;
                let folder = dir.join(f.path.parent().unwrap_or(Path::new("")));
                fs::create_dir_all(&folder)?;
                let to = crate::deliver::free_name(&folder, &f.path.file_name().unwrap_or_default().to_string_lossy());
                crate::deliver::rename(&f.part, &to)?;
                left -= 1;
                if f.size == 0 {
                    f.got = 1; // so that its second, empty end is not taken for a new file
                }
                (self.tell)(News::Got(&to));
            }
        }
        Ok(())
    }

    /// Sends to a phone that scanned our code, or to a computer with Quick Share.
    pub(super) fn quick_send(&self, to: &Peer, files: &[Going], t: &Arc<Transfer>, code: Option<&Code>) -> Res<usize> {
        self.quick_give(to, files, t, code).map_err(|e| if t.stop.load(SeqCst) { Fail { code: PAUSED, msg: "Stopped".into() } } else { e })
    }

    fn quick_give(&self, to: &Peer, files: &[Going], t: &Arc<Transfer>, code: Option<&Code>) -> Res<usize> {
        let c = TcpStream::connect_timeout(&to.at, Duration::from_secs(5)).map_err(|_| Fail { code: NETWORK, msg: format!("{} cannot be reached", to.name) })?;
        let _alive = stoppable(&c, t)?;
        let mut l = knock(c, &self.name)?;
        *t.pin.lock().unwrap() = pin_of(&l.auth);
        let proof = code.map(|c| c.sign(&l.auth)).transpose()?;
        l.papers(proof)?;
        let mut intro = Msg::default();
        let mut ids = vec![];
        for f in files {
            let id = u64::from_be_bytes(random()?) >> 1;
            ids.push(id);
            if let Some(n) = &f.text {
                let kind = if n.0.starts_with("https://") || n.0.starts_with("http://") { 2 } else { 1 };
                intro = intro.b(2, Msg::default().b(2, n.0.chars().take(40).collect::<String>()).n(3, kind).n(4, id).n(5, f.size).n(6, id));
                continue;
            }
            let (folder, name) = f.name.rsplit_once('/').unwrap_or(("", &f.name));
            let mime = super::kind(name);
            let sort = match mime.split('/').next() { Some("image") => 1, Some("video") => 2, Some("audio") => 4, _ if name.ends_with(".apk") => 3, _ => 5 };
            let m = Msg::default().b(1, name).n(2, sort).n(3, id).n(4, f.size).b(5, mime).n(6, id);
            intro = intro.b(1, if folder.is_empty() { m } else { m.b(7, folder) });
        }
        l.out().say(1, 2, intro.n(6, 1))?;
        l.c.set_read_timeout(Some(Duration::from_secs(200)))?; // a person has to say yes
        let r = l.note(2)?;
        match Got(&r).at(2).at(3).n(1) {
            1 => {}
            3 => return fail(DISK, format!("{} has no room for this", to.name)),
            4 => return fail(USAGE, format!("{} does not take this kind of file", to.name)),
            5 => return fail(PAUSED, format!("{} did not answer", to.name)),
            _ => return fail(PAUSED, format!("{} said no", to.name)),
        }
        // Whatever it says from now on is only read to notice a stop.
        l.c.set_read_timeout(Some(QUIET))?;
        let (out, stopped) = (l.out.clone(), Arc::new(AtomicBool::new(false)));
        let s2 = stopped.clone();
        let ears = thread::spawn(move || {
            loop {
                match l.next(&|_| false) {
                    Ok(Came::Note(b)) if Got(&b).at(2).n(1) == 6 => break,
                    Ok(Came::Over) | Err(_) => break,
                    _ => {}
                }
            }
            s2.store(true, SeqCst);
        });
        let mut buf = vec![0; CHUNK];
        for (f, id) in files.iter().zip(&ids) {
            if let Some(n) = &f.text {
                out.lock().unwrap().bytes(*id, n.0.as_bytes())?;
                t.done.fetch_add(f.size, SeqCst);
                continue;
            }
            let (mut at, mut file) = (0, None);
            while at < f.size {
                if stopped.load(SeqCst) || t.stop.load(SeqCst) {
                    return fail(PAUSED, if t.stop.load(SeqCst) { "Stopped".into() } else { format!("{} stopped it", to.name) });
                }
                let n = (f.size - at).min(CHUNK as u64) as usize;
                f.wait(at + n as u64, t)?;
                if file.is_none() {
                    file = Some(fs::File::open(&f.path)?);
                }
                file.as_mut().expect("just opened").read_exact(&mut buf[..n]).map_err(|_| Fail { code: DISK, msg: format!("{} changed while it was sent", f.name) })?;
                out.lock().unwrap().part(*id, 2, f.size, at, &buf[..n], false)?;
                at += n as u64;
                t.done.fetch_add(n as u64, SeqCst);
            }
            out.lock().unwrap().part(*id, 2, f.size, f.size, &[], true)?;
        }
        // It hangs up once it has everything.
        let begun = Instant::now();
        while !ears.is_finished() && begun.elapsed() < Duration::from_secs(20) {
            thread::sleep(Duration::from_millis(5));
        }
        let _ = out.lock().unwrap().send(&frame(6, 7, Msg::default()));
        Ok(files.len())
    }
}

// ---- A code for the phone's camera. It opens Quick Share there, without an app.

pub struct Code {
    pair: ::aws_lc_rs::signature::EcdsaKeyPair,
    key: Bytes,
}

impl Code {
    pub fn new() -> Res<Code> {
        use ::aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
        let pair = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING).map_err(oops)?;
        let p = pair.public_key().as_ref();
        let key = [&[0, 0, 2 + (p[64] & 1)], &p[1..33]].concat();
        Ok(Code { pair, key })
    }
    pub fn url(&self) -> String {
        format!("https://quickshare.google/qrcode#key={}", url64(&self.key))
    }
    fn sign(&self, b: &[u8]) -> Res<Bytes> {
        Ok(self.pair.sign(&SystemRandom::new(), b).map_err(oops)?.as_ref().to_vec())
    }
    /// Is this the phone that scanned it? A hidden one gives its name in a way only we can read.
    fn fits(&self, i: &Info) -> Option<String> {
        let (code, token) = (i.code.as_ref()?, derive(&self.key, &[], b"advertisingContext"));
        if same(code, &token[..16]) {
            return Some(i.name.clone().unwrap_or("Your phone".into()));
        }
        use ::aws_lc_rs::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
        let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &derive(&self.key, &[], b"encryptionKey")[..16]).ok()?);
        let (iv, body) = code.split_at_checked(12)?;
        let mut body = body.to_vec();
        let name = key.open_in_place(Nonce::try_assume_unique_for_key(iv).ok()?, Aad::from(&token[..16]), &mut body).ok()?;
        Some(String::from_utf8_lossy(name).into_owned())
    }
}

// ---- Signs on the network: "multicast DNS", which every system has.

const DNS: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(224, 0, 0, 251), 5353);

fn label(out: &mut Bytes, name: &str) {
    for p in name.split('.') {
        out.push(p.len().min(63) as u8);
        out.extend_from_slice(&p.as_bytes()[..p.len().min(63)]);
    }
    out.push(0);
}

/// A name in a DNS packet, and where it ends.
fn read_name(b: &[u8], mut at: usize) -> Option<(String, usize)> {
    let (mut name, mut end) = (String::new(), None);
    for _ in 0..40 {
        let n = *b.get(at)? as usize;
        if n >= 192 {
            end.get_or_insert(at + 2);
            at = (n & 63) << 8 | *b.get(at + 1)? as usize;
        } else if n == 0 {
            return Some((name, end.unwrap_or(at + 1)));
        } else {
            if !name.is_empty() {
                name.push('.');
            }
            name.push_str(std::str::from_utf8(b.get(at + 1..at + 1 + n)?).ok()?);
            at += n + 1;
        }
    }
    None
}

const PTR: u16 = 12;
const TXT: u16 = 16;
const SRV: u16 = 33;
const A: u16 = 1;

struct Sign {
    whole: String,
    host: String,
    port: u16,
    txt: Bytes,
}

impl Sign {
    /// All we have to say, for one of our addresses. `life` in seconds; 0 takes it back.
    fn packet(&self, id: u16, at: Ipv4Addr, life: u32) -> Bytes {
        let mut b = [id.to_be_bytes(), [0x84, 0], [0, 0], [0, 4], [0, 0], [0, 0]].concat();
        let mut name = Bytes::new();
        label(&mut name, &self.whole);
        let mut srv = [&[0; 4][..], &self.port.to_be_bytes()].concat();
        label(&mut srv, &self.host);
        for (who, kind, data) in [(KIND, PTR, name), (&self.whole, SRV, srv), (&self.whole, TXT, self.txt.clone()), (&self.host, A, at.octets().to_vec())] {
            label(&mut b, who);
            // The top bit says that this is the only answer. For the list of devices it is not.
            b.extend([kind, if kind == PTR { 1 } else { 0x8001 }].iter().flat_map(|x| x.to_be_bytes()));
            b.extend(life.to_be_bytes());
            b.extend((data.len() as u16).to_be_bytes());
            b.extend(data);
        }
        b
    }
}

fn asks(b: &[u8], sign: &Sign) -> bool {
    let n = |i: usize| b.get(i..i + 2).map_or(0, |x| u16::from_be_bytes([x[0], x[1]]));
    if b.len() < 12 || b[2] & 0x80 != 0 {
        return false;
    }
    let mut at = 12;
    (0..n(4)).any(|_| {
        let Some((name, end)) = read_name(b, at) else { return false };
        at = end + 4;
        [KIND, &sign.whole, &sign.host].iter().any(|x| x.eq_ignore_ascii_case(&name))
    })
}

/// Devices that an answer speaks of: (their name on the network, where, and what they say about themselves).
fn found(b: &[u8], from: IpAddr) -> Vec<(String, SocketAddr, Info)> {
    let n = |i: usize| b.get(i..i + 2).map_or(0, |x| u16::from_be_bytes([x[0], x[1]]) as usize);
    let (mut ports, mut says, mut at) = (HashMap::new(), vec![], 12);
    if b.len() < 12 || b[2] & 0x80 == 0 {
        return vec![];
    }
    for _ in 0..n(4) {
        let Some((_, end)) = read_name(b, at) else { return vec![] };
        at = end + 4;
    }
    for _ in 0..n(6) + n(8) + n(10) {
        let Some((name, end)) = read_name(b, at) else { break };
        let (kind, len) = (n(end) as u16, n(end + 8));
        let Some(data) = b.get(end + 10..end + 10 + len) else { break };
        at = end + 10 + len;
        if !name.to_ascii_lowercase().ends_with(&KIND.to_ascii_lowercase()) || b[end + 4..end + 8] == [0; 4] {
            continue;
        }
        if kind == SRV && len > 6 {
            ports.insert(name, u16::from_be_bytes([data[4], data[5]]));
        } else if kind == TXT {
            let mut d = data;
            while let [n, more @ ..] = d {
                let Some(v) = more.get(..*n as usize) else { break };
                if let Some(i) = v.strip_prefix(b"n=").and_then(|v| unurl64(std::str::from_utf8(v).ok()?)).and_then(|v| read_info(&v)) {
                    says.push((name.clone(), i));
                }
                d = &more[*n as usize..];
            }
        }
    }
    // The packet came from the device itself, so that is an address that surely works.
    says.into_iter().filter_map(|(name, i)| Some((name.clone(), (from, *ports.get(&name)?).into(), i))).collect()
}

fn ears() -> Option<(UdpSocket, Groups)> {
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).ok()?;
    let _ = s.set_reuse_address(true); // the system itself listens here as well
    #[cfg(all(unix, not(target_os = "solaris")))]
    let _ = s.set_reuse_port(true);
    s.bind(&SockAddr::from(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 5353))).ok()?;
    let mut groups = Groups::new(*DNS.ip());
    groups.join(&s);
    let s: UdpSocket = s.into();
    s.set_read_timeout(Some(Duration::from_millis(300))).ok()?;
    Some((s, groups))
}

/// Says something on every network we are on.
fn shout(s: &UdpSocket, what: impl Fn(Ipv4Addr) -> Bytes) {
    for a in addresses() {
        let _ = socket2::SockRef::from(s).set_multicast_if_v4(&a);
        let _ = s.send_to(&what(a), DNS);
    }
}

fn question() -> Bytes {
    let mut b = [[0, 0], [0, 0], [0, 1], [0, 0], [0, 0], [0, 0]].concat();
    label(&mut b, KIND);
    b.extend([PTR, 1].iter().flat_map(|x| x.to_be_bytes()));
    b
}

impl Me {
    /// Looks for others, and shows us if there is a door to knock on.
    pub(super) fn signs(self: Arc<Self>, port: Option<u16>) -> Res<()> {
        let Some((s, mut groups)) = ears() else { return fail(NETWORK, "Another program does not share the network's list of devices") };
        let id = letters()?;
        let name = url64(&[&[0x23], id.as_bytes(), &[0xFC, 0x9F, 0x5E, 0, 0]].concat());
        let txt = format!("n={}", url64(&info(&self.name)?));
        let sign = Sign { whole: format!("{name}.{KIND}"), host: format!("{}.local", &app::key()?[..12]), port: port.unwrap_or(0), txt: [&[txt.len() as u8], txt.as_bytes()].concat() };
        thread::spawn(move || {
            let (mut buf, mut times, mut next) = ([0; 9000], 0, Instant::now());
            while self.open.load(SeqCst) {
                groups.join(&s);
                if Instant::now() >= next {
                    if port.is_some() {
                        shout(&s, |a| sign.packet(0, a, 120));
                    }
                    shout(&s, |_| question());
                    times += 1;
                    next = Instant::now() + Duration::from_secs(if times < 3 { 1 } else { 20 });
                }
                let Ok((n, from)) = s.recv_from(&mut buf) else { continue };
                if port.is_some() && asks(&buf[..n], &sign) {
                    if from.port() == 5353 {
                        shout(&s, |a| sign.packet(0, a, 120));
                    } else if let Some(a) = addresses().first() {
                        // A simple asker, who wants the answer sent to it alone
                        let _ = s.send_to(&sign.packet(u16::from_be_bytes([buf[0], buf[1]]), *a, 10), from);
                    }
                }
                for (whole, at, i) in found(&buf[..n], from.ip()) {
                    if whole != sign.whole && let Some(name) = i.name.filter(|n| !n.is_empty()) {
                        let p = Peer { name, model: MODEL.into(), kind: if i.phone { "mobile" } else { "desktop" }.into(), print: format!("quick:{whole}"), at, https: true, sure: false };
                        let mut all = self.peers.lock().unwrap();
                        all.retain(|x| x.0.print != p.print);
                        all.push((p, Instant::now()));
                    }
                }
            }
            if port.is_some() {
                shout(&s, |a| sign.packet(0, a, 0));
            }
        });
        Ok(())
    }

    /// Waits for the phone that scans `code`.
    pub fn scanned(&self, code: &Code) -> Res<Peer> {
        let Some((s, _)) = ears() else { return fail(NETWORK, "Another program does not share the network's list of devices") };
        let (mut buf, mut next) = ([0; 9000], Instant::now());
        while !crate::fetch::STOP.load(SeqCst) {
            if Instant::now() >= next {
                shout(&s, |_| question());
                next = Instant::now() + Duration::from_secs(1);
            }
            let Ok((n, from)) = s.recv_from(&mut buf) else { continue };
            for (whole, at, i) in found(&buf[..n], from.ip()) {
                if let Some(name) = code.fits(&i) {
                    return Ok(Peer { name, model: MODEL.into(), kind: "mobile".into(), print: format!("quick:{whole}"), at, https: true, sure: false });
                }
            }
        }
        fail(PAUSED, "Stopped")
    }

    /// Sends to the phone that scanned the code.
    pub fn send_scanned(&self, to: &Peer, files: &[Going], t: &Arc<Transfer>, code: &Code) -> Res<usize> {
        self.quick_send(to, files, t, Some(code))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str, dir: PathBuf, news: Arc<Mutex<Vec<String>>>) -> Arc<Me> {
        let me = Me::hidden(name).ok().unwrap();
        let mut me = Arc::into_inner(me).unwrap();
        let n2 = news.clone();
        me.ask = Box::new(move |o| {
            news.lock().unwrap().push(format!("{} {:?} {:?} {}", o.from.name, o.files.len(), o.text, o.pin.is_some()));
            Some(dir.clone())
        });
        me.tell = Box::new(move |n| if let News::Ends(_, r) = n { n2.lock().unwrap().push(format!("{r:?}")) });
        Arc::new(me)
    }

    #[test]
    fn there_and_back() {
        let d = std::env::temp_dir().join(format!("sf-quick-{}", std::process::id()));
        fs::create_dir_all(d.join("in")).unwrap();
        fs::create_dir_all(d.join("Trip")).unwrap();
        let big: Bytes = (0..3_000_001u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        fs::write(d.join("Trip/é.jpg"), &big).unwrap();
        fs::write(d.join("Trip/empty"), b"").unwrap();
        let news = Arc::new(Mutex::new(vec![]));
        let b = device("B", d.join("in"), news.clone());
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap();
        let b2 = b.clone();
        thread::spawn(move || (0..2).for_each(|_| { let (c, from) = l.accept().unwrap(); b2.quick_take(c, from).ok().unwrap(); }));
        let a = Me::hidden("Ann’s laptop").ok().unwrap();
        let to = Peer { name: "B".into(), model: MODEL.into(), kind: String::new(), print: String::new(), at, https: true, sure: false };
        let files = gather(&[d.join("Trip")]).ok().unwrap();
        let t = Arc::new(Transfer { total: 3_000_001, ..Default::default() });
        let r = a.quick_send(&to, &files, &t, Some(&Code::new().ok().unwrap()));
        assert!(r.is_ok(), "{}", r.err().unwrap().msg);
        assert_eq!(t.done.load(SeqCst), 3_000_001);
        assert!(fs::read(d.join("in/Trip/é.jpg")).unwrap() == big);
        assert_eq!(fs::read(d.join("in/Trip/empty")).unwrap(), b"");
        assert_eq!(fs::read_dir(d.join("in")).unwrap().count(), 1, "nothing left behind");
        let t = Arc::new(Transfer::default());
        assert!(a.quick_send(&to, &[Going::text("https://a.b/c ✓").ok().unwrap()], &t, None).is_ok());
        thread::sleep(Duration::from_millis(300));
        assert_eq!(*news.lock().unwrap(), ["Ann’s laptop 2 None true", "Ok(())", "Ann’s laptop 1 Some(\"https://a.b/c ✓\") false"]);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn one_door_for_both() {
        let d = std::env::temp_dir().join(format!("sf-door-{}", std::process::id()));
        fs::create_dir_all(d.join("in")).unwrap();
        fs::write(d.join("a.txt"), b"through the same door").unwrap();
        let to = d.join("in");
        let b = Me::start("B", Box::new(move |_| Some(to.clone())), Box::new(|_| {})).ok().unwrap().with_quick_share(true);
        let at: SocketAddr = (Ipv4Addr::LOCALHOST, b.port).into();
        let a = Me::hidden("A").ok().unwrap();
        let peer = Peer { name: "B".into(), model: MODEL.into(), kind: String::new(), print: String::new(), at, https: true, sure: false };
        // Both have this computer's identity here, so find() would rightly say "that is me".
        let r = super::super::talk(&peer, "register", &a.card(), Duration::from_secs(5));
        assert!(r.is_ok_and(|(code, card, _)| code == 200 && card["alias"] == "B"), "LocalSend's way");
        let r = a.quick_send(&peer, &gather(&[d.join("a.txt")]).ok().unwrap(), &Arc::new(Transfer::default()), None);
        assert!(r.is_ok(), "{}", r.err().unwrap().msg);
        assert_eq!(fs::read(d.join("in/a.txt")).unwrap(), b"through the same door");
        b.close();
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn signs_can_be_read() {
        let i = info("Studio é").ok().unwrap();
        let txt = format!("n={}", url64(&i));
        let s = Sign { whole: format!("I0FCREX8n14AAA.{KIND}"), host: "x.local".into(), port: 4242, txt: [&[txt.len() as u8], txt.as_bytes()].concat() };
        let all = found(&s.packet(0, Ipv4Addr::LOCALHOST, 120), Ipv4Addr::new(1, 2, 3, 4).into());
        assert_eq!((all.len(), all[0].1.to_string(), all[0].2.name.as_deref()), (1, "1.2.3.4:4242".into(), Some("Studio é")));
        assert!(found(&s.packet(0, Ipv4Addr::LOCALHOST, 0), Ipv4Addr::LOCALHOST.into()).is_empty(), "taken back");
        assert!(asks(&question(), &s) && !asks(&s.packet(0, Ipv4Addr::LOCALHOST, 9), &s));
        // Nonsense from the network must not end the program
        let good = s.packet(0, Ipv4Addr::LOCALHOST, 120);
        for n in 0..good.len() {
            let mut bad = good.clone();
            bad[n] ^= 0xff;
            found(&bad, Ipv4Addr::LOCALHOST.into());
            found(&good[..n], Ipv4Addr::LOCALHOST.into());
            asks(&bad, &s);
            read_info(&bad);
        }
    }

    #[test]
    fn a_scanned_code_is_known_again() {
        let c = Code::new().ok().unwrap();
        assert!(c.url().starts_with("https://quickshare.google/qrcode#key=AAA") && unurl64(c.url().split('=').nth(1).unwrap()).unwrap().len() == 35);
        let token = derive(&c.key, &[], b"advertisingContext")[..16].to_vec();
        assert_eq!(c.fits(&Info { name: Some("Pixel".into()), phone: true, code: Some(token.clone()) }).as_deref(), Some("Pixel"));
        assert!(c.fits(&Info { name: Some("Pixel".into()), phone: true, code: Some(vec![1; 16]) }).is_none());
        use ::aws_lc_rs::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
        let k = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &derive(&c.key, &[], b"encryptionKey")[..16]).unwrap());
        let mut body = "Ann’s Pixel".as_bytes().to_vec();
        k.seal_in_place_append_tag(Nonce::assume_unique_for_key([7; 12]), Aad::from(&token[..]), &mut body).unwrap();
        assert_eq!(c.fits(&Info { name: None, phone: true, code: Some([&[7; 12][..], &body].concat()) }).as_deref(), Some("Ann’s Pixel"));
    }

    #[test]
    fn the_number_to_compare() {
        // From Chromium's own test
        assert_eq!(pin_of(&[]), "0000");
        assert_eq!(pin_of(&[1, 2, 255]).len(), 4);
        assert_eq!(derive(&[0x0b; 22], &sha_hex("000102030405060708090a0b0c"), &sha_hex("f0f1f2f3f4f5f6f7f8f9"))[..8], sha_hex("3cb25f25faacd57a")[..]);
    }
}
