//! Videos and music from the sites yt-dlp knows. It finds the media; we show
//! progress, resume, and hand over the finished file.
use crate::{Opts, deliver, fetch::{LIMIT, STOP}, site, tools, ui::Ui, util::*};
use std::{
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{atomic::Ordering::SeqCst, mpsc},
    thread,
    time::Duration,
};

/// Sites where the page itself is never what someone wants.
pub fn known(url: &str) -> bool {
    let h = crate::net::host(url).trim_start_matches("www.").trim_start_matches("m.");
    ["youtube.com", "youtu.be", "music.youtube.com", "vimeo.com", "twitch.tv", "soundcloud.com", "tiktok.com", "dailymotion.com", "bilibili.com"].contains(&h)
}

/// Something a player can open right away, for watching while the best version is on its way:
/// picture and sound in one file, and what to send along when asking for it.
pub fn simple(url: &str, audio: bool) -> Option<(String, Vec<(String, String)>)> {
    let url = &crate::around::real(url)[..];
    let info = site::remembered(url).or_else(|| site::look(url, &[], true, site::login().as_deref()).ok()?)?;
    match site::choose(&info, audio, 0, false, false) {
        site::Way::File(f) => {
            let more = f["http_headers"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())));
            Some((f["url"].as_str()?.into(), more.filter(|h| !h.0.eq_ignore_ascii_case("accept-encoding")).collect()))
        }
        _ => None,
    }
}

/// Ok(false): not a video page after all, so treat it as a plain file.
pub fn get(url: &str, o: &Opts, dir: &Path, stream: bool) -> Res<bool> {
    let url = &crate::around::real(url)[..];
    tools::TELL.store(o.json, std::sync::atomic::Ordering::SeqCst);
    // Get it if this is surely about a video. For any other page it is not worth the wait.
    let photos = !o.audio && !stream && site::gallery(url);
    if known(url) || photos || o.audio || stream || tools::ytdlp().is_some() {
        tools::prepare().or_else(|f| if tools::ytdlp().is_some() { Ok(()) } else { Err(f) })?;
    }
    let Some(tool) = tools::ytdlp() else {
        if known(url) || o.audio || stream {
            return fail(USAGE, "Videos need yt-dlp. Install it from your package manager or https://github.com/yt-dlp/yt-dlp");
        }
        return Ok(false);
    };
    // One video without extras we do ourselves: that is faster, and it can be watched meanwhile.
    let mut known = None;
    if !o.subs || !tools::ffmpeg() {
        let mut kept = site::remembered(url).filter(|_| !o.fresh);
        if photos || self::known(url) {
            Ui::new("", o.json, o.quiet).event(serde_json::json!({"event": "stage", "stage": "Looking…"}));
        }
        for _ in 0..3 {
            let info = match kept.take() {
                Some(i) => i,
                None => match site::look(url, &o.headers, stream, site::login().as_deref()) {
                    Ok(Some(i)) => { site::remember(url, &i); i }
                    Ok(None) => return if photos { site::album(url, o, dir) } else { Ok(false) },
                    // No video, but photos will do.
                    Err(f) if photos && f.code != PAUSED => return match site::album(url, o, dir) {
                        Err(p) if p.code == PAUSED => Err(p),
                        Ok(true) => Ok(true),
                        _ => Err(f),
                    },
                    Err(f) => return Err(f),
                },
            };
            if photos && info["_type"] == "playlist" && !site::filled(&info) {
                return site::album(url, o, dir);
            }
            if info["_type"] == "playlist" && !tools::ffmpeg() {
                return list(url, o, dir, &info).map(|_| true);
            }
            if info["_type"] == "playlist" || info["is_live"] == true {
                break;
            }
            match site::get(url, o, dir, &info) {
                Ok(true) => return Ok(true),
                Ok(false) => { known = Some(info); break }
                // The addresses only live for some hours, and then new ones are needed.
                Err(f) if f.msg == crate::fetch::EXPIRED || f.code == NOT_FOUND => site::forget(url),
                // Turned away, while yt-dlp may know what this site wants to hear.
                Err(f) if f.msg.starts_with("The server answered 4") => { known = Some(info); break }
                Err(f) => return Err(f),
            }
        }
    }
    let shop = deliver::workshop(dir, &format!("{url}{}", o.audio))?;
    let lock = deliver::hold(&shop)?;
    let files = shop.join("files");
    let mut ui = Ui::new(crate::net::host(url), o.json, o.quiet);
        let mut first = fetch(tool, url, o, &files, stream, &mut ui, known.as_ref(), &[])?;
    let more = if site::login().is_none() { crate::around::tube(url, &first.said) } else { &[] };
    if first.missing > 0 && (!finished(&files).is_empty() || !more.is_empty()) {
        // Often it was only a hiccup. What is already here is not fetched again.
        let again = fetch(tools::ytdlp().unwrap_or_else(|| Command::new("yt-dlp")), url, o, &files, stream, &mut ui, None, more)?;
        first = Run { net: first.net + again.net, list: again.list.or(first.list), ..again };
    }
    let mut done = finished(&files);
    if done.is_empty() {
        if first.said.contains("No suitable extractor") || first.said.contains("Unsupported URL") {
            drop(lock);
            let _ = std::fs::remove_dir_all(&shop);
            return Ok(false);
        }
        return fail(NETWORK, site::why(&first.said));
    }
    drop(lock);
    let got = done.len();
    let made = if got == 1 && first.list.is_none() {
        done.remove(0)
    } else {
        let named = shop.join(crate::net::clean_name(first.list.as_deref().unwrap_or("Videos")));
        deliver::rename(&files, &named)?;
        named
    };
    if first.missing > 0 {
        // Never pretend a playlist is complete.
        let note = format!("{} of {} could not be downloaded:", first.missing, first.missing + got);
        let why: Vec<&str> = first.said.lines().filter(|l| l.starts_with("ERROR: [")).filter_map(|l| l.strip_prefix("ERROR: ")).take(20).collect();
        ui.say(&format!("{note}\n  {}", why.join("\n  ")));
        ui.event(serde_json::json!({"event": "note", "note": note.trim_end_matches(':'), "details": why}));
    }
    deliver::hand_over(&mut ui, o, url, &shop, &made, dir, None, first.net)?;
    Ok(true)
}

/// Every video of a list, one after the other, in a folder of its own.
fn list(url: &str, o: &Opts, dir: &Path, info: &serde_json::Value) -> Res<()> {
    let mut ui = Ui::new(crate::net::host(url), o.json, o.quiet);
    let to = dir.join(site::title(info));
    std::fs::create_dir_all(&to)?;
    ui.rename(&site::title(info));
    let all: Vec<&serde_json::Value> = info["entries"].as_array().into_iter().flatten().filter(|e| e["url"].is_string()).collect();
    let (mut why, mut size) = (vec![], 0);
    let quiet = Opts { json: false, quiet: true, out: None, sort: false, unpack: false, ..o.clone() };
    for (n, e) in all.iter().enumerate() {
        let url = e["url"].as_str().unwrap_or("");
        ui.event(serde_json::json!({"event": "stage", "stage": format!("{} of {}", n + 1, all.len())}));
        // What an earlier run finished is there under its number.
        let begins = format!("{:02} - ", n + 1);
        let here = |to: &Path| std::fs::read_dir(to).into_iter().flatten().flatten().find(|f| f.file_name().to_string_lossy().starts_with(&begins));
        if here(&to).is_none() {
            let r = site::look(url, &o.headers, true, site::login().as_deref()).and_then(|i| {
                let Some(mut i) = i else { return fail(NOT_FOUND, "There is no video") };
                i["title"] = format!("{begins}{}", site::title(&i)).into();
                if site::get(url, &quiet, &to, &i)? { Ok(()) } else { fail(USAGE, "This one needs ffmpeg") }
            });
            match r {
                Err(f) if f.code == PAUSED => return Err(f),
                Err(f) => why.push(format!("{}: {}", e["title"].as_str().unwrap_or(url), f.msg)),
                Ok(()) => {}
            }
        }
        size += here(&to).and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
    }
    ui.event(serde_json::json!({"event": "stage", "stage": ""}));
    if why.len() == all.len() {
        let _ = std::fs::remove_dir(&to);
        return fail(NETWORK, why.first().cloned().unwrap_or("There is nothing in this list".into()));
    }
    if !why.is_empty() {
        let note = format!("{} of {} could not be downloaded", why.len(), all.len());
        ui.say(&format!("{note}:\n  {}", why.join("\n  ")));
        ui.event(serde_json::json!({"event": "note", "note": note, "details": why}));
    }
    ui.ok(&format!("{}  {}", to.display(), crate::ui::size(size)));
    ui.event(serde_json::json!({"event": "done", "url": url, "path": to, "size": size, "network_bytes": size, "reused_bytes": 0}));
    Ok(())
}

/// Complete files only: no parts, thumbnails or bookkeeping.
fn finished(dir: &Path) -> Vec<PathBuf> {
    let skip = ["part", "ytdl", "temp", "webp", "jpg", "png", "vtt", "srt", "json"];
    let mut v: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.is_file() && !p.extension().is_some_and(|e| skip.contains(&&*e.to_string_lossy())))
        // Picture and sound before they are joined: name.f137.mp4
        .filter(|p| !p.file_stem().and_then(|s| Path::new(s).extension()).is_some_and(|e| {
            let e = e.to_string_lossy();
            e.len() > 1 && e.starts_with('f') && e[1..].starts_with(|c: char| c.is_ascii_digit())
        })).collect();
    v.sort();
    v
}

struct Run {
    net: u64,
    missing: usize,
    /// The playlist's title, if it is one.
    list: Option<String>,
    said: String,
}

/// `known`: what `look` found, so that nobody asks the site again.
#[allow(clippy::too_many_arguments)]
fn fetch(mut c: Command, url: &str, o: &Opts, files: &Path, stream: bool, ui: &mut Ui, known: Option<&serde_json::Value>, more: &[&str]) -> Res<Run> {
    // Without the generic extractor, pages it does not know are refused at once.
    c.args(["--use-extractors", if stream { "default" } else { "default,-generic" }, "--no-playlist", "--ignore-errors", "--no-simulate", "--progress", "--newline", "--color", "never",
        "--embed-metadata", "-o", "%(playlist_index&{:0>2} - |)s%(title).150B.%(ext)s", "--print", "before_dl:@name %(playlist_index&{} of |)s%(playlist_count&{}: |)s%(title)s",
        "--print", "before_dl:@list %(playlist_title|)s", "--progress-template",
        "download:@p %(info.id)s/%(info.format_id)s %(progress.downloaded_bytes)s %(progress.total_bytes,progress.total_bytes_estimate)s"]);
    c.arg("-P").arg(files);
    if o.audio {
        c.args(["-x", "--embed-thumbnail"]);
    } else {
        c.arg("--embed-chapters");
        if o.quality > 0 {
            c.args(["-S", &format!("res:{}", o.quality)]);
        }
        if o.subs {
            // English, and the language of this computer.
            let own: String = std::env::var("LANG").unwrap_or_default().chars().take_while(char::is_ascii_lowercase).collect();
            c.args(["--write-subs", "--embed-subs", "--sub-langs", &format!("en.*{}", if own.len() == 2 && own != "en" { format!(",{own}.*") } else { String::new() })]);
        }
    }
    let limit = LIMIT.load(SeqCst);
    if limit > 0 {
        c.args(["--limit-rate", &limit.to_string()]);
    }
    crate::site::pass(&mut c, url, crate::site::login().as_deref());
    for (k, v) in &o.headers {
        c.args(["--add-headers", &format!("{k}:{v}")]);
    }
    c.args(more);
    let note = files.with_file_name("info.json");
    match known.filter(|k| crate::app::write_private(&note, &k.to_string()).is_ok()) {
        Some(_) => { c.arg("--load-info-json").arg(&note); }
        None => { c.args(["--", url]); }
    }
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let (send, lines) = mpsc::channel();
    let out = child.stdout.take().unwrap();
    thread::spawn(move || BufReader::new(out).lines().map_while(Result::ok).for_each(|l| drop(send.send(l))));
    let mut err = child.stderr.take().unwrap();
    let errors = thread::spawn(move || {
        let mut b = vec![];
        let _ = err.read_to_end(&mut b);
        String::from_utf8_lossy(&b).into_owned()
    });
    // Picture and sound, and each video of a list, arrive one after the other; count them together.
    let (mut part, mut before, mut now, mut whole, mut list) = (String::new(), 0u64, 0u64, None, None);
    loop {
        if STOP.load(SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            ui.say("Paused. Run it again to continue.");
            return fail(PAUSED, "Paused");
        }
        match lines.recv_timeout(Duration::from_millis(100)) {
            Ok(l) => {
                if let Some(n) = l.strip_prefix("@name ") {
                    ui.rename(n);
                    ui.event(serde_json::json!({"event": "page", "page": true}));
                } else if let Some(n) = l.strip_prefix("@list ").map(str::trim).filter(|n| !n.is_empty()) {
                    list = Some(n.to_string());
                } else if let Some(p) = l.trim().strip_prefix("@p ") {
                    let w: Vec<&str> = p.split_whitespace().collect();
                    if w.len() == 3 {
                        if part != w[0] {
                            (part, before) = (w[0].into(), before + now);
                        }
                        now = w[1].parse::<f64>().unwrap_or(0.) as u64;
                        whole = w[2].parse::<f64>().ok().map(|t| before + t as u64);
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
        if now > 0 {
            ui.progress(before + now, before + now, whole, 1);
        }
    }
    child.wait()?;
    let said = errors.join().unwrap_or_default();
    Ok(Run { net: before + now, missing: said.lines().filter(|l| l.starts_with("ERROR: [")).count(), list, said })
}
