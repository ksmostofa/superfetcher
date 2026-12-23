//! Runs the real program against a local server that misbehaves.
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Command, Output},
    sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering::SeqCst}},
    thread,
    time::{Duration, Instant},
};

fn bytes(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E3779B97F4A7C15) | 1;
    (0..n).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 32) as u8 }).collect()
}

fn sha(b: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// Contents and SHA-256 by name.
type Files = HashMap<String, (Arc<Vec<u8>>, String)>;

#[derive(Default)]
struct Site {
    muted: AtomicUsize,
    files: Mutex<Files>,
    sent: AtomicUsize,
    live: AtomicUsize,
    peak: AtomicUsize,
    refused: AtomicUsize,
    hits: AtomicUsize,
    /// Requests that carried the login.
    told: AtomicUsize,
    rules: Rules,
    down: Mutex<Option<Instant>>,
}

#[derive(Default, Clone)]
struct Rules {
    no_ranges: bool,
    max_live: Option<usize>,
    /// Close the connection after this many body bytes, every time.
    cut: Option<usize>,
    /// Pause per 64 KB.
    slow: Duration,
    /// The nth request never sends anything.
    hang: Option<usize>,
    /// So many requests for the end of the file never get an answer.
    mute: usize,
    /// Everything is refused for this long, starting with the nth request.
    outage: Option<(usize, Duration)>,
    /// The address stops working for good after this many requests.
    dies: Option<usize>,
    /// Every nth request is dropped without an answer.
    flaky: Option<usize>,
    /// Swap the contents after this many requests.
    swap: Option<usize>,
    redirect: bool,
    /// Signed links stop working after this many uses.
    expire: Option<usize>,
}

fn serve(rules: Rules, files: &[(&str, &[u8])]) -> (String, Arc<Site>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let site = Arc::new(Site { rules, ..Default::default() });
    for (n, b) in files {
        site.files.lock().unwrap().insert(n.to_string(), (Arc::new(b.to_vec()), sha(b)));
    }
    let s = site.clone();
    thread::spawn(move || {
        for c in l.incoming().flatten() {
            let s = s.clone();
            thread::spawn(move || while one(&s, &c).is_some() {});
        }
    });
    (base, site)
}

fn one(s: &Site, c: &TcpStream) -> Option<()> {
    let (mut r, mut w, mut line) = (BufReader::new(c), c, String::new());
    r.read_line(&mut line).ok().filter(|n| *n > 0)?;
    let path = line.split(' ').nth(1)?.to_string();
    let (mut range, mut if_range, mut secret) = (None, None, false);
    loop {
        line.clear();
        r.read_line(&mut line).ok()?;
        let Some((k, v)) = line.trim().split_once(':') else { break };
        match k.to_lowercase().as_str() {
            "range" => {
                let (a, b) = v.trim().strip_prefix("bytes=")?.split_once('-')?;
                range = Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?));
            }
            "if-range" => if_range = Some(v.trim().to_string()),
            "x-secret" => secret = true,
            _ => {}
        }
    }
    if secret {
        s.told.fetch_add(1, SeqCst);
    }
    let k = &s.rules;
    let mut reply = |code: &str, head: &str, body: &[u8]| {
        w.write_all(format!("HTTP/1.1 {code}\r\nContent-Length: {}\r\n{head}\r\n", body.len()).as_bytes()).ok()?;
        w.write_all(body).ok()
    };
    let (name, query) = path[1..].split_once('?').unwrap_or((&path[1..], ""));
    if k.redirect && query.is_empty() && !name.contains("sha") && !name.contains("SHA") {
        return reply("302 Found", &format!("Location: /{name}?signed={}\r\n", s.hits.load(SeqCst)), b"");
    }
    let Some((mut data, mut sum)) = s.files.lock().unwrap().get(name).cloned() else {
        return reply("404 Not Found", "", b"no");
    };
    if name.contains("sha") || name.contains("SHA") {
        return reply("200 OK", "", &data);
    }
    let hit = s.hits.fetch_add(1, SeqCst) + 1;
    if let Some(n) = k.expire {
        let born: usize = query.strip_prefix("signed=")?.parse().ok()?;
        if hit > born + n {
            return reply("403 Forbidden", "", b"");
        }
    }
    if k.flaky.is_some_and(|n| hit.is_multiple_of(n)) {
        let _ = c.shutdown(std::net::Shutdown::Both);
        return None;
    }
    if let Some((n, len)) = k.outage
        && hit >= n
        && s.down.lock().unwrap().get_or_insert_with(Instant::now).elapsed() < len
    {
        let _ = c.shutdown(std::net::Shutdown::Both);
        return None;
    }
    if k.dies.is_some_and(|n| hit > n) {
        return reply("403 Forbidden", "", b"");
    }
    if name == "secret" && !secret {
        return reply("401 Unauthorized", "", b"");
    }
    if k.swap.is_some_and(|n| hit > n) {
        data = Arc::new(bytes(data.len(), 999));
        sum = "swapped-contents".into();
    }
    let live = s.live.fetch_add(1, SeqCst) + 1;
    s.peak.fetch_max(live, SeqCst);
    struct Leave<'a>(&'a AtomicUsize);
    impl Drop for Leave<'_> {
        fn drop(&mut self) {
            self.0.fetch_sub(1, SeqCst);
        }
    }
    let _leave = Leave(&s.live);
    if k.max_live.is_some_and(|m| live > m) {
        s.refused.fetch_add(1, SeqCst);
        return reply("429 Too Many Requests", "Retry-After: 0\r\n", b"");
    }
    if k.hang == Some(hit) {
        thread::sleep(Duration::from_secs(60));
        return None;
    }
    let tag = format!("\"{}\"", &sum[..16]);
    let part = range.filter(|_| !k.no_ranges && if_range.as_ref().is_none_or(|t| *t == tag));
    let (a, b) = part.map_or((0, data.len()), |(a, b)| (a, (b + 1).min(data.len())));
    if a > 0 && b == data.len() && s.muted.fetch_add(1, SeqCst) < k.mute {
        thread::sleep(Duration::from_secs(60));
        return None;
    }
    let head = match part {
        Some(_) if a >= data.len() => {
            return reply("416 Range Not Satisfiable", &format!("Content-Range: bytes */{}\r\n", data.len()), b"");
        }
        Some(_) => format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{}/{}\r\n", b - 1, data.len()),
        None => "HTTP/1.1 200 OK\r\n".into(),
    };
    let mut w = c;
    w.write_all(format!("{head}ETag: {tag}\r\nContent-Length: {}\r\n\r\n", b - a).as_bytes()).ok()?;
    let mut sent = 0;
    for chunk in data[a..b].chunks(64 << 10) {
        if k.cut.is_some_and(|c| sent >= c) {
            let _ = c.shutdown(std::net::Shutdown::Both);
            return None;
        }
        w.write_all(chunk).ok()?;
        sent += chunk.len();
        s.sent.fetch_add(chunk.len(), SeqCst);
        thread::sleep(k.slow);
    }
    Some(())
}

struct Box_(PathBuf);
impl Box_ {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("superfetcher-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("out")).unwrap();
        Box_(d)
    }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_superfetcher"));
        c.args(args).current_dir(self.0.join("out")).env("XDG_DATA_HOME", self.0.join("data"));
        c
    }
    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }
    fn read(&self, f: &str) -> Vec<u8> {
        fs::read(self.0.join("out").join(f)).unwrap_or_else(|e| panic!("{f}: {e}"))
    }
    fn leftovers(&self) -> Vec<String> {
        fs::read_dir(self.0.join("out")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.starts_with('.')).collect()
    }
}
impl Drop for Box_ {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn good(o: &Output) {
    assert!(o.status.success(), "{:?}\n{}", o.status, String::from_utf8_lossy(&o.stderr));
}

fn check(name: &str, rules: Rules, size: usize) -> (Arc<Site>, Duration) {
    let (b, data) = (Box_::new(name), bytes(size, 1));
    let (url, site) = serve(rules, &[("f.bin", &data)]);
    let t = Instant::now();
    good(&b.run(&[&format!("{url}/f.bin")]));
    assert!(b.read("f.bin") == data, "contents differ");
    assert_eq!(b.leftovers(), [""; 0]);
    (site, t.elapsed())
}

const MB: usize = 1 << 20;

#[test]
fn plain_sizes() {
    for (i, n) in [0, 1, MB - 1, MB, MB + 1, 9 * MB + 7].into_iter().enumerate() {
        check(&format!("size{i}"), Rules::default(), n);
    }
}

#[test]
fn small_file_takes_one_request() {
    let (site, _) = check("small", Rules::default(), 1000);
    assert_eq!(site.hits.load(SeqCst), 1);
}

#[test]
fn server_without_ranges() {
    check("noranges", Rules { no_ranges: true, ..Default::default() }, 5 * MB);
}

#[test]
fn server_with_a_connection_limit() {
    let (site, _) = check("limit", Rules { max_live: Some(3), slow: Duration::from_millis(5), ..Default::default() }, 24 * MB);
    assert!(site.hits.load(SeqCst) < 80, "kept hammering: {} requests", site.hits.load(SeqCst));
}

#[test]
fn connections_that_keep_dropping() {
    let (site, _) = check("cut", Rules { cut: Some(700_000), ..Default::default() }, 12 * MB);
    assert!(site.sent.load(SeqCst) < 14 * MB, "sent {} for 12 MB", site.sent.load(SeqCst));
}

#[test]
fn one_failing_connection_does_not_hold_up_the_rest() {
    let (_, t) = check("flaky", Rules { flaky: Some(4), slow: Duration::from_millis(5), ..Default::default() }, 40 * MB);
    assert!(t < Duration::from_secs(8), "took {t:?}");
}

#[test]
fn the_network_going_away_for_a_while() {
    let (_, t) = check("outage", Rules { outage: Some((6, Duration::from_secs(5))), cut: Some(2 * MB), slow: Duration::from_millis(5), ..Default::default() }, 40 * MB);
    assert!(t > Duration::from_secs(5) && t < Duration::from_secs(16), "took {t:?}");
}

#[test]
fn a_connection_that_goes_silent() {
    let (_, t) = check("hang", Rules { hang: Some(3), slow: Duration::from_millis(5), ..Default::default() }, 16 * MB);
    assert!(t < Duration::from_secs(30), "took {t:?}");
}

#[test]
fn help_that_goes_silent_too() {
    let (_, t) = check("mute", Rules { mute: 4, slow: Duration::from_millis(5), ..Default::default() }, 3 * MB);
    assert!(t < Duration::from_secs(6), "took {t:?}");
}

#[test]
fn signed_links_that_expire() {
    check("expire", Rules { redirect: true, expire: Some(6), slow: Duration::from_millis(3), ..Default::default() }, 30 * MB);
}

#[test]
fn file_replaced_midway_is_never_mixed() {
    // Swapped after a different number of requests each time. Big pieces may finish
    // before the swap, which is fine; what may never happen is some of each.
    let (old, new) = (bytes(20 * MB, 1), bytes(20 * MB, 999));
    let mut again = 0;
    for after in 1..=6 {
        let b = Box_::new(&format!("swap{after}"));
        let (url, _) = serve(Rules { swap: Some(after), slow: Duration::from_millis(3), ..Default::default() }, &[("f.bin", &old)]);
        // It notices, and starts over with the new file by itself.
        good(&b.run(&[&format!("{url}/f.bin")]));
        let got = b.read("f.bin");
        assert!(got == old || got == new, "mixed contents, swapped after {after}");
        again += (got == new) as u32;
    }
    assert!(again >= 1, "the swap was never noticed");
}

#[test]
#[cfg(unix)]
fn killed_without_warning_then_resumed() {
    let (b, data) = (Box_::new("kill"), bytes(40 * MB, 1));
    let (url, site) = serve(Rules { slow: Duration::from_millis(40), ..Default::default() }, &[("f.bin", &data)]);
    let u = format!("{url}/f.bin");
    let mut c = b.cmd(&[&u, "-c", "4"]).spawn().unwrap();
    let begun = Instant::now();
    while site.sent.load(SeqCst) < 16 * MB && begun.elapsed() < Duration::from_secs(60) {
        thread::sleep(Duration::from_millis(10));
    }
    c.kill().unwrap(); // SIGKILL
    c.wait().unwrap();
    assert!(!b.0.join("out/f.bin").exists());
    let first = site.sent.load(SeqCst);
    good(&b.run(&[&u]));
    assert!(b.read("f.bin") == data);
    let total = site.sent.load(SeqCst);
    assert!(first > 10 * MB, "{first}");
    assert!(total < 40 * MB + first / 2, "downloaded {total} in all, {first} before the kill");
}

#[test]
fn same_download_twice_at_once() {
    let (b, data) = (Box_::new("twice"), bytes(8 * MB, 1));
    let (url, _) = serve(Rules { slow: Duration::from_millis(10), ..Default::default() }, &[("f.bin", &data)]);
    let u = format!("{url}/f.bin");
    let (mut x, mut y) = (b.cmd(&[&u, "-o", "f.bin"]).spawn().unwrap(), b.cmd(&[&u, "-o", "f.bin"]).spawn().unwrap());
    assert!(x.wait().unwrap().success() && y.wait().unwrap().success());
    assert!(b.read("f.bin") == data);
    assert_eq!(b.leftovers(), [""; 0]);
}

#[test]
fn checksums() {
    let (b, data) = (Box_::new("sums"), bytes(3 * MB, 1));
    let sums = format!("{}  other\n{} *f.bin\n", "0".repeat(64), sha(&data));
    let wrong = format!("{}  g.bin\n", "0".repeat(64));
    let (url, _) = serve(Rules::default(), &[("f.bin", &data), ("SHA256SUMS", sums.as_bytes()), ("g.bin", &data), ("g.bin.sha256", wrong.as_bytes())]);
    let o = b.run(&[&format!("{url}/f.bin"), "--json"]);
    good(&o);
    assert!(String::from_utf8_lossy(&o.stdout).contains("\"verified_against\":\"published\""));
    let o = b.run(&[&format!("{url}/g.bin")]);
    assert_eq!(o.status.code(), Some(4));
    assert!(!b.0.join("out/g.bin").exists());
    assert_eq!(b.leftovers(), [""; 0]);
}

#[test]
fn failures_have_their_own_codes_and_keep_the_old_file() {
    let b = Box_::new("codes");
    let (url, _) = serve(Rules::default(), &[("secret", b"x")]);
    fs::write(b.0.join("out/keep"), "mine").unwrap();
    assert_eq!(b.run(&[&format!("{url}/none"), "-o", "keep"]).status.code(), Some(3));
    assert_eq!(b.read("keep"), b"mine");
    assert_eq!(b.run(&["gopher://x/y"]).status.code(), Some(2));
    assert_eq!(b.run(&[&format!("{url}/secret")]).status.code(), Some(1));
    good(&b.run(&[&format!("{url}/secret"), "-H", "X-Secret: 1"]));
}

#[test]
fn a_repeat_costs_almost_nothing_and_notices_edits() {
    let (b, data) = (Box_::new("repeat"), bytes(30 * MB, 1));
    let (url, site) = serve(Rules::default(), &[("f.bin", &data), ("f.bin.sha256", sha(&data).as_bytes())]);
    let u = format!("{url}/f.bin");
    good(&b.run(&[&u]));
    let first = site.sent.load(SeqCst);
    good(&b.run(&[&u, "-o", "copy.bin"]));
    assert!(b.read("copy.bin") == data);
    assert!(site.sent.load(SeqCst) - first <= 1);
    // Damaged local copies must not be passed on.
    for f in ["f.bin", "copy.bin"] {
        let mut d = b.read(f);
        d[5] ^= 1;
        fs::write(b.0.join("out").join(f), d).unwrap();
    }
    good(&b.run(&[&u, "-o", "third.bin"]));
    assert!(b.read("third.bin") == data);
}

#[test]
fn a_repeat_without_a_checksum_relies_on_the_servers_version_tag() {
    let (b, data) = (Box_::new("etag"), bytes(20 * MB, 1));
    let (url, site) = serve(Rules { swap: Some(40), ..Default::default() }, &[("f.bin", &data)]);
    let u = format!("{url}/f.bin");
    good(&b.run(&[&u]));
    let first = site.sent.load(SeqCst);
    good(&b.run(&[&u, "-o", "copy.bin"]));
    assert!(b.read("copy.bin") == data);
    assert!(site.sent.load(SeqCst) - first <= 1);
    site.hits.store(100, SeqCst); // the file changes on the server
    good(&b.run(&[&u, "-o", "new.bin"]));
    assert!(b.read("new.bin") == bytes(20 * MB, 999));
}

#[test]
fn the_speed_limit_holds() {
    let (b, data) = (Box_::new("limit-speed"), bytes(4 * MB, 1));
    for (i, no_ranges) in [false, true].into_iter().enumerate() {
        let (url, _) = serve(Rules { no_ranges, ..Default::default() }, &[("f.bin", &data)]);
        let t = Instant::now();
        good(&b.run(&[&format!("{url}/f.bin"), "--limit", "1M", "-o", &format!("f{i}")]));
        let t = t.elapsed().as_secs_f64();
        assert!(t > 3.5 && t < 15., "4.2 MB at 1 MB/s took {t:.1} s");
    }
}

#[test]
fn an_expired_link_continues_with_a_new_one() {
    let (b, data) = (Box_::new("relink"), bytes(30 * MB, 1));
    let slow = Duration::from_millis(12);
    // The first address starts refusing everything partway through.
    let (old, _) = serve(Rules { dies: Some(6), slow, ..Default::default() }, &[("f.bin", &data)]);
    let (new, site) = serve(Rules { slow, ..Default::default() }, &[("f.bin", &data)]);
    let o = b.run(&[&format!("{old}/f.bin")]);
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("Paste a new one"), "{}", String::from_utf8_lossy(&o.stderr));
    good(&b.run(&[&format!("{new}/f.bin"), "--replaces", &format!("{old}/f.bin")]));
    assert!(b.read("f.bin") == data);
    assert!(site.sent.load(SeqCst) < 28 * MB, "started over: {}", site.sent.load(SeqCst));
    assert_eq!(b.leftovers(), [""; 0]);
}

#[test]
fn proxies_are_used() {
    let (b, data) = (Box_::new("proxy"), bytes(3 * MB, 1));
    let (url, _) = serve(Rules::default(), &[("f.bin", &data)]);
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = format!("http://{}", l.local_addr().unwrap());
    let used = Arc::new(AtomicUsize::new(0));
    let n = used.clone();
    thread::spawn(move || {
        for c in l.incoming().flatten() {
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            let to = line.split(' ').nth(1).unwrap().to_string();
            assert!(line.starts_with("CONNECT "), "{line}");
            while { line.clear(); r.read_line(&mut line).unwrap() > 2 } {}
            n.fetch_add(1, SeqCst);
            let up = TcpStream::connect(to).unwrap();
            (&c).write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
            let (mut up2, mut c2) = (up.try_clone().unwrap(), c.try_clone().unwrap());
            thread::spawn(move || std::io::copy(&mut r, &mut up2));
            thread::spawn(move || std::io::copy(&mut &up, &mut c2));
        }
    });
    let o = b.cmd(&[&format!("{url}/f.bin")]).env("http_proxy", &proxy).env("https_proxy", &proxy).env("all_proxy", &proxy)
        .env_remove("no_proxy").env_remove("NO_PROXY").output().unwrap();
    good(&o);
    assert!(b.read("f.bin") == data);
    assert!(used.load(SeqCst) > 0, "the proxy was bypassed");
}

#[test]
fn it_learns_what_a_server_puts_up_with() {
    let (b, data) = (Box_::new("learn"), bytes(24 * MB, 1));
    let (url, site) = serve(Rules { max_live: Some(3), slow: Duration::from_millis(5), ..Default::default() }, &[("f.bin", &data)]);
    let u = format!("{url}/f.bin");
    good(&b.run(&[&u]));
    assert!(site.refused.load(SeqCst) > 0, "the first time it has to find out");
    let known = fs::read_to_string(b.0.join("data/superfetcher/servers.json")).unwrap();
    // Three at most. Fewer is fine: on a busy machine it may meet the limit sooner.
    assert!((1..=3).any(|n| known.contains(&format!("\"most\":{n}}}")) || known.contains(&format!("\"most\":{n},"))), "{known}");
    // Forget the file but not the lesson. (Refusals are not compared: the server still counts
    // a connection for a moment after we drop it.)
    fs::remove_file(b.0.join("out/f.bin")).unwrap();
    good(&b.run(&[&u]));
    assert!(b.read("f.bin") == data);
}

#[test]
fn a_site_that_answers_every_address_costs_nothing_extra() {
    let (b, data) = (Box_::new("catchall"), bytes(6 * MB, 1));
    let names = ["f.bin", "f.bin.sha256", "SHA256SUMS", "SHASUMS256.txt", "sha256sums.txt"];
    let (url, site) = serve(Rules { slow: Duration::from_millis(5), ..Default::default() }, &names.map(|n| (n, &data[..])));
    good(&b.run(&[&format!("{url}/f.bin")]));
    assert!(b.read("f.bin") == data);
    // The test server counts checksum files too, once they are sent through it.
    assert!(site.sent.load(SeqCst) <= 6 * MB);
}

/// A ZIP of stored members: (name, time, data).
fn zip(members: &[(&str, u32, &[u8])]) -> Vec<u8> {
    let (mut out, mut dir) = (vec![], vec![]);
    for (n, time, d) in members {
        let at = out.len() as u32;
        let mut mid = vec![20, 0, 0, 0, 0, 0];
        mid.extend(time.to_le_bytes());
        mid.extend(crc32fast::hash(d).to_le_bytes());
        mid.extend((d.len() as u32).to_le_bytes());
        mid.extend((d.len() as u32).to_le_bytes());
        mid.extend((n.len() as u16).to_le_bytes());
        mid.extend([0, 0]);
        out.extend(b"PK\x03\x04");
        out.extend(&mid);
        out.extend(n.as_bytes());
        out.extend(*d);
        dir.extend(b"PK\x01\x02\x14\x00");
        dir.extend(&mid);
        dir.extend([0; 10]);
        dir.extend(at.to_le_bytes());
        dir.extend(n.as_bytes());
    }
    let at = out.len() as u32;
    out.extend(&dir);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend([members.len() as u8, 0, members.len() as u8, 0]);
    out.extend((dir.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}

fn versions() -> (Vec<u8>, Vec<u8>) {
    let (a, b, c, d) = (bytes(9 * MB, 1), bytes(6 * MB, 2), bytes(2 * MB, 3), bytes(2 * MB, 4));
    let small = bytes(3000, 5);
    let old = zip(&[("app-1/a", 1, &a), ("app-1/b", 1, &b), ("app-1/s", 1, &small), ("app-1/c", 1, &c)]);
    // Renamed, re-dated, reordered, and with one member changed.
    let new = zip(&[("app-2/b", 9, &b), ("app-2/a", 9, &a), ("app-2/s", 9, &small), ("app-2/c", 9, &d)]);
    (old, new)
}

#[test]
fn an_update_fetches_only_what_changed() {
    let (old, new) = versions();
    let b = Box_::new("update");
    let (url, site) = serve(Rules::default(), &[("app-1.0.zip", &old), ("app-1.1.zip", &new),
        ("SHA256SUMS", format!("{}  app-1.0.zip\n{}  app-1.1.zip\n", sha(&old), sha(&new)).as_bytes())]);
    good(&b.run(&[&format!("{url}/app-1.0.zip")]));
    let first = site.sent.load(SeqCst);
    let o = b.run(&[&format!("{url}/app-1.1.zip"), "--json"]);
    good(&o);
    assert!(b.read("app-1.1.zip") == new);
    let cost = site.sent.load(SeqCst) - first;
    assert!(cost < 4 * MB, "sent {cost} of {}: {}", new.len(), String::from_utf8_lossy(&o.stdout));
}

#[test]
fn a_misleading_old_version_is_caught() {
    let (mut old, new) = versions();
    let b = Box_::new("mislead");
    old[1000] ^= 1; // its directory still claims the original contents
    fs::write(b.0.join("out/app-1.0.zip"), &old).unwrap();
    let (url, _) = serve(Rules::default(), &[("app-1.1.zip", &new), ("app-1.1.zip.sha256", sha(&new).as_bytes())]);
    good(&b.run(&[&format!("{url}/app-1.1.zip")]));
    assert!(b.read("app-1.1.zip") == new);
}

#[test]
fn without_a_checksum_nothing_is_reused() {
    let (old, new) = versions();
    let b = Box_::new("nosum");
    fs::write(b.0.join("out/app-1.0.zip"), &old).unwrap();
    let (url, _) = serve(Rules::default(), &[("app-1.1.zip", &new)]);
    let o = b.run(&[&format!("{url}/app-1.1.zip"), "--json"]);
    good(&o);
    assert!(String::from_utf8_lossy(&o.stdout).contains("\"reused_bytes\":0"));
}

#[test]
fn mirrors_share_the_work_and_bad_ones_are_skipped() {
    let (b, data) = (Box_::new("mirror"), bytes(30 * MB, 1));
    let slow = Rules { slow: Duration::from_millis(8), ..Default::default() };
    let (u1, _) = serve(slow.clone(), &[("f.bin", &data)]);
    let (u2, s2) = serve(slow, &[("f.bin", &data)]);
    let (u3, _) = serve(Rules::default(), &[("f.bin", b"something else")]);
    good(&b.run(&[&format!("{u1}/f.bin"), "--mirror", &format!("{u2}/f.bin"), "--mirror", &format!("{u3}/f.bin"), "--sha256", &sha(&data)]));
    assert!(b.read("f.bin") == data);
    assert!(s2.sent.load(SeqCst) > 5 * MB);
}


#[test]
fn metalinks_use_every_mirror_and_leak_no_login() {
    let (b, data) = (Box_::new("metalink"), bytes(9 * MB, 1));
    let (far, other) = serve(Rules::default(), &[("x/f.bin", &data)]);
    let list = |sum: &str| format!(r#"<metalink xmlns="urn:ietf:params:xml:ns:metalink"><file name="../../f.bin"><hash type="sha-256">{sum}</hash><url priority="1">{far}/gone</url><url priority="2">{far}/x/f.bin</url></file></metalink>"#);
    let (url, site) = serve(Rules::default(), &[("good.meta4", list(&sha(&data)).as_bytes()), ("bad.meta4", list(&"0".repeat(64)).as_bytes())]);
    good(&b.run(&[&format!("{url}/good.meta4"), "-H", "X-Secret: 1"]));
    assert!(b.read("f.bin") == data);
    assert!(site.told.load(SeqCst) > 0 && other.told.load(SeqCst) == 0, "a login went to a server the user did not name");
    assert_eq!(b.run(&[&format!("{url}/bad.meta4"), "-o", "g.bin"]).status.code(), Some(4));
    assert!(!b.0.join("out/g.bin").exists());
}
