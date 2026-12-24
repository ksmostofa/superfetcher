mod ahead;
mod app;
mod around;
mod aria;
mod browser;
mod clip;
mod deliver;
mod fetch;
mod extras;
mod follow;
mod ftp;
mod give;
mod hls;
mod index;
mod inside;
mod link;
mod mcp;
mod metalink;
mod mirror;
mod mp4;
mod nearby;
mod net;
mod play;
mod race;
mod remote;
mod rules;
mod share;
mod site;
mod swap;
mod tools;
mod tray;
mod torrent;
mod ui;
mod util;
mod video;
mod zip;

use fetch::{Job, LIMIT, STOP, Source, gulp, throttle};
use net::*;
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::exit,
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst}},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use ui::{Mode, Ui, size as human, span};
use util::*;

const HELP: &str = "\
superfetcher: a downloader that skips the bytes you already have

Takes links to files, streams, pages with a video or photos (YouTube, X, Instagram,
TikTok and thousands more), magnet links, .torrent files and Metalink files.
photo[01-20].jpg means twenty links.

  superfetcher URL...              save into the current folder
  superfetcher URL -o FILE         save to an exact path, replacing it only on success
  superfetcher send FILE...        send to a phone or computer nearby (LocalSend works too)
  superfetcher receive             get files from one
  superfetcher add URL...          put links in the app's list; see also list, pause,
                                   resume, first, remove, set, follow (superfetcher list --help)
  superfetcher look URL            what a page has: sizes of a video, sound, photos
  superfetcher play URL            watch or listen while it downloads
  superfetcher app                 open the app (--no-open only prints its address)
  superfetcher setup               add it to your app menu and browser
  superfetcher race                race the downloaders on this computer (--quick, --trouble, --json)
  superfetcher mcp                 serve AI agents over the Model Context Protocol

  -d, --dir DIR          save into DIR
  -H, --header 'K: V'    send a header (only to the URL's own host)
      --sha256 HEX       require this checksum
      --from FILE        an older version to reuse parts of (ZIP-based formats)
      --mirror URL       another source for the same file; needs a known checksum
      --audio            only the sound of a video
      --quality N        at most N lines of picture, such as 1080
      --login BROWSER    use your own login from that browser, such as firefox
      --subs             put the subtitles in the video
      --only WHICH       some files of a torrent or ZIP: 1,3-5 or '*.pdf' (? lists)
      --grab             all files a page links to; with --only '*.pdf' just those
      --sort             into a folder for each kind: Videos, Music, Documents...
      --unpack           unpack archives when they are here
      --site             save the whole website for reading offline: all pages below URL
      --raw              save the page or .torrent itself, not the video or files
  -c, --connections N    most connections to use (default 32, or 64 over satellite)
      --limit SPEED      most to use per second, like 500K or 2M
      --proxy URL        go through a proxy: http://, socks4:// or socks5://
      --replaces URL     continue a download whose link expired, using this new one
      --fresh            download everything, reuse nothing
      --json             one JSON object per line on stdout
  -q, --quiet            print only errors
  -V, --version

Run the same command again to resume. Without --proxy, the usual environment
variables count; GITHUB_TOKEN raises GitHub's checksum lookup limit.

Exit codes: 0 done, 1 network, 2 usage, 3 not found, 4 wrong checksum,
5 disk, 130 interrupted (can be resumed)";

#[derive(Default, Clone)]
pub struct Opts {
    /// Only the sound of a video.
    audio: bool,
    /// The most lines a video may have, such as 1080. 0: the best there is.
    quality: u32,
    subs: bool,
    /// Which files of a torrent or ZIP: numbers or patterns.
    only: Option<String>,
    /// What to call it, when the server does not decide.
    name: Option<String>,
    /// Save what the address holds, not what it leads to.
    raw: bool,
    /// The address is a page; what it links to is wanted.
    grab: bool,
    /// The whole website, for reading it offline.
    site: bool,
    /// A folder for each kind of file.
    sort: bool,
    unpack: bool,
    /// Where to leave the .torrent of what was downloaded, for sharing it afterwards.
    keep: Option<PathBuf>,
    urls: Vec<String>,
    out: Option<PathBuf>,
    dir: PathBuf,
    headers: Vec<(String, String)>,
    sha256: Option<String>,
    from: Option<PathBuf>,
    mirrors: Vec<String>,
    replaces: Option<String>,
    /// 0: we decide.
    connections: usize,
    fresh: bool,
    json: bool,
    quiet: bool,
    /// Run by the app or the agent server: a closed stdin means pause.
    child: bool,
}

impl Opts {
    /// Where a file of this name belongs.
    pub fn folder(&self, dir: &Path, name: &str) -> PathBuf {
        extras::kind(name).filter(|_| self.sort).map_or_else(|| dir.into(), |k| dir.join(k))
    }
}

/// `photo[01-20].jpg` stands for twenty files. Anything else stands for itself.
pub fn batch(url: &str) -> Vec<String> {
    let found = url.match_indices('[').find_map(|(i, _)| {
        let j = i + url[i..].find(']')?;
        let (a, b) = url[i + 1..j].split_once('-')?;
        let digits = |s: &str| !s.is_empty() && s.len() < 9 && s.bytes().all(|c| c.is_ascii_digit());
        let (x, y): (u32, u32) = (digits(a) && digits(b)).then(|| Some((a.parse().ok()?, b.parse().ok()?)))??;
        // More than a thousand is more likely a mistake than a wish.
        (x < y && y - x < 1000).then(|| {
            let wide = if a.starts_with('0') { a.len() } else { 0 };
            (x..=y).map(|n| format!("{}{n:0wide$}{}", &url[..i], &url[j + 1..])).collect()
        })
    });
    found.unwrap_or_else(|| vec![url.to_string()])
}

#[cfg(test)]
#[test]
fn batches() {
    assert_eq!(batch("http://a/p[08-10].jpg"), ["http://a/p08.jpg", "http://a/p09.jpg", "http://a/p10.jpg"]);
    assert_eq!(batch("http://a/[1-2]"), ["http://a/1", "http://a/2"]);
    for same in ["http://[::1]/x", "http://a/[1-99999]", "http://a/[b-c]", "http://a/[2-1]", "http://a/x"] {
        assert_eq!(batch(same), [same]);
    }
}

/// "500K" or "2M" or "1.5 MB/s" as bytes per second.
fn speed(s: &str) -> Option<u64> {
    let s = s.trim().to_uppercase();
    let s = s.trim_end_matches("/S").trim_end_matches('B').trim();
    let (n, unit) = match s.chars().last()? {
        'K' => (&s[..s.len() - 1], 1e3),
        'M' => (&s[..s.len() - 1], 1e6),
        'G' => (&s[..s.len() - 1], 1e9),
        _ => (s, 1.),
    };
    let n: f64 = n.trim().parse().ok()?;
    (n.is_finite() && n >= 0.).then_some((n * unit) as u64)
}

/// Everything we start, yt-dlp and curl included, looks for its proxy in the environment.
fn proxy(url: &str) -> Res<()> {
    if !["http://", "https://", "socks4://", "socks5://", "socks5h://"].iter().any(|s| url.starts_with(s)) {
        return fail(USAGE, "A proxy looks like http://host:port or socks5://host:port");
    }
    for k in ["ALL_PROXY", "HTTP_PROXY", "HTTPS_PROXY", "all_proxy", "http_proxy", "https_proxy"] {
        // SAFETY: called while reading the arguments, before any thread exists.
        unsafe { std::env::set_var(k, url) };
    }
    Ok(())
}

fn parse() -> Res<Opts> {
    let mut o = Opts { dir: ".".into(), connections: 0, ..Default::default() };
    if let Some(Value::Object(h)) = std::env::var("SUPERFETCHER_HEADERS").ok().and_then(|h| serde_json::from_str(&h).ok()) {
        o.headers.extend(h.into_iter().filter_map(|(k, v)| Some((k, v.as_str()?.to_string()))).filter(|(k, v)| !(k.clone() + v).contains(['\r', '\n'])));
    }
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let (key, inline) = match a.split_once('=') {
            Some((k, v)) if k.starts_with("--") => (k.to_string(), Some(v.to_string())),
            _ => (a.clone(), None),
        };
        let mut value = || match inline.clone().or_else(|| args.next()) {
            Some(v) => Ok(v),
            None => fail(USAGE, format!("{key} needs a value")),
        };
        match key.as_str() {
            "-o" | "--output" => o.out = Some(value()?.into()),
            "-d" | "--dir" => o.dir = value()?.into(),
            "-H" | "--header" => match value()?.split_once(':') {
                Some((k, v)) => o.headers.push((k.trim().into(), v.trim().into())),
                None => return fail(USAGE, "A header looks like 'Name: value'"),
            },
            "--sha256" => o.sha256 = Some(value()?.to_lowercase()),
            "--from" => o.from = Some(value()?.into()),
            "--mirror" => o.mirrors.push(value()?),
            "-c" | "--connections" => match value()?.parse() {
                Ok(n @ 1..=128) => o.connections = n,
                _ => return fail(USAGE, "Connections must be from 1 to 128"),
            },
            "--" => o.urls.extend(args.by_ref()),
            "--child" => o.child = true,
            "--keep-torrent" => o.keep = Some(value()?.into()),
            "--limit" => match speed(&value()?) {
                Some(n) => LIMIT.store(n, SeqCst),
                None => return fail(USAGE, "A speed looks like 500K or 2M"),
            },
            "--replaces" => o.replaces = Some(value()?),
            "--audio" => o.audio = true,
            "--quality" => match value()?.trim_end_matches('p').parse() {
                Ok(n) => o.quality = n,
                _ => return fail(USAGE, "A quality looks like 1080 or 720"),
            },
            "--login" => {
                let b = value()?.to_lowercase();
                if !site::BROWSERS.iter().any(|x| x.0 == b) { return fail(USAGE, format!("--login needs a browser: {}", site::BROWSERS.map(|b| b.0).join(", "))) }
                let _ = site::LOGIN.set(b);
            }
            "--subs" => o.subs = true,
            "--only" => o.only = Some(value()?),
            "--proxy" => proxy(&value()?)?,
            "--raw" => o.raw = true,
            "--grab" => o.grab = true,
            "--site" => o.site = true,
            "--sort" => o.sort = true,
            "--unpack" => o.unpack = true,
            "--fresh" => o.fresh = true,
            "--json" => o.json = true,
            "-q" | "--quiet" => o.quiet = true,
            "-h" | "--help" => {
                println!("{HELP}");
                exit(0);
            }
            "-V" | "--version" => {
                println!("superfetcher {}", env!("CARGO_PKG_VERSION"));
                exit(0);
            }
            k if k.starts_with('-') => return fail(USAGE, format!("Unknown option {k}. Try --help")),
            _ => o.urls.push(a),
        }
    }
    let one = o.out.is_some() || o.sha256.is_some() || o.from.is_some() || !o.mirrors.is_empty();
    if o.urls.is_empty() {
        return fail(USAGE, HELP);
    }
    if one && o.urls.len() > 1 {
        return fail(USAGE, "-o, --sha256, --from and --mirror work with one URL at a time");
    }
    if o.sha256.as_deref().is_some_and(|s| !is_sha256(s)) {
        return fail(USAGE, "--sha256 needs 64 hexadecimal digits");
    }
    o.urls = o.urls.iter().flat_map(|u| if Path::new(u).exists() { vec![u.clone()] } else { batch(u) }).collect();
    for u in o.urls.iter_mut().chain(&mut o.mirrors) {
        if ftp::is_ftp(u) {
            continue;
        }
        if torrent::is_magnet(u) || (u.ends_with(".torrent") || metalink::is(u)) && Path::new(u).is_file() {
            continue;
        }
        if !u.contains("://") {
            *u = format!("https://{u}");
        }
        if !u.starts_with("https://") && !u.starts_with("http://") {
            return fail(USAGE, format!("This kind of link is not supported: {u}"));
        }
    }
    Ok(o)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--python") {
        tools::python_main(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "--give") {
        exit(give::run(&args[1..]));
    }
    if browser::called(&args) {
        return browser::answer(&args);
    }
    match args.first().map(String::as_str) {
        Some("app") => {
            if let Err(f) = app::run(&args[1..]) {
                eprintln!("{}", f.msg);
                exit(f.code);
            }
            return;
        }
        Some("mcp") => return mcp::run(),
        Some("race") => {
            if let Err(f) = race::cli(&args[1..]) {
                eprintln!("{}", f.msg);
                exit(f.code);
            }
            return;
        }
        Some(job @ ("send" | "receive" | "nearby")) => {
            if let Err(f) = share::cli(job, &args[1..]) {
                if args.iter().any(|a| a == "--json") { println!("{}", json!({"event": "error", "code": f.code, "message": f.msg})) } else { eprintln!("{}", f.msg) }
                exit(f.code);
            }
            return;
        }
        Some(job) if remote::JOBS.contains(&job) => {
            if let Err(f) = remote::cli(job, &args[1..]) {
                if args.iter().any(|a| a == "--json") { println!("{}", json!({"event": "error", "code": f.code, "message": f.msg})) } else { eprintln!("{}", f.msg) }
                exit(f.code);
            }
            return;
        }
        Some("setup") => {
            if let Err(f) = browser::install() {
                eprintln!("{}", f.msg);
                exit(f.code);
            }
            return;
        }
        _ => {}
    }
    let o = parse().unwrap_or_else(|f| {
        eprintln!("{}", f.msg);
        exit(f.code)
    });
    let _ = ctrlc::set_handler(|| {
        if STOP.swap(true, SeqCst) {
            exit(PAUSED); // second Ctrl+C: leave now
        }
    });
    if o.child {
        thread::spawn(|| {
            // The parent may change the speed limit; when it hangs up, pause.
            for line in std::io::stdin().lines().map_while(Result::ok) {
                if let Some(n) = line.strip_prefix("limit ").and_then(|n| n.parse().ok()) {
                    LIMIT.store(n, SeqCst);
                }
                if let Some(w) = line.strip_prefix("want ") {
                    play::wish(w);
                }
                if let Some(w) = line.strip_prefix("only ") {
                    *torrent::ONLY.lock().unwrap() = Some(w.into());
                }
            }
            STOP.store(true, SeqCst);
            // Nothing has come yet, so there is nothing to save, and a silent server could keep us here for a minute.
            if ASKING.load(SeqCst) { exit(PAUSED) }
        });
    }
    let net = Arc::new(Net::new(o.headers.clone(), &o.urls));
    let mut code = 0;
    let mut o = o;
    if o.grab {
        o.urls = o.urls.iter().flat_map(|u| extras::grab(&net, u, o.only.as_deref()).unwrap_or_else(|f| {
            eprintln!("{}", f.msg);
            code = f.code;
            vec![]
        })).collect();
        o.only = None;
        if !o.json { eprintln!("{} files", o.urls.len()) }
    }
    for url in &o.urls {
        if let Err(f) = get(&net, url, &o) {
            code = f.code;
            if o.json {
                println!("{}", json!({"event": "error", "url": url, "code": f.code, "message": f.msg}));
            } else if f.code != PAUSED {
                eprintln!("{}: {}", url.rsplit('/').find(|s| !s.is_empty()).unwrap_or(url), f.msg);
            }
            if f.code == PAUSED {
                break;
            }
        }
        else if o.unpack {
            unpack(&o);
        }
    }
    exit(code);
}

/// Opens the archive that just arrived. The archive stays.
fn unpack(o: &Opts) {
    let Some(file) = extras::LAST.lock().unwrap().take() else { return };
    let ui = Ui::new("", o.json, o.quiet);
    match extras::unpack(&file) {
        Ok(Some(to)) => {
            if !o.json && !o.quiet { eprintln!("Unpacked into {}", to.display()) }
            ui.event(json!({"event": "unpacked", "folder": to}));
        }
        Ok(None) => {}
        Err(f) => {
            if !o.json { eprintln!("{}", f.msg) }
            ui.event(json!({"event": "note", "note": f.msg}));
        }
    }
}

/// How much the first request asks for. Small files need no other. A new connection
/// sends 10 packets, then 20, 40, 80, 160: this is what fits in those five rounds.
const PROBE: u64 = 432 << 10;

/// "Network is down" or "unreachable", on Linux and Android, Mac, and Windows.
fn offline(e: &str) -> bool {
    let codes: &[u32] = if cfg!(windows) { &[10050, 10051] } else if cfg!(target_os = "macos") { &[50, 51] } else { &[100, 101] };
    codes.iter().any(|c| e.contains(&format!("(os error {c})")))
}

/// Waiting for the first answer.
static ASKING: AtomicBool = AtomicBool::new(false);

fn probe(net: &Net, url: &str, ask: u64) -> Res<Opened> {
    let (mut last, mut n, begun) = (String::new(), 0, Instant::now());
    while n < 5 {
        if n > 0 {
            thread::sleep(Duration::from_millis(250 << n));
        }
        if STOP.load(SeqCst) {
            return fail(PAUSED, "Paused");
        }
        n += 1;
        ASKING.store(true, SeqCst);
        let answer = net.open(url, Some((0, ask)), None);
        ASKING.store(false, SeqCst);
        match answer {
            // This device has no network at all right now. That often passes: a phone in a lift, a laptop waking up.
            Err(e) if offline(&e) && begun.elapsed() < Duration::from_secs(60) => (last, n) = (e, 1),
            Err(e) => last = e,
            Ok(o) => match o.res.status().as_u16() {
                200 | 206 => return Ok(o),
                416 => match net.open(url, None, None) {
                    Ok(o) if o.res.status() == 200 => return Ok(o),
                    _ => last = "The server rejected the request".into(),
                },
                404 | 410 => return fail(NOT_FOUND, "The server has no such file"),
                c @ (401 | 403) => return fail(NETWORK, format!("The server refused access ({c}). If the link expired, paste a new one")),
                c => last = format!("The server answered {c}"),
            },
        }
    }
    fail(NETWORK, last)
}

type Lookup = JoinHandle<Option<String>>;

fn wait(t: Lookup) -> Option<String> {
    while !t.is_finished() && !STOP.load(SeqCst) {
        thread::sleep(Duration::from_millis(5));
    }
    t.is_finished().then(|| t.join().ok()).flatten().flatten()
}

/// The files a Metalink file lists, one after the other.
fn listed(net: &Arc<Net>, text: &str, o: &Opts) -> Res<()> {
    let items = metalink::read(text)?;
    if items.len() > 1 && o.out.as_ref().is_some_and(|p| !p.is_dir()) {
        return fail(USAGE, "This list has several files; use -d instead of -o");
    }
    for i in items {
        let mut last = Ok(());
        for (n, url) in i.urls.iter().enumerate() {
            // With a checksum all mirrors help at once. Without one they are only spares.
            let mirrors = if i.sha256.is_some() { i.urls.iter().filter(|u| *u != url).take(4).cloned().collect() } else { vec![] };
            let o = Opts { name: Some(i.name.clone()), sha256: o.sha256.clone().or(i.sha256.clone()), mirrors, raw: true, ..o.clone() };
            last = get(net, url, &o);
            match &last {
                Err(f) if [NETWORK, NOT_FOUND].contains(&f.code) && n + 1 < i.urls.len() => {}
                _ => break,
            }
        }
        last?;
    }
    Ok(())
}

fn get(net: &Arc<Net>, url: &str, o: &Opts) -> Res<()> {
    // Torrents and videos end up as files or folders of their own naming.
    let into = match &o.out {
        Some(p) if p.is_dir() => p.clone(),
        Some(p) => p.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf(),
        None => o.dir.clone(),
    };
    if o.site {
        fs::create_dir_all(&into)?;
        return mirror::get(net, url, o, &into);
    }
    if link::is(url) {
        fs::create_dir_all(&into)?;
        return link::get(url, o, &into);
    }
    if ftp::is_ftp(url) {
        fs::create_dir_all(&into)?;
        return ftp::get(url, o, &into);
    }
    if !url.contains("://") && metalink::is(url) {
        return listed(net, &fs::read_to_string(url)?, o);
    }
    if torrent::is_magnet(url) || !url.contains("://") {
        fs::create_dir_all(&into)?;
        let file = if torrent::is_magnet(url) { None } else { Some(fs::read(url)?) };
        return torrent::get(url, file, o, &into);
    }
    // Pages of the big video sites: nobody wants the page itself, so do not even ask for it.
    if !o.raw && (video::known(url) || site::note(url).is_some_and(|n| n.exists())) {
        fs::create_dir_all(&into)?;
        if video::get(url, o, &into, false)? {
            return Ok(());
        }
    }
    // Ask for the published checksum at the same time as the file.
    let api: Option<Lookup> = o.sha256.is_none().then(|| {
        let (net, url) = (net.clone(), url.to_string());
        thread::spawn(move || net.published_sha256(&url))
    });
    let known = if o.fresh { vec![] } else { index::load() };
    // If this may already be here, look before asking for any of it.
    let guess = url_name(url);
    let seen = !o.fresh && known.iter().any(|e| url.starts_with(&e.url) || e.path.file_name().is_some_and(|n| *n == *guess))
        || !o.fresh && !index::relatives(&guess, o.out.as_deref().and_then(Path::parent).unwrap_or(&o.folder(&o.dir, &guess)), &known).is_empty();
    let ask = if seen { 1 } else { PROBE };
    let asked = Instant::now();
    // Nothing to get ready for if it may be here already, or if few connections are wanted.
    let from = host(url).split(':').next().unwrap_or("");
    let first = if seen || (1..8).contains(&o.connections) { probe(net, url, ask)? } else {
        ahead::with(if index::moves(from) { from } else { "" }, || probe(net, url, ask))?
    };
    if host(&first.url) != host(url) && !o.fresh {
        index::moved(from);
    }
    // Connecting takes a round trip or two and asking one more, at each address on the way.
    let trips = if first.url.starts_with("https") { 3. } else { 2. } * if host(&first.url) == host(url) { 1. } else { 2. };
    let trip = asked.elapsed().as_secs_f64() / trips;
    let name = o.name.clone().unwrap_or_else(|| file_name(url, &first.res));
    let kind = header(&first.res, "content-type").unwrap_or("").to_lowercase();
    if !o.raw && (kind.starts_with("application/x-bittorrent") || name.to_lowercase().ends_with(".torrent")) {
        fs::create_dir_all(&into)?;
        let mut b = vec![];
        let whole = net.open(url, None, None).or_else(|e| fail(NETWORK, e))?;
        whole.res.into_body().into_reader().take(32 << 20).read_to_end(&mut b)?;
        return torrent::get(url, Some(b), o, &into);
    }
    if !o.raw && (kind.starts_with("application/metalink") || metalink::is(&name)) {
        let mut b = String::new();
        let whole = net.open(url, None, None).or_else(|e| fail(NETWORK, e))?;
        whole.res.into_body().into_reader().take(4 << 20).read_to_string(&mut b)?;
        return listed(net, &b, o);
    }
    // A stream is a list of pieces; what people want is the video they make up.
    let is_stream = kind.contains("mpegurl") || kind.starts_with("application/dash") || name.ends_with(".m3u8") || name.ends_with(".mpd");
    if !o.raw && (kind.starts_with("text/html") || is_stream || o.audio) {
        fs::create_dir_all(&into)?;
        if !o.audio && (kind.contains("mpegurl") || name.ends_with(".m3u8")) && hls::get(net, url, o, &into)? {
            return Ok(());
        }
        if video::get(url, o, &into, is_stream)? {
            return Ok(());
        }
    }
    let (dir, exact) = match &o.out {
        Some(p) if p.is_dir() => (p.clone(), None),
        Some(p) => {
            // Follow a symlink so it stays one after the file is replaced.
            let p = if p.is_symlink() { fs::canonicalize(p).unwrap_or(p.clone()) } else { p.clone() };
            let Some(n) = p.file_name() else { return fail(USAGE, "-o needs a file name") };
            (p.parent().unwrap_or(Path::new("")).join(""), Some(n.to_string_lossy().into_owned()))
        }
        None => (o.folder(&o.dir, &name), None),
    };
    let dir = if dir.as_os_str().is_empty() { ".".into() } else { dir };
    fs::create_dir_all(&dir)?;
    let shown = exact.clone().unwrap_or(name.clone());
    let mut ui = Ui::new(&shown, o.json, o.quiet);

    ui.event(json!({"event": "start", "url": url, "name": shown}));

    let ranged = (first.res.status() == 206).then(|| content_range(&first.res)).flatten().filter(|r| r.0 == 0);
    let total = ranged.map(|r| r.1).or_else(|| header(&first.res, "content-length")?.parse().ok());
    let tag = validator(&first.res);

    let mut sum = o.sha256.clone().or(first.sha256.clone());
    let mut olds = if o.fresh { vec![] } else { index::relatives(&name, &dir, &known) };
    if let Some(f) = &o.from {
        olds.insert(0, f.clone());
    }
    // Waiting for the checksum is only worth it if something here could be reused.
    let promising = known.iter().any(|e| Some(e.size) == total) || (ranged.is_some() && !olds.is_empty());
    let mut later: Option<Lookup> = None;
    // Set once there is a checksum to compare with, so hashing is worth its cost.
    let wanted = Arc::new(AtomicBool::new(sum.is_some() || o.json));
    if sum.is_none() {
        let (net2, url2, wanted2) = (net.clone(), url.to_string(), wanted.clone());
        later = Some(thread::spawn(move || {
            let found = api.and_then(|t| t.join().ok().flatten()).or_else(|| net2.sibling_sha256(&url2));
            if found.is_some() {
                wanted2.store(true, SeqCst);
            }
            found
        }));
        if promising {
            sum = wait(later.take().unwrap());
        }
    }

    let place = |part: &Path| -> Res<PathBuf> {
        let to = match &exact {
            Some(n) => dir.join(n),
            None => {
                let (stem, ext) = name.rsplit_once('.').map_or((name.as_str(), String::new()), |(s, e)| (s, format!(".{e}")));
                let mut names = std::iter::once(name.clone()).chain((1..).map(|i| format!("{stem}-{i}{ext}")));
                dir.join(names.find(|n| fs::symlink_metadata(dir.join(n)).is_err()).unwrap())
            }
        };
        if let Ok(m) = fs::metadata(&to) {
            let _ = fs::set_permissions(part, m.permissions());
        }
        deliver::rename(part, &to)?;
        Ok(to)
    };
    let finish = |ui: &mut Ui, to: &Path, size: u64, sha: &str, how: Option<&str>, net: u64| {
        let secs = ui.elapsed().as_secs_f64();
        let saved = size.saturating_sub(net);
        let mut line = format!("{}  {} in {}", to.strip_prefix(".").unwrap_or(to).display(), human(size), span(secs));
        if saved > size / 100 && size > 0 {
            line += &format!(", {} downloaded", human(net));
        }
        if how.is_some() {
            line += ", checksum verified";
        }
        ui.ok(&line);
        ui.event(json!({"event": "done", "url": url, "path": to, "size": size, "sha256": sha, "verified_against": how,
            "network_bytes": net, "reused_bytes": saved, "seconds": (secs * 1000.).round() / 1000.}));
    };
    let how = |published: bool| if o.sha256.is_some() { Some("given") } else { published.then_some("published") };

    let tmp = |url: &str, ext: &str| {
        let mut id = Sha::new();
        id.update(url.as_bytes());
        let id = &id.hex()[..10];
        let base: String = shown.chars().take(60).collect();
        dir.join(format!(".{base}.{id}.{ext}"))
    };
    let (part, notes) = (tmp(url, "part"), tmp(url, "part.json"));
    if let Some(old) = o.replaces.as_deref().filter(|_| !part.exists()) {
        // The notes still decide whether it is really the same file.
        for ext in ["part.json", "part"] {
            let _ = fs::rename(tmp(old, ext), tmp(url, ext));
        }
    }
    if let Some(which) = o.only.as_deref().filter(|_| inside::is(&name) || inside::is(&guess)) {
        let Some((_, size)) = ranged else { return fail(NETWORK, "This server only gives the whole ZIP") };
        drop(first.res);
        return inside::get(net, url, first.url, o, which, &dir, &name, size, tag, trip, &part, &notes, &mut ui);
    }

    // Best case: this exact file is already on this computer. Either its checksum
    // says so, or the server gives the same address the same strong ETag as before.
    let strong = tag.as_deref().filter(|t| t.starts_with('"'));
    let plain = url.split(['?', '#']).next().unwrap_or(url);
    if let Some(e) = known.iter().find(|e| match &sum {
        Some(want) => e.sha256 == *want && e.intact(),
        None => Some(e.size) == total && e.url == plain && strong == Some(&e.tag) && url == plain && e.intact(),
    }) {
        let want = &e.sha256;
        let target = exact.as_ref().map(|n| dir.join(n)).unwrap_or(dir.join(&name));
        let same = fs::canonicalize(&target).is_ok_and(|t| t == e.path);
        let to = if same {
            target
        } else {
            fs::copy(&e.path, &part)?; // shares blocks on btrfs, XFS, APFS
            let to = place(&part)?;
            index::remember(&to, want, url, tag.as_deref());
            to
        };
        finish(&mut ui, &to, e.size, want, how(sum.is_some()), 0);
        return Ok(());
    }

    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&part)?;
    if taken(&file) {
        ui.say("The same download is already running; waiting for it...");
        while taken(&file) {
            if STOP.load(SeqCst) {
                return fail(PAUSED, "Paused");
            }
            thread::sleep(Duration::from_millis(200));
        }
        if fs::metadata(&part).is_err() {
            drop((file, ui));
            return get(net, url, o); // it finished: start over, and find its result
        }
    }

    let (mut hashed, mut replaced) = (None, false);
    let mut used = 0; // bytes from the network
    let mut reused = Ranges::default();
    let size = if let (Some((_, size)), true) = (ranged, total != Some(0)) {
        let mut done = Ranges::default();
        // Resume, but only what provably belongs to the same file.
        if let Some(n) = fs::read(&notes).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            && n["size"].as_u64() == Some(size)
            && (tag.is_some() && n["tag"].as_str() == tag.as_deref() || sum.is_some() && n["sha256"].as_str() == sum.as_deref())
            && file.metadata()?.len() == size
        {
            // What was written but not yet safe on the disk is only good if the computer kept running.
            let sound = if n["boot"].as_str().is_some_and(|b| Some(b) == boot().as_deref()) { &n["written"] } else { &n["done"] };
            for r in sound.as_array().into_iter().flatten() {
                done.add(r[0].as_u64().unwrap_or(0), r[1].as_u64().unwrap_or(0).min(size));
            }
        } else {
            let _ = fs::remove_file(&notes);
            file.set_len(0)?;
            file.set_len(size)?;
        }
        if sum.is_some() && done.0.is_empty() && size > PROBE {
            for old in &olds {
                match reuse(net, &first.url, tag.as_deref(), size, old, &file) {
                    Ok(Some((copied, cost, dir_range))) => {
                        used += cost;
                        done = copied.clone();
                        done.add(dir_range.0, dir_range.1);
                        reused = copied;
                        break;
                    }
                    Ok(None) => {}
                    Err(e) => ui.say(&format!("Not reusing {}: {}", old.display(), e.msg)),
                }
            }
        }
        play::part(&part, &shown, Some(size));
        let served = first.url.clone();
        let mut sources = vec![Source { origin: url.into(), url: Mutex::new(first.url.clone()), tag: tag.clone() }];
        if !o.mirrors.is_empty() {
            if sum.is_none() {
                sum = later.take().and_then(wait);
            }
            if sum.is_none() {
                return fail(USAGE, "Mirrors need a checksum to compare against; add --sha256");
            }
            for m in &o.mirrors {
                match net.open(m, Some((0, 1)), None) {
                    Ok(r) if content_range(&r.res) == Some((0, size)) => {
                        let tag = validator(&r.res);
                        sources.push(Source { origin: m.clone(), url: Mutex::new(r.url), tag });
                    }
                    _ => ui.say(&format!("Skipping a mirror that does not match: {}", host(m))),
                }
            }
        }
        let first: fetch::First = (Box::new(first.res.into_body().into_reader()), ask);
        let mut first = Some(first);
        // Servers behind one name share their limits, so the name is what is remembered.
        let server = host(&served).to_string();
        let lesson = if o.fresh { None } else { index::recall(&server) };
        loop {
            // A connection can carry only so much per round trip, so half-second ones need more of them.
            let most = if o.connections > 0 { o.connections } else if trip > 0.3 { 64 } else { 32 };
            let job = Job::new(net.clone(), std::mem::take(&mut sources), file.try_clone()?, size, done.clone(), lesson.map_or(most, |l| l.most.min(most)), lesson, trip);
            let over = Arc::new(AtomicBool::new(false));
            let enough = Arc::new(AtomicBool::new(false));
            // Hash the finished front of the file while the rest is still arriving.
            let hash = {
                let (job, over, enough, wanted, file) = (job.clone(), over.clone(), enough.clone(), wanted.clone(), file.try_clone()?);
                thread::spawn(move || -> std::io::Result<String> {
                    let (mut h, mut at, mut buf) = (Sha::new(), 0, vec![0; 1 << 20]);
                    while at < size {
                        if enough.load(SeqCst) {
                            return Err(std::io::ErrorKind::Interrupted.into());
                        }
                        let ready = if wanted.load(SeqCst) { job.front() } else { at };
                        if ready - at < buf.len() as u64 && ready < size {
                            if over.load(SeqCst) && job.front() < size {
                                return Err(std::io::ErrorKind::Interrupted.into());
                            }
                            thread::sleep(Duration::from_millis(10));
                            continue;
                        }
                        let n = (ready - at).min(buf.len() as u64) as usize;
                        read_at(&file, &mut buf[..n], at)?;
                        h.update(&buf[..n]);
                        at += n as u64;
                    }
                    Ok(h.hex())
                })
            };
            // Held while writing the notes, and set once they must not come back.
            let closed = Arc::new(Mutex::new(false));
            let save = {
                let closed = closed.clone();
                let (job, over, file, notes) = (job.clone(), over.clone(), file.try_clone()?, notes.clone());
                let (tag, sum) = (tag.clone(), sum.clone());
                thread::spawn(move || {
                    let (boot, mut safe, mut synced) = (boot(), job.done(), Instant::now());
                    let (start, had, mut took) = (Instant::now(), safe.total(), 0.);
                    loop {
                        let begun = Instant::now();
                        while begun.elapsed() < Duration::from_millis(100) && !over.load(SeqCst) {
                            thread::sleep(Duration::from_millis(20));
                        }
                        let last = over.load(SeqCst);
                        let done = job.done();
                        start_writing(&file);
                        // A finished file needs no notes. Otherwise data reaches the disk before the
                        // note that calls it safe, so a power cut cannot leave false claims.
                        if done.total() < size {
                            // Waiting for the disk may take a while. Not when we are nearly there: a program
                            // cannot end before the disk is done, even if nobody needs the notes any more.
                            let speed = (done.total() - had) as f64 / start.elapsed().as_secs_f64();
                            let near = (size - done.total()) as f64 / speed.max(1.) < f64::max(1., took * 3.);
                            if last || synced.elapsed() > Duration::from_secs(3) && !near {
                                let asked = Instant::now();
                                if file.sync_data().is_ok() {
                                    took = asked.elapsed().as_secs_f64();
                                    (safe, synced) = (done.clone(), Instant::now());
                                }
                            }
                            let v = json!({"size": size, "tag": tag, "sha256": sum, "done": safe.0, "written": done.0, "boot": boot});
                            let new = notes.with_extension("new");
                            if let Ok(closed) = closed.lock() && !*closed && fs::write(&new, v.to_string()).is_ok() {
                                let _ = fs::rename(&new, &notes);
                            }
                        }
                        if last {
                            return;
                        }
                    }
                })
            };
            let before = used;
            let r = job.run(first.take(), |have, n, conns| {
                used = before + n;
                ui.progress(have, used, Some(size), conns);
            });
            if !o.fresh && let Some(l) = job.lesson() {
                index::learn(&server, l);
            }
            if r.is_ok() {
                *closed.lock().unwrap() = true; // no need to wait for a save that no longer matters
            }
            over.store(true, SeqCst);
            replaced = job.replaced();
            if let Err(f) = r {
                let _ = save.join();
                // What we have belongs to a file that is gone. Nobody can do more about it than start over.
                static AGAIN: AtomicU32 = AtomicU32::new(0);
                if f.msg == fetch::CHANGED && AGAIN.fetch_add(1, SeqCst) < 2 {
                    let _ = fs::remove_file(&notes);
                    // A new file, because connections that are still closing may write to this one.
                    if file.unlock().is_ok() && fs::remove_file(&part).is_ok() {
                        ui.say("The file changed on the server, so this starts over with the new one.");
                        drop((job, file, ui));
                        return get(net, url, o);
                    }
                }
                let pct = job.done().total() * 100 / size;
                ui.say(&format!("Paused at {pct}%. Run it again to continue."));
                return Err(f);
            }
            if sum.is_none() {
                sum = later.take().and_then(wait);
            }
            if sum.is_none() && !o.json {
                // Nothing to compare with, so do not make anyone wait for it.
                enough.store(true, SeqCst);
                hashed = Some(String::new());
                break;
            }
            hashed = Some(hash.join().map_err(|_| Fail { code: DISK, msg: "Could not read the file back".into() })??);
            if reused.0.is_empty() {
                break;
            }
            // Reuse was a well-founded guess. Prove it, or fetch those parts after all.
            if hashed == sum {
                break;
            }
            ui.say("The older version did not match after all; downloading those parts.");
            done = Ranges::default();
            Ranges(reused.gaps(size)).0.iter().for_each(|r| done.add(r.0, r.1));
            reused = Ranges::default();
            sources = vec![Source { origin: url.into(), url: Mutex::new(url.into()), tag: tag.clone() }];
        }
        size
    } else {
        // No ranges here: one connection, start to end, no resume.
        file.set_len(0)?;
        play::part(&part, &shown, total);
        let n = stream(first.res.into_body().into_reader(), &file, &mut ui, total);
        match n {
            Ok(n) if total.is_none_or(|t| t == n) => {
                used += n;
                n
            }
            r => {
                let _ = fs::remove_file(&part);
                return r.and(fail(NETWORK, "The connection closed early, and this server cannot resume"));
            }
        }
    };

    if sum.is_none() {
        sum = later.take().and_then(wait);
    }
    let got = match hashed {
        Some(h) => h,
        None => sha256_of(&file)?,
    };
    if let Some(want) = &sum
        && got != *want
    {
        let _ = fs::remove_file(&part);
        let _ = fs::remove_file(&notes);
        if replaced {
            // The checksum is that of the new file, so that is the one to get.
            ui.say("The file changed on the server, so this starts over with the new one.");
            drop((file, ui));
            return get(net, url, o);
        }
        return fail(CORRUPT, format!("Wrong checksum, so the file was discarded\n  expected {want}\n  received {got}"));
    }
    let _ = fs::remove_file(&notes);
    let to = place(&part)?;
    index::remember(&to, &got, url, tag.as_deref());
    finish(&mut ui, &to, size, &got, how(sum.is_some()), used);
    Ok(())
}

/// Copies everything `old` shares with the remote ZIP into `file`.
/// Returns (copied ranges, bytes downloaded to find out, directory range).
#[allow(clippy::type_complexity)]
fn reuse(net: &Net, url: &str, tag: Option<&str>, size: u64, old: &Path, file: &File) -> Res<Option<(Ranges, u64, (u64, u64))>> {
    let old_file = File::open(old)?;
    let Some(old_members) = zip::read_local(&old_file)? else { return Ok(None) };
    let grab = |a: u64, b: u64| -> Res<Vec<u8>> {
        let o = net.open(url, Some((a, b)), tag).or_else(|e| fail(NETWORK, e))?;
        if content_range(&o.res) != Some((a, size)) {
            return fail(NETWORK, "the server did not send its directory");
        }
        let mut v = vec![];
        o.res.into_body().into_reader().take(b - a).read_to_end(&mut v)?;
        if v.len() as u64 == b - a { Ok(v) } else { fail(NETWORK, "the connection closed early") }
    };
    // Absolute positions: GitHub's storage rejects "last N bytes" requests.
    let tail_at = size - size.min(zip::TAIL);
    let tail = grab(tail_at, size)?;
    let mut cost = tail.len() as u64;
    let Some((at, len)) = zip::locate(&tail, size) else { return Ok(None) };
    if len > 64 << 20 {
        return Ok(None);
    }
    let mut end = tail;
    let from = at.min(tail_at);
    if from < tail_at {
        let mut head = grab(from, tail_at)?;
        cost += head.len() as u64;
        head.extend(end);
        end = head;
    }
    let i = (at - from) as usize;
    let Some(members) = zip::parse(&end[i..i + len as usize], at) else { return Ok(None) };
    let mut copied = Ranges::default();
    let mut buf = vec![0; 1 << 20];
    for p in zip::plan(&old_file, &old_members, &members) {
        match &p {
            zip::Piece::Bytes { to, data } => write_at(file, data, *to)?,
            zip::Piece::Copy { from, to, len } => {
                let mut n = 0;
                while n < *len {
                    let k = (*len - n).min(buf.len() as u64) as usize;
                    read_at(&old_file, &mut buf[..k], from + n)?;
                    write_at(file, &buf[..k], to + n)?;
                    n += k as u64;
                }
            }
        }
        let (a, b) = p.range();
        copied.add(a, b);
    }
    if copied.0.is_empty() {
        return Ok(None);
    }
    write_at(file, &end, from)?;
    Ok(Some((copied, cost, (from, size))))
}

fn stream(mut body: impl Read + Send + 'static, file: &File, ui: &mut Ui, total: Option<u64>) -> Res<u64> {
    let (count, mut out) = (Arc::new(AtomicU64::new(0)), file.try_clone()?);
    let seen = count.clone();
    let t = thread::spawn(move || -> Res<()> {
        let mut buf = vec![0; 256 << 10];
        loop {
            let n = body.read(gulp(&mut buf)).or_else(|e| fail(NETWORK, e.to_string()))?;
            throttle(n);
            if n == 0 {
                return Ok(());
            }
            out.write_all(&buf[..n])?;
            seen.fetch_add(n as u64, SeqCst);
        }
    });
    let (mut last, mut moved, mut begun) = (0, Instant::now(), 0);
    while !t.is_finished() {
        let n = count.load(SeqCst);
        if n - begun > 4 << 20 {
            begun = n;
            start_writing(file);
        }
        if n != last {
            (last, moved) = (n, Instant::now());
        }
        if STOP.load(SeqCst) {
            return fail(PAUSED, "Stopped. This server cannot resume, so the next run starts over");
        }
        if moved.elapsed() > Duration::from_secs(60) {
            return fail(NETWORK, "The server stopped sending");
        }
        if let Some(at) = play::wanted() {
            play::tell(at, n.max(at));
        }
        if ui.mode != Mode::Quiet {
            ui.progress(n, n, total, 1);
        }
        thread::sleep(Duration::from_millis(20));
    }
    t.join().unwrap_or_else(|_| fail(NETWORK, "The download crashed"))?;
    Ok(count.load(SeqCst))
}

/// Asks the disk to begin with what we have, without waiting for it. Otherwise it all piles up in
/// memory, and the last second of a fast download is spent watching the disk catch up.
fn start_writing(file: &fs::File) {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" {
            fn sync_file_range(fd: std::ffi::c_int, from: i64, len: i64, how: std::ffi::c_uint) -> std::ffi::c_int;
        }
        // SAFETY: the file is open, and the call only reads its arguments. If it fails, nothing is lost.
        unsafe { sync_file_range(std::os::fd::AsRawFd::as_raw_fd(file), 0, 0, 2) };
    }
    #[cfg(not(target_os = "linux"))]
    let _ = file;
}
