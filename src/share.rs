//! `superfetcher send`, `receive` and `nearby`: the command line of nearby.rs.
use crate::{fetch::STOP, link, nearby::*, ui::{Ui, size, span}, util::*};
use serde_json::{Value, json};
use std::{
    io::{BufRead, IsTerminal, Write},
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    path::PathBuf,
    sync::{Arc, Mutex, atomic::Ordering::SeqCst, mpsc},
    thread,
    time::{Duration, Instant},
};

const HELP: &str = "\
  superfetcher send FILE...        send files or folders to a device nearby
  superfetcher send --text TEXT    send a message, a link, a password
  superfetcher send --link FILE... make a link that opens in any browser, anywhere
  superfetcher receive             wait for files from devices nearby
  superfetcher nearby              list the devices nearby

      --to NAME          who gets it: a name, part of one, or an address
      --scan             an Android phone gets it: scan the code it shows
      --pin PIN          if they ask for one
  -d, --dir DIR          where received files go (default: here)
      --once             stop after the first one (also with --link)
      --yes              take everything without asking; only on networks you trust
      --name NAME        what this device is called
      --json             one JSON object per line
  -q, --quiet            print only errors

Works with LocalSend (localsend.org) on phones and computers, and with Quick
Share, which Android has built in. Both devices must be on the same network. Run it again and a broken transfer between two
Superfetchers goes on where it stopped.

A link works as long as this runs. The files stay here. A relay passes them on
to whoever opens it, locked, and only the link has the key.";

#[derive(Default)]
struct Opts {
    what: Vec<PathBuf>,
    to: Option<String>,
    pin: String,
    dir: Option<PathBuf>,
    yes: bool,
    once: bool,
    scan: bool,
    link: bool,
    text: Option<String>,
    name: Option<String>,
    json: bool,
    quiet: bool,
}

fn parse(args: &[String]) -> Res<Opts> {
    let (mut o, mut a) = (Opts::default(), args.iter());
    while let Some(k) = a.next() {
        let mut value = || a.next().cloned().ok_or(Fail { code: USAGE, msg: format!("{k} needs a value") });
        match k.as_str() {
            "--to" => o.to = Some(value()?),
            "--pin" => o.pin = value()?,
            "-d" | "--dir" => o.dir = Some(value()?.into()),
            "--name" => o.name = Some(value()?),
            "--yes" => o.yes = true,
            "--once" => o.once = true,
            "--scan" => o.scan = true,
            "--link" => o.link = true,
            "--text" => o.text = Some(value()?),
            "--json" => o.json = true,
            "-q" | "--quiet" => o.quiet = true,
            "-h" | "--help" => {
                println!("{HELP}");
                std::process::exit(0);
            }
            "--" => o.what.extend(a.by_ref().map(PathBuf::from)),
            k if k.starts_with('-') => return fail(USAGE, format!("Unknown option {k}. Try superfetcher send --help")),
            f => o.what.push(f.into()),
        }
    }
    Ok(o)
}

pub fn show(p: &Peer) -> Value {
    json!({"name": p.name, "app": p.model, "kind": p.kind, "address": p.at.to_string(), "id": p.print, "https": p.https})
}

/// Only here to look and send: says no to whoever wants to give us something.
/// If the app is open it has looked around already. Two of us calling out with
/// the same name would only confuse the others.
pub fn quiet_me(name: Option<&str>) -> Res<Arc<Me>> {
    if let Some(Ok(v)) = crate::app::running("GET", "/api/state", &Value::Null) && v["nearby"]["on"] == true {
        let me = Me::hidden(name.or(v["nearby"]["name"].as_str()).unwrap_or("Superfetcher"))?;
        v["nearby"]["peers"].as_array().into_iter().flatten().for_each(|p| me.introduce(p));
        return Ok(me);
    }
    Ok(Me::start(&name.map_or_else(device_name, String::from), Box::new(|_| None), Box::new(|_| {}))?.with_quick_share(false))
}

/// The one device meant by `to`, waiting a little for it to show up.
pub fn pick(me: &Arc<Me>, to: &str, patience: Duration) -> Res<Peer> {
    let at = to.parse::<SocketAddr>().ok()
        .or_else(|| to.parse::<IpAddr>().ok().map(|ip| (ip, 53317).into()))
        .or_else(|| to.contains('.').then(|| (to, 53317).to_socket_addrs().ok()?.next()).flatten());
    if let Some(at) = at {
        return me.find(at).or_else(|e| {
            // Quick Share does not answer at a fixed door. It has to call out first.
            let begun = Instant::now();
            loop {
                match me.peers().into_iter().find(|p| p.at.ip() == at.ip()) {
                    Some(p) => return Ok(p),
                    None if begun.elapsed() > patience.min(Duration::from_secs(3)) || STOP.load(SeqCst) => return Err(e),
                    None => thread::sleep(Duration::from_millis(50)),
                }
            }
        });
    }
    let (begun, low) = (Instant::now(), to.to_lowercase());
    loop {
        let all = me.peers();
        let exact: Vec<&Peer> = all.iter().filter(|p| p.name.to_lowercase() == low || p.print == low).collect();
        let part: Vec<&Peer> = all.iter().filter(|p| p.name.to_lowercase().contains(&low)).collect();
        match (exact.as_slice(), part.as_slice()) {
            ([p], _) => return Ok((*p).clone()),
            // A longer look may show the one that is really meant
            ([], [p]) if begun.elapsed() > Duration::from_secs(1) => return Ok((*p).clone()),
            _ if begun.elapsed() > patience || STOP.load(SeqCst) => {
                let names: Vec<&str> = all.iter().map(|p| p.name.as_str()).collect();
                return fail(NOT_FOUND, match (part.len(), names.len()) {
                    (0, 0) => "No devices found. Is Superfetcher, LocalSend or Quick Share open there, on the same network? If so, try --to with its address".into(),
                    (0, _) => format!("No device called {to}. There is: {}", names.join(", ")),
                    _ => format!("Which one? {}", part.iter().map(|p| format!("{} ({})", p.name, p.at.ip())).collect::<Vec<_>>().join(", ")),
                });
            }
            _ => thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn read_line() -> Option<String> {
    let mut s = String::new();
    std::io::stdin().lock().read_line(&mut s).ok().filter(|n| *n > 0)?;
    Some(s.trim().into())
}

/// Shows the devices as they appear and lets the person choose.
fn choose(me: &Arc<Me>) -> Res<Peer> {
    if !std::io::stdin().is_terminal() {
        return fail(USAGE, "Say who gets it, with --to NAME");
    }
    eprintln!("Looking for devices...");
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || while let Some(l) = read_line() { if tx.send(l).is_err() { break } });
    let mut shown: Vec<Peer> = vec![];
    loop {
        for p in me.peers().into_iter().rev() {
            if !shown.iter().any(|s| s.print == p.print) {
                shown.push(p.clone());
                eprintln!("  {}  {}  {}", shown.len(), p.name, p.model);
                if shown.len() == 1 {
                    eprintln!("Type a number and Enter.");
                }
            }
        }
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(l) => match l.parse::<usize>().ok().and_then(|n| shown.get(n.checked_sub(1)?)) {
                Some(p) => return Ok(p.clone()),
                None => eprintln!("There is no {l} in the list."),
            },
            Err(mpsc::RecvTimeoutError::Disconnected) => return fail(PAUSED, "Stopped"),
            _ if STOP.load(SeqCst) => return fail(PAUSED, "Stopped"),
            _ => {}
        }
    }
}

fn linked(o: &Opts, files: Vec<Going>) -> Res<()> {
    let label = if let [f] = &files[..] { f.name.clone() } else { format!("{} files", files.len()) };
    let s = link::Share::new(&o.name.clone().unwrap_or_else(device_name), files)?;
    let (t, url) = (s.sent.clone(), s.url.clone());
    let ui = Arc::new(Mutex::new(Ui::new(&label, o.json, o.quiet)));
    let (u2, t2, json, once, quiet) = (ui.clone(), t.clone(), o.json, o.once, o.quiet);
    let code = if json || quiet || !std::io::stderr().is_terminal() { String::new() } else { drawn(&url)? };
    let shown = std::sync::atomic::AtomicBool::new(false);
    let job = thread::spawn(move || s.run(move |n| {
        let mut ui = u2.lock().unwrap();
        let end = match n {
            link::News::Online(true) if !shown.swap(true, SeqCst) => {
                if json {
                    println!("{}", json!({"event": "link", "url": url, "size": t2.total}));
                } else {
                    eprint!("{code}");
                    println!("{url}");
                    ui.say(&format!("{label}, {}. Open the link in any browser. It works until you press Ctrl+C.", size(t2.total)));
                }
                false
            }
            link::News::Online(on) => {
                ui.say(if on { "Back online." } else { "Offline. The link works again when this computer is back online." });
                false
            }
            link::News::Looked => {
                ui.event(json!({"event": "opened"}));
                if !json { ui.say("Somebody opened the link.") }
                t2.total == 0
            }
            link::News::Taken(times) => {
                ui.event(json!({"event": "taken", "times": times}));
                if !json { ui.say(&format!("Downloaded. {}", if times == 1 { "Once so far.".into() } else { format!("{times} times so far.") })) }
                true
            }
        };
        if once && end { STOP.store(true, SeqCst) }
    }));
    while !job.is_finished() {
        let done = t.done.load(SeqCst);
        if done > 0 { ui.lock().unwrap().progress(done, done, Some(t.total), 1) }
        if STOP.load(SeqCst) { t.stop.store(true, SeqCst) }
        thread::sleep(Duration::from_millis(50));
    }
    ui.lock().unwrap().clear();
    job.join().unwrap_or_else(|_| fail(NETWORK, "Something went wrong"))
}

/// A code for a camera, two rows in one line of text. Dark on light, whatever the terminal's colours are.
fn drawn(text: &str) -> Res<String> {
    let c = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Low).map_err(oops)?;
    let rows = (-2..c.size() + 2).step_by(2).map(|y| {
        let row: String = (-2..c.size() + 2).map(|x| match (c.get_module(x, y), c.get_module(x, y + 1)) { (true, true) => '█', (true, false) => '▀', (false, true) => '▄', _ => ' ' }).collect();
        format!("\x1b[30;107m{row}\x1b[0m\n")
    });
    Ok(rows.collect())
}

/// Sends, and keeps `show` posted with (done, total).
pub fn send(me: &Me, to: &Peer, what: &[Going], pin: &str, code: Option<&quick::Code>, t: Arc<Transfer>, mut show: impl FnMut(u64)) -> Res<usize> {
    thread::scope(|s| {
        let job = s.spawn(|| match code { Some(c) => me.send_scanned(to, what, &t, c), None => me.send(to, what, pin, &t) });
        while !job.is_finished() {
            show(t.done.load(SeqCst));
            if STOP.load(SeqCst) {
                t.stop.store(true, SeqCst);
            }
            thread::sleep(Duration::from_millis(30));
        }
        job.join().unwrap_or_else(|_| fail(NETWORK, "Something went wrong"))
    })
}

pub fn cli(job: &str, args: &[String]) -> Res<()> {
    let o = parse(args)?;
    let _ = ctrlc::set_handler(|| {
        if STOP.swap(true, SeqCst) {
            std::process::exit(PAUSED);
        }
    });
    match job {
        "nearby" => {
            let me = quiet_me(o.name.as_deref())?;
            thread::sleep(Duration::from_millis(2500));
            let all = me.peers();
            for p in &all {
                if o.json { println!("{}", show(p)) } else { println!("{}  {}  {}", p.name, p.model, p.at.ip()) }
            }
            if all.is_empty() && !o.json {
                eprintln!("Nobody found. Is Superfetcher, LocalSend or Quick Share open there, on the same network?");
            }
            Ok(())
        }
        "send" => {
            if o.what.is_empty() && o.text.is_none() {
                return fail(USAGE, HELP);
            }
            let mut files = if o.what.is_empty() { vec![] } else { gather(&o.what)? };
            if let Some(t) = &o.text {
                files.push(Going::text(t)?);
            }
            if o.link {
                return linked(&o, files);
            }
            let (count, total) = (files.len(), files.iter().map(|f| f.size).sum::<u64>());
            let me = quiet_me(o.name.as_deref())?;
            let code = o.scan.then(quick::Code::new).transpose()?;
            let to = match &o.to {
                _ if let Some(c) = &code => {
                    if o.json {
                        println!("{}", json!({"event": "scan", "url": c.url()}));
                    } else {
                        eprint!("{}", drawn(&c.url())?);
                        eprintln!("Scan this with the phone's camera, on the same Wi-Fi. Ctrl+C to stop.");
                    }
                    me.scanned(c)?
                }
                Some(t) => pick(&me, t, Duration::from_secs(8))?,
                None => choose(&me)?,
            };
            let label = if o.what.is_empty() { "Text".into() } else if count == 1 { o.what[0].file_name().unwrap_or_default().to_string_lossy().into_owned() } else { format!("{count} files") };
            let mut ui = Ui::new(&label, o.json, o.quiet);
            ui.event(json!({"event": "asking", "to": show(&to), "files": count, "size": total}));
            ui.say(&format!("Waiting for {} to say yes...", to.name));
            let t = Arc::new(Transfer { total, ..Default::default() });
            let mut begun: Option<Instant> = None;
            let mut told = false;
            let n = send(&me, &to, &files, &o.pin, code.as_ref(), t.clone(), |done| if !told && let Ok(p) = t.pin.lock() && !p.is_empty() {
                told = true;
                ui.say(&format!("Both should show the number {p}"));
            } else if done > 0 {
                begun.get_or_insert_with(Instant::now);
                ui.progress(done, done, Some(total), 1);
            })?;
            let secs = begun.map_or(0., |b| b.elapsed().as_secs_f64());
            ui.ok(&format!("{label}  {} sent to {} in {}", size(total), to.name, span(secs)));
            ui.event(json!({"event": "done", "to": show(&to), "files": n, "size": total, "seconds": secs}));
            Ok(())
        }
        _ => {
            let dir = o.dir.clone().unwrap_or(".".into());
            std::fs::create_dir_all(&dir)?;
            let (yes, json, once) = (o.yes, o.json, o.once);
            if !yes && !std::io::stdin().is_terminal() {
                return fail(USAGE, "Nobody is here to say yes. Add --yes to take everything");
            }
            type Now = Option<(Ui, Arc<Transfer>, Instant)>;
            let now: Arc<Mutex<Now>> = Arc::default();
            let (n2, n3, quiet) = (now.clone(), now.clone(), o.quiet);
            let me = Me::start(&o.name.clone().unwrap_or_else(device_name),
                Box::new(move |f: &Offer| {
                    if let Some(t) = &f.text {
                        if json { println!("{}", json!({"event": "text", "from": show(&f.from), "text": t})) } else { println!("{t}") }
                        if once { STOP.store(true, SeqCst) }
                        return Some(dir.clone());
                    }
                    let all: u64 = f.files.iter().map(|x| x.1).sum();
                    if !yes {
                        let what = if let [one] = f.files.as_slice() { one.0.clone() } else { format!("{} files", f.files.len()) };
                        let same = f.pin.as_ref().map_or(String::new(), |p| format!(" It should show {p}."));
                        eprint!("{} wants to send you {what}, {}.{same} Take it? [Y/n] ", f.from.name, size(all));
                        let _ = std::io::stderr().flush();
                        if !read_line().is_some_and(|l| ["", "y", "yes"].contains(&l.to_lowercase().as_str())) {
                            return None;
                        }
                    }
                    Some(dir.clone())
                }),
                Box::new(move |n| match n {
                    News::Begins(f, t) => {
                        let label = if let [one] = f.files.as_slice() { one.0.clone() } else { format!("{} files", f.files.len()) };
                        let ui = Ui::new(&label, json, quiet);
                        ui.event(json!({"event": "start", "from": show(&f.from), "files": f.files.len(), "size": t.total}));
                        *n2.lock().unwrap() = Some((ui, t, Instant::now()));
                    }
                    News::Got(p) => {
                        if let Some((ui, ..)) = n2.lock().unwrap().as_mut() {
                            ui.event(json!({"event": "file", "path": p}));
                            if !json { ui.say(&p.strip_prefix(".").unwrap_or(p).display().to_string()) }
                        }
                    }
                    News::Ends(p, r) => {
                        if let Some((mut ui, t, begun)) = n2.lock().unwrap().take() {
                            match r {
                                Ok(()) => {
                                    if once { STOP.store(true, SeqCst) }
                                    ui.ok(&format!("{} from {} in {}", size(t.total), p.name, span(begun.elapsed().as_secs_f64())));
                                    ui.event(json!({"event": "done", "from": show(p), "size": t.total, "seconds": begun.elapsed().as_secs_f64()}));
                                }
                                Err(e) => {
                                    ui.say(&e);
                                    ui.event(json!({"event": "error", "message": e}));
                                }
                            }
                        }
                    }
                }))?.with_quick_share(true);
            if json {
                println!("{}", json!({"event": "ready", "name": me.name, "port": me.port}));
            } else {
                eprintln!("Ready. Others see this device as \"{}\". Ctrl+C to stop.", me.name);
            }
            while !STOP.load(SeqCst) {
                thread::sleep(Duration::from_millis(30));
                if let Some((ui, t, _)) = n3.lock().unwrap().as_mut() {
                    let done = t.done.load(SeqCst);
                    ui.progress(done, done, Some(t.total), 1);
                }
            }
            thread::sleep(Duration::from_millis(100)); // the last answer is still on its way
            me.close();
            Ok(())
        }
    }
}
