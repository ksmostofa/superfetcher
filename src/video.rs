//! Videos and music from the sites yt-dlp knows. It finds the media; we show
//! progress, resume, and hand over the finished file.
use crate::{Opts, deliver, fetch::{LIMIT, STOP}, ui::Ui, util::*};
use std::{
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{atomic::Ordering::SeqCst, mpsc},
    thread,
    time::Duration,
};

fn tool() -> Option<PathBuf> {
    let name = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };
    let own = crate::index::data_dir().map(|d| d.join("bin"));
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).chain(own).map(|d| d.join(name)).find(|p| p.is_file())
}

/// Sites where the page itself is never what someone wants.
pub fn known(url: &str) -> bool {
    let h = crate::net::host(url).trim_start_matches("www.").trim_start_matches("m.");
    ["youtube.com", "youtu.be", "music.youtube.com", "vimeo.com", "twitch.tv", "soundcloud.com", "tiktok.com", "dailymotion.com", "bilibili.com"].contains(&h)
}

/// Something a player can open right away, for watching while the best version is on its way:
/// picture and sound in one file, and what to send along when asking for it.
pub fn simple(url: &str, audio: bool) -> Option<(String, Vec<(String, String)>)> {
    let what = if audio { "ba[protocol^=http][protocol!*=dash]/b[protocol^=http][protocol!*=dash]" } else { "b[protocol^=http][protocol!*=dash][vcodec^=avc]/b[protocol^=http][protocol!*=dash]" };
    let out = Command::new(tool()?).args(["--no-playlist", "--playlist-items", "1", "--no-warnings", "-f", what, "--print", "%(url)s", "--print", "%(http_headers)j", "--", url])
        .stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    let at = lines.next().filter(|l| l.starts_with("http"))?.to_string();
    let more = lines.next().and_then(|l| serde_json::from_str::<serde_json::Value>(l).ok());
    let more = more.as_ref().and_then(|m| m.as_object()).into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())));
    Some((at, more.filter(|h| !h.0.eq_ignore_ascii_case("accept-encoding")).collect()))
}

/// Ok(false): not a video page after all, so treat it as a plain file.
pub fn get(url: &str, o: &Opts, dir: &Path, stream: bool) -> Res<bool> {
    let Some(tool) = tool() else {
        if cfg!(target_os = "android") && (known(url) || o.audio || stream) {
            return fail(USAGE, "Videos do not work on Android yet. Send them to your computer");
        }
        if known(url) || o.audio || stream {
            return fail(USAGE, "Videos need yt-dlp. Install it from your package manager or https://github.com/yt-dlp/yt-dlp");
        }
        return Ok(false);
    };
    let shop = deliver::workshop(dir, &format!("{url}{}", o.audio))?;
    let lock = deliver::hold(&shop)?;
    let files = shop.join("files");
    let mut ui = Ui::new(crate::net::host(url), o.json, o.quiet);
    let mut first = fetch(&tool, url, o, &files, stream, &mut ui)?;
    if first.missing > 0 && !finished(&files).is_empty() {
        // Often it was only a hiccup. What is already here is not fetched again.
        let again = fetch(&tool, url, o, &files, stream, &mut ui)?;
        first = Run { net: first.net + again.net, list: again.list.or(first.list), ..again };
    }
    let mut done = finished(&files);
    if done.is_empty() {
        if first.said.contains("No suitable extractor") || first.said.contains("Unsupported URL") {
            drop(lock);
            let _ = std::fs::remove_dir_all(&shop);
            return Ok(false);
        }
        let why = first.said.lines().rev().find_map(|l| l.strip_prefix("ERROR: ")).unwrap_or("The video could not be downloaded");
        return fail(NETWORK, why.split(". ").next().unwrap_or(why).to_string());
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

fn fetch(tool: &Path, url: &str, o: &Opts, files: &Path, stream: bool, ui: &mut Ui) -> Res<Run> {
    let mut c = Command::new(tool);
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
    for (k, v) in &o.headers {
        c.args(["--add-headers", &format!("{k}:{v}")]);
    }
    let mut child = c.args(["--", url]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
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
