//! Videos and sound from sites. yt-dlp says where things are; everything else we do ourselves:
//! getting picture and sound at once over several connections, joining them (mp4.rs), and
//! letting someone watch meanwhile.
use crate::{Opts, around, deliver, fetch::{EXPIRED, Job, STOP, Source}, mp4, net::*, play, tools, ui::Ui, util::*};
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, atomic::{AtomicU64, Ordering::SeqCst}},
    thread,
    time::{Duration, Instant, UNIX_EPOCH},
};

/// One question to yt-dlp: what it found, and what it said.
pub fn ask(url: &str, more: &[&str], headers: &[(String, String)], login: Option<&str>) -> Res<(Option<Value>, String)> {
    let Some(mut c) = tools::ytdlp() else { return Ok((None, String::new())) };
    pass(&mut c, url, login);
    c.args(["-J", "--flat-playlist", "--no-playlist", "--no-warnings", "--use-extractors", "default,-generic"]).args(more);
    for (k, v) in headers {
        c.args(["--add-headers", &format!("{k}:{v}")]);
    }
    let (out, said) = answer(c.args(["--", url]), 90)?;
    Ok((serde_json::from_slice::<Value>(&out).ok().filter(|v| v.is_object()), said))
}

/// What the site has at this address, in yt-dlp's words. Err: why not. Ok(None): it does not know the site.
pub fn look(url: &str, headers: &[(String, String)], any: bool, login: Option<&str>) -> Res<Option<Value>> {
    // Closed to strangers in any case, so do not even knock.
    if login.is_none() && let Some(o) = around::first(url) && let (Some(mut v), _) = ask(&o.url, o.more, headers, None)? {
        o.sign(&mut v, url);
        return Ok(Some(v));
    }
    if login.is_none() && around::shut(url) {
        return fail(NETWORK, if around::read(url) { "There is no video" } else { "The site did not answer. Try again in a moment" });
    }
    let (found, said) = ask(url, if any { &["--use-extractors", "default"] } else { &[] }, headers, login)?;
    if found.is_some() { return Ok(found) }
    if said.is_empty() || said.contains("No suitable extractor") || said.contains("Unsupported URL") {
        return Ok(around::card(url));
    }
    if login.is_none() && let Some(o) = around::other(url, &said) && let (Some(mut v), _) = ask(&o.url, o.more, headers, None)? {
        o.sign(&mut v, url);
        return Ok(Some(v));
    }
    if let Some(v) = around::card(url) { return Ok(Some(v)) }
    fail(NETWORK, why(&said))
}

/// From the command line; the app says it with the variable below.
pub static LOGIN: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The browser whose logins may be used, if someone said so.
pub fn login() -> Option<String> {
    LOGIN.get().cloned().or_else(|| std::env::var("SUPERFETCHER_LOGIN").ok()).filter(|b| BROWSERS.iter().any(|x| x.0 == b))
}

/// (what the tools call it, where it keeps its things: Linux, Mac, Windows)
pub const BROWSERS: [(&str, &str, &str, &str); 11] = [
    ("firefox", ".mozilla/firefox", "Library/Application Support/Firefox", "AppData/Roaming/Mozilla/Firefox"),
    ("chrome", ".config/google-chrome", "Library/Application Support/Google/Chrome", "AppData/Local/Google/Chrome"),
    ("brave", ".config/BraveSoftware", "Library/Application Support/BraveSoftware", "AppData/Local/BraveSoftware"),
    ("edge", ".config/microsoft-edge", "Library/Application Support/Microsoft Edge", "AppData/Local/Microsoft/Edge"),
    ("chromium", ".config/chromium", "Library/Application Support/Chromium", "AppData/Local/Chromium"),
    ("vivaldi", ".config/vivaldi", "Library/Application Support/Vivaldi", "AppData/Local/Vivaldi"),
    ("safari", "-", "Library/Safari", "-"),
    ("opera", ".config/opera", "Library/Application Support/com.operasoftware.Opera", "AppData/Roaming/Opera Software/Opera Stable"),
    // Relatives the tools do not know by name: they get the folder.
    ("zen", ".zen", "Library/Application Support/zen", "AppData/Roaming/zen"),
    ("librewolf", ".librewolf", "Library/Application Support/librewolf", "AppData/Roaming/librewolf"),
    ("ardia", ".local/share/ardia-gpui/Chromium", "-", "-"),
];

fn place(b: &(&str, &str, &str, &str)) -> PathBuf {
    crate::app::home().join(if cfg!(windows) { b.3 } else if cfg!(target_os = "macos") { b.2 } else { b.1 })
}

/// Lets a tool in where the person is logged in: with their browser, or with what the window for
/// it in the Android app left behind (Main.java).
pub fn pass(c: &mut std::process::Command, url: &str, browser: Option<&str>) {
    if let Some(b) = browser {
        let like = match b { "zen" | "librewolf" => "firefox", "ardia" => "chromium", _ => "" };
        let folder = BROWSERS.iter().find(|x| x.0 == b).map(place).filter(|_| !like.is_empty());
        c.args(["--cookies-from-browser", &folder.map_or(b.to_string(), |p| format!("{like}:{}", p.display()))]);
    } else if cfg!(target_os = "android") {
        let h = host(url).to_lowercase();
        let base = h.rsplitn(3, '.').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(".");
        let f = crate::app::home().join("logins").join(base + ".txt");
        if f.is_file() {
            c.arg("--cookies").arg(f);
        }
    }
}

/// Browsers on this computer.
pub fn browsers() -> Vec<&'static str> {
    if cfg!(target_os = "android") { return vec!["here"] }
    // The one used last first. Many a folder is only a leftover.
    fn used(dir: &Path, deep: u32) -> Option<std::time::SystemTime> {
        fs::read_dir(dir).ok()?.flatten().filter_map(|e| {
            let name = e.file_name();
            if deep > 0 && e.file_type().ok()?.is_dir() { return used(&e.path(), deep - 1) }
            ["Cookies", "cookies.sqlite", "Cookies.binarycookies"].iter().any(|c| name == *c).then(|| e.metadata().ok()?.modified().ok()).flatten()
        }).max()
    }
    let mut all: Vec<_> = BROWSERS.iter().filter_map(|b| {
        Some((used(&place(b), 4)?, b.0))
    }).filter(|b| b.0.elapsed().is_ok_and(|e| e < Duration::from_secs(60 * 86400))).collect();
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    all.into_iter().map(|b| b.1).take(3).collect()
}

/// What a tool prints, and what it complains about.
fn answer(c: &mut std::process::Command, most: u64) -> Res<(Vec<u8>, String)> {
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let out = thread::spawn(move || { let mut b = vec![]; let _ = out.read_to_end(&mut b); b });
    let err = thread::spawn(move || { let mut b = vec![]; let _ = err.read_to_end(&mut b); String::from_utf8_lossy(&b).into_owned() });
    let begun = Instant::now();
    while child.try_wait()?.is_none() {
        if STOP.load(SeqCst) || begun.elapsed() > Duration::from_secs(most) {
            let _ = child.kill();
            let _ = child.wait();
            return if STOP.load(SeqCst) { fail(PAUSED, "Paused") } else { fail(NETWORK, "The site did not answer") };
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok((out.join().unwrap_or_default(), err.join().unwrap_or_default()))
}

/// The photos at this address, in full size. None: gallery-dl does not know such pages.
fn photos(url: &str, login: Option<&str>) -> Res<Option<Vec<Value>>> {
    let Some(mut c) = tools::gallery() else { return Ok(None) };
    c.args(["--config-ignore", "-j", "--range", "1-200", "-R", "1", "--http-timeout", "20", "-o", "ratelimit=abort", "-o", "sleep-429=5"]);
    pass(&mut c, url, login);
    let (out, said) = answer(c.args(["--", url]), 45)?;
    if said.contains("Unsupported URL") || said.contains("No suitable extractor") {
        return Ok(None);
    }
    let all: Value = serde_json::from_slice(&out).unwrap_or_default();
    let mut found = vec![];
    for e in all.as_array().into_iter().flatten() {
        if e[0] == -1 {
            // Sometimes it only names the thing it missed. That tells nobody anything.
            let m = e[1]["message"].as_str().unwrap_or("").trim_matches('\'');
            return if m.contains(' ') { fail(NETWORK, m.to_string()) } else { Ok(Some(vec![])) };
        }
        let (at, m) = (e[1].as_str().unwrap_or(""), &e[2]);
        let ext = m["extension"].as_str().unwrap_or("").to_lowercase();
        if e[0] != 3 || !at.starts_with("http") || !["jpg", "jpeg", "png", "webp", "gif", "avif", "heic", "svg", "bmp", "tiff"].contains(&ext.as_str()) { continue }
        let text = ["title", "content", "description", "caption"].iter().find_map(|k| m[k].as_str().filter(|t| !t.trim().is_empty()));
        let by = [&m["author"]["name"], &m["user"]["name"], &m["username"], &m["uploader"], &m["pinner"]["username"]].into_iter().find_map(|v| v.as_str());
        found.push(json!({"url": at, "ext": ext, "title": text, "by": by, "width": m["width"], "height": m["height"]}));
    }
    Ok(Some(found))
}

/// The photos at this address. The download that follows a look does not ask the site again.
fn stills(url: &str, login: Option<&str>) -> Res<Option<Vec<Value>>> {
    let key = format!("{url}#photos");
    if let Some(Value::Array(v)) = remembered(&key) { return Ok(Some(v)) }
    let found = find_stills(url, login)?;
    if let Some(v) = found.as_ref().filter(|v| !v.is_empty()) { remember(&key, &json!(v)) }
    Ok(found)
}

fn find_stills(url: &str, login: Option<&str>) -> Res<Option<Vec<Value>>> {
    // gallery-dl is turned away there without a login, so it goes last or not at all.
    if login.is_none() && around::knows(url) {
        let v = around::photos(url);
        if !v.is_empty() { return Ok(Some(v)) }
        if around::shut(url) { return fail(NETWORK, if around::read(url) { "There is nothing to download in this post" } else { "The site did not answer. Try again in a moment" }) }
    }
    tools::prepare_gallery().and_then(|_| photos(url, login))
}

/// A list with something in it. Of a post with photos only the empty places are left.
pub fn filled(info: &Value) -> bool {
    info["_type"] == "playlist" && info["entries"].as_array().is_some_and(|e| e.iter().any(|e| e.is_object()))
}

/// Names for the photos of one post.
fn named(pictures: &[Value], title: &str, by: Option<&str>) -> (String, Vec<Value>) {
    // Without the links in it. A post without words is called after whoever wrote it.
    let words = title.split_whitespace().filter(|w| !w.starts_with("http://") && !w.starts_with("https://")).collect::<Vec<_>>().join(" ");
    let words = if words.is_empty() { by.unwrap_or("") } else { &words };
    let short = if words.is_empty() { String::new() } else { clean_name(&words.replace(['/', '\\'], "-").chars().take(80).collect::<String>()) };
    let count = pictures.len();
    let all = pictures.iter().enumerate().map(|(n, p)| {
        let stem = if short.is_empty() { "Photo" } else { short.trim_end_matches('.') };
        json!({"url": p["url"], "name": format!("{stem}{}.{}", if count > 1 { format!(" {}", n + 1) } else { String::new() }, p["ext"].as_str().unwrap_or("jpg")), "width": p["width"], "height": p["height"]})
    }).collect();
    (short, all)
}

/// Gets every photo of a post. Ok(false): there are none.
pub fn album(url: &str, o: &Opts, dir: &Path) -> Res<bool> {
    let found = stills(url, login().as_deref())?.unwrap_or_default();
    let Some(first) = found.first() else { return Ok(false) };
    let (short, all) = named(&found, first["title"].as_str().unwrap_or(""), first["by"].as_str());
    let one = |p: &Value, o: Opts| {
        let at = p["url"].as_str().unwrap_or("");
        crate::get(&Arc::new(Net::new(vec![], &[])), at, &Opts { name: p["name"].as_str().map(String::from), raw: true, audio: false, only: None, ..o })
    };
    if let [p] = &all[..] {
        return one(p, o.clone()).map(|_| true);
    }
    let title = if short.is_empty() { "Photos" } else { short.trim_end_matches('.') };
    let to = match &o.out { Some(p) => p.clone(), None => dir.join(title) };
    fs::create_dir_all(&to)?;
    let mut ui = Ui::new(title, o.json, o.quiet);
    ui.event(json!({"event": "start", "url": url, "name": title}));
    let (mut size, mut why) = (0, vec![]);
    for (n, p) in all.iter().enumerate() {
        ui.event(json!({"event": "stage", "stage": format!("{} of {}", n + 1, all.len())}));
        let file = to.join(p["name"].as_str().unwrap_or("Photo"));
        // What an earlier run finished stays.
        if !file.is_file() {
            match one(p, Opts { json: false, quiet: true, out: Some(file.clone()), sort: false, unpack: false, ..o.clone() }) {
                Err(f) if f.code == PAUSED => return Err(f),
                Err(f) => why.push(format!("{}: {}", n + 1, f.msg)),
                Ok(()) => {}
            }
        }
        size += file.metadata().map_or(0, |m| m.len());
    }
    ui.event(json!({"event": "stage", "stage": ""}));
    if why.len() == all.len() {
        let _ = fs::remove_dir(&to);
        return fail(NETWORK, why.swap_remove(0));
    }
    if !why.is_empty() {
        let note = format!("{} of {} could not be downloaded", why.len(), all.len());
        ui.say(&format!("{note}:\n  {}", why.join("\n  ")));
        ui.event(json!({"event": "note", "note": note, "details": why}));
    }
    ui.ok(&format!("{}  {} photos, {}", to.display(), all.len(), crate::ui::size(size)));
    ui.event(json!({"event": "done", "url": url, "path": to, "size": size, "network_bytes": size, "reused_bytes": 0}));
    Ok(true)
}

/// Pages that are often about photos.
pub fn gallery(url: &str) -> bool {
    let h = host(url).to_lowercase();
    if h.ends_with("tiktok.com") { return url.contains("/photo/") }
    ["x.com", "twitter.com", "pinterest.", "pin.it", "instagram.com", "reddit.com", "redd.it", "tumblr.com", "flickr.com", "imgur.com", "bsky.app", "facebook.com", "threads.", "deviantart.com", "artstation.com", "unsplash.com", "pixiv.net", "vk.com", "weibo.", "behance.net", "linkedin.com"].iter().any(|k| h == *k || h.ends_with(&format!(".{k}")) || k.ends_with('.') && (h.starts_with(k) || h.contains(&format!(".{k}"))))
}

/// Everything there is to choose from at an address, for showing it: title, picture, sizes, photos.
pub fn offer(url: &str, login: Option<&str>) -> Res<Value> {
    let url = &around::real(url)[..];
    let login = login.filter(|b| BROWSERS.iter().any(|x| x.0 == *b));
    let film = || -> Res<Option<Value>> {
        if let Some(i) = remembered(url).filter(|_| login.is_none()) { return Ok(Some(i)) }
        tools::prepare().or_else(|f| if tools::ytdlp().is_some() { Ok(()) } else { Err(f) })?;
        let found = look(url, &[], false, login)?;
        if let Some(v) = &found { remember(url, v) }
        Ok(found)
    };
    let still = || stills(url, login);
    let (info, stills) = if gallery(url) {
        thread::scope(|s| {
            let t = s.spawn(still);
            (film(), t.join().unwrap_or(Ok(None)))
        })
    } else {
        match film() {
            Ok(None) if tools::gallery().is_some() => (Ok(None), still()),
            i => (i, Ok(None)),
        }
    };
    let complain = |f: Fail| -> Res<Value> {
        if f.code == PAUSED { return Err(f) }
        let low = f.msg.to_lowercase();
        let wall = ["log in", "login", "logged", "sign in", "cookies", "401", "403", "unauthorized", "private", "not granting", "rate-limit", "unavailable", "empty media", "blocked", "your age", "age-restricted", "authentic"].iter().any(|w| low.contains(w));
        let closed = ["log in", "login", "logged", "sign in", "401", "unauthorized", "not granting", "empty media", "authentic"].iter().any(|w| low.contains(w));
        let msg = if closed { "The site shows this only to people who are logged in".into() } else { f.msg };
        Ok(json!({"known": true, "error": msg, "logins": if wall && login.is_none() { browsers() } else { vec![] }}))
    };
    let pictures = stills.as_ref().ok().and_then(|s| s.clone()).unwrap_or_default();
    let Some(info) = info.as_ref().ok().and_then(|i| i.clone()).filter(|i| filled(i) || i["formats"].as_array().is_some_and(|f| !f.is_empty())).or_else(|| (!pictures.is_empty()).then(|| json!({}))) else {
        return match (info, stills) {
            (Ok(_), Ok(_)) => Ok(json!({"known": false, "page": around::title(url)})),
            // A post with photos: that it has no video is not the reason.
            (Err(a), Err(f)) if a.msg.to_lowercase().contains("no video") => complain(f),
            (Err(a), Ok(_)) if a.msg.to_lowercase().contains("no video") => Ok(json!({"known": true, "error": "Nothing to download there", "logins": if login.is_none() { browsers() } else { vec![] }})),
            (Err(f), _) | (_, Err(f)) => complain(f),
        };
    };
    let list = info["_type"] == "playlist";
    let ff = tools::ffmpeg();
    let size = |w: &Way| {
        let one = |f: &Value| f["filesize"].as_u64().or(f["filesize_approx"].as_u64()).unwrap_or(0);
        match w { Way::Join(v) => v.iter().map(one).sum(), Way::File(f) | Way::Stream(f) => one(f), Way::Theirs => 0 }
    };
    let formats = || info["formats"].as_array().into_iter().flatten().filter(|f| f["has_drm"] != true);
    let mut highs: Vec<u64> = formats().filter(|f| f["vcodec"] != "none").map(tall).collect();
    highs.sort_unstable();
    highs.dedup();
    let picks: Vec<Value> = if list { vec![] } else {
        highs.iter().rev().filter(|h| **h >= 240 || highs.len() < 3).map(|h| json!({"q": h, "size": size(&choose(&info, false, *h as u32, ff, true))})).collect()
    };
    let sound = !list && formats().any(|f| f["acodec"] != "none" && !f["acodec"].is_null() || f["vcodec"] == "none");
    let name = info["title"].as_str().filter(|t| !t.is_empty()).or(pictures.first().and_then(|p| p["title"].as_str())).unwrap_or("").to_string();
    let by = info["channel"].as_str().or(info["uploader"].as_str()).or(pictures.first().and_then(|p| p["by"].as_str()));
    let (short, stills) = named(&pictures, &name, by);
    // Its own picture, best and small.
    let covers: Vec<&Value> = info["thumbnails"].as_array().into_iter().flatten().filter(|t| t["url"].as_str().is_some_and(|u| u.starts_with("http"))).collect();
    let jpg = |t: &&&Value| t["url"].as_str().is_some_and(|u| u.split('?').next().is_some_and(|u| u.ends_with(".jpg")));
    let best = covers.iter().rev().find(jpg).or(covers.last()).and_then(|t| t["url"].as_str());
    let small = covers.iter().filter(jpg).find(|t| t["width"].as_u64().is_some_and(|w| (300..900).contains(&w))).and_then(|t| t["url"].as_str()).or(best).or(info["thumbnail"].as_str()).or(pictures.first().and_then(|p| p["url"].as_str()));
    let shown = small.and_then(picture).filter(|b| b.len() < 3 << 20).and_then(|b| Some(format!("data:{};base64,{}", look_of(&b)?, base64(&b))));
    Ok(json!({"known": true, "title": name, "by": by,
        "seconds": info["duration"], "thumb": shown, "live": info["is_live"] == true, "picks": picks, "sound": sound.then(|| size(&choose(&info, true, 0, ff, true))),
        "list": if list { info["entries"].as_array().map(|e| e.iter().filter(|e| e.is_object()).count()) } else { None }, "photos": stills,
        "cover": best.filter(|_| pictures.is_empty() && !list).map(|u| json!({"url": u, "name": format!("{}.jpg", if short.is_empty() { "Cover" } else { short.trim_end_matches('.') })}))}))
}

/// The type of a picture, by how it begins.
fn look_of(b: &[u8]) -> Option<&'static str> {
    Some(match b {
        [0xff, 0xd8, ..] => "image/jpeg",
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [b'G', b'I', b'F', ..] => "image/gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        _ => return None,
    })
}

/// The reason in yt-dlp's complaint, without what only programmers want to read.
pub fn why(said: &str) -> String {
    let Some(l) = said.lines().rev().find_map(|l| l.strip_prefix("ERROR: ")) else {
        // Not its own words: something is wrong with the tool itself. The last line says what.
        let l = said.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("no answer");
        return format!("The video could not be found: {}", l.chars().take(200).collect::<String>());
    };
    if l.contains("DRM") { return "This video is copy protected".into() }
    let l = l.strip_prefix('[').and_then(|l| l.split_once("] ")).map_or(l, |x| x.1);
    let l = l.split_once(": ").filter(|x| !x.0.contains(' ')).map_or(l, |x| x.1);
    l.split(". ").next().unwrap_or(l).split("; please report").next().unwrap_or(l).trim_end_matches('.').to_string()
}

fn has(f: &Value, k: &str) -> bool {
    f[k].as_str().is_some_and(|c| c != "none")
}
fn tall(f: &Value) -> u64 {
    // An upright video of 1080 by 1920 is what people call 1080p too.
    let (h, w) = (f["height"].as_u64().unwrap_or(0), f["width"].as_u64().unwrap_or(u64::MAX));
    if w > 0 { h.min(w) } else { h }
}
fn direct(f: &Value) -> bool {
    matches!(f["protocol"].as_str(), Some("https" | "http")) && f["url"].is_string() && f["cookies"].is_null() && f["has_drm"] != true
}
fn parts(f: &Value) -> bool {
    direct(f) && matches!(f["ext"].as_str(), Some("mp4" | "m4a"))
}

/// How to get it.
#[derive(Debug)]
pub enum Way {
    /// Fragments to put together: picture and sound, or one of them.
    Join(Vec<Value>),
    /// One ordinary file.
    File(Value),
    /// An HLS stream with picture and sound in one.
    Stream(Value),
    /// Leave it to yt-dlp and ffmpeg.
    Theirs,
}

/// The best way to what was asked for. Formats come from yt-dlp with the best last.
pub fn choose(info: &Value, audio: bool, most: u32, ffmpeg: bool, joins: bool) -> Way {
    let all: Vec<&Value> = info["formats"].as_array().into_iter().flatten().filter(|f| f["has_drm"] != true).collect();
    let most = if most == 0 { u64::MAX } else { most as u64 };
    let sound = || all.iter().rev().find(|f| joins && parts(f) && has(f, "acodec") && !has(f, "vcodec")).copied();
    if audio {
        if let Some(s) = sound() { return Way::Join(vec![s.clone()]) }
        if ffmpeg { return Way::Theirs }
        return all.iter().rev().find(|f| direct(f) && f["vcodec"] == "none").map_or(Way::Theirs, |f| Way::File((*f).clone()));
    }
    // The best that is not too big, or else the smallest there is.
    let pick = |fits: &dyn Fn(&Value) -> bool| {
        let some: Vec<&&Value> = all.iter().filter(|f| fits(f)).collect();
        some.iter().rev().find(|f| tall(f) <= most).or_else(|| some.first()).map(|f| (**f).clone())
    };
    let film = |f: &Value| !matches!(f["vcodec"].as_str(), Some("none"));
    let pair = sound().and_then(|s| Some(vec![pick(&|f| parts(f) && has(f, "vcodec") && !has(f, "acodec") && f["acodec"].is_string())?, s.clone()]));
    let file = pick(&|f| direct(f) && film(f) && f["acodec"] != "none");
    let stream = pick(&|f| matches!(f["protocol"].as_str(), Some("m3u8_native" | "m3u8")) && film(f) && f["acodec"] != "none");
    let theirs = pick(&|f| film(f)).filter(|_| ffmpeg);
    let high = |f: Option<&Value>| f.map_or(0, |f| tall(f) + 1);
    let mut ways = vec![(high(pair.as_ref().map(|p| &p[0])), 3, pair.map(Way::Join)), (high(file.as_ref()), 2, file.map(Way::File)), (high(stream.as_ref()), 1, stream.map(Way::Stream)), (high(theirs.as_ref()), 0, theirs.map(|_| Way::Theirs))];
    ways.retain(|w| w.2.is_some());
    ways.into_iter().max_by_key(|w| (w.0, w.1)).and_then(|w| w.2).unwrap_or(Way::Theirs)
}

fn headers(f: &Value) -> Vec<(String, String)> {
    f["http_headers"].as_object().into_iter().flatten().filter(|(k, _)| !k.eq_ignore_ascii_case("accept-encoding")).filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()
}

pub fn title(info: &Value) -> String {
    let t = info["title"].as_str().or(info["id"].as_str()).unwrap_or("Video");
    let t = t.replace(['/', '\\'], "-");
    let t: String = t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(150).collect();
    let clean = clean_name(&t);
    clean.trim_end_matches('.').to_string()
}

/// Gets one video in the way we chose. Ok(false): yt-dlp has to do it after all.
pub fn get(url: &str, o: &Opts, dir: &Path, info: &Value) -> Res<bool> {
    let name = title(info);
    for joins in [true, false] {
        match choose(info, o.audio, o.quality, tools::ffmpeg(), joins) {
            Way::Join(f) => match join(url, o, dir, info, &f)? {
                true => return Ok(true),
                false => continue,
            },
            Way::File(f) => {
                let at = f["url"].as_str().unwrap_or("");
                let net = Arc::new(Net::new(headers(&f), &[at.to_string()]));
                let ext = f["ext"].as_str().filter(|e| e.len() < 6).unwrap_or("mp4");
                let o = Opts { name: Some(format!("{name}.{ext}")), raw: true, audio: false, only: None, ..o.clone() };
                return crate::get(&net, at, &o).map(|_| true);
            }
            Way::Stream(f) => {
                let at = f["url"].as_str().unwrap_or("");
                let net = Net::new(headers(&f), &[at.to_string()]);
                let o = Opts { name: Some(format!("{name}.ts")), audio: false, ..o.clone() };
                return crate::hls::get(&net, at, &o, dir);
            }
            Way::Theirs => return Ok(false),
        }
    }
    Ok(false)
}

#[allow(clippy::type_complexity)]
fn beginning(net: &Net, url: &str) -> Res<Option<(mp4::Track, u64, Vec<u8>, f64)>> {
    let (mut ask, mut trip) = (192 << 10, 0.);
    for _ in 0..4 {
        let begun = Instant::now();
        let r = net.open(url, Some((0, ask)), None).or_else(|e| fail(NETWORK, e))?;
        if r.res.status() == 403 || r.res.status() == 410 {
            return fail(NETWORK, EXPIRED);
        }
        if trip == 0. { trip = begun.elapsed().as_secs_f64() / 3. }
        let Some((0, size)) = content_range(&r.res) else { return Ok(None) };
        let mut b = vec![];
        r.res.into_body().into_reader().take(ask).read_to_end(&mut b).or_else(|e| fail(NETWORK, e.to_string()))?;
        match mp4::head(&b, size) {
            mp4::Head::Fine(t) => return Ok(Some((t, size, b, trip))),
            mp4::Head::More(n) => ask = n.min(size),
            mp4::Head::Other => return Ok(None),
        }
    }
    Ok(None)
}

fn join(url: &str, o: &Opts, dir: &Path, info: &Value, formats: &[Value]) -> Res<bool> {
    let name = format!("{}.{}", title(info), if o.audio { "m4a" } else { "mp4" });
    let mut ui = Ui::new(&name, o.json, o.quiet);
    ui.rename(&name);
    let tags = { let info = info.clone(); thread::spawn(move || tags(&info)) };
    let nets: Vec<Arc<Net>> = formats.iter().map(|f| Arc::new(Net::new(headers(f), &[f["url"].as_str().unwrap_or("").to_string()]))).collect();
    let heads: Vec<_> = thread::scope(|s| {
        let all: Vec<_> = formats.iter().zip(&nets).map(|(f, n)| s.spawn(|| beginning(n, f["url"].as_str().unwrap_or("")))).collect();
        all.into_iter().map(|t| t.join().unwrap_or(Ok(None))).collect::<Res<Vec<_>>>()
    })?;
    let Some(heads) = heads.into_iter().collect::<Option<Vec<_>>>() else { return Ok(false) };
    let Some(plan) = mp4::plan(heads.iter().map(|h| h.0.clone()).collect()).map(Arc::new) else { return Ok(false) };

    let shop = deliver::workshop(dir, &format!("{url}{}", o.audio))?;
    let hold = deliver::hold(&shop)?;
    let (part, notes) = (shop.join("joined"), shop.join("joined.json"));
    let file = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&part)?;
    // The same formats with the same sizes are the same files, even at a new address.
    let same = json!([formats.iter().map(|f| f["format_id"].clone()).collect::<Vec<_>>(), heads.iter().map(|h| h.1).collect::<Vec<_>>(), plan.size]);
    let old = fs::read(&notes).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .filter(|n| n["same"] == same && file.metadata().is_ok_and(|m| m.len() == plan.size) && n["boot"].as_str().map(String::from) == boot());
    let mut done: Vec<Ranges> = heads.iter().map(|_| Ranges::default()).collect();
    if let Some(n) = &old {
        for (k, d) in done.iter_mut().enumerate() {
            n["done"][k].as_array().into_iter().flatten().for_each(|r| d.add(r[0].as_u64().unwrap_or(0), r[1].as_u64().unwrap_or(0).min(heads[k].1)));
        }
    } else {
        file.set_len(0)?;
        file.set_len(plan.size)?;
    }
    write_at(&file, &plan.head, 0)?;
    for (k, h) in heads.iter().enumerate() {
        plan.write(&file, k, &h.2, 0)?;
        done[k].add(0, h.2.len() as u64);
    }
    play::part(&part, &name, Some(plan.size));
    let jobs: Vec<Arc<Job>> = heads.iter().enumerate().map(|(k, h)| {
        let at = formats[k]["url"].as_str().unwrap_or("").to_string();
        let source = Source { origin: at.clone(), url: std::sync::Mutex::new(at), tag: None };
        Ok(Job::joined(nets[k].clone(), source, file.try_clone()?, h.1, done[k].clone(), if o.connections > 0 { o.connections } else { 16 }, h.3, (plan.clone(), k)))
    }).collect::<std::io::Result<_>>()?;
    let save = || {
        let d: Vec<_> = jobs.iter().map(|j| j.done().0).collect();
        let new = notes.with_extension("new");
        if fs::write(&new, json!({"same": same, "done": d, "boot": boot()}).to_string()).is_ok() { let _ = fs::rename(&new, &notes); }
    };
    let counts: Vec<[AtomicU64; 3]> = jobs.iter().map(|_| Default::default()).collect();
    let mut numbered = vec![false; plan.chunks.len()];
    let whole: u64 = heads.iter().map(|h| h.1).sum();
    let start: u64 = heads.iter().map(|h| h.2.len() as u64).sum();
    let sum = |n: usize| counts.iter().map(|c| c[n].load(SeqCst)).sum::<u64>();
    // How far the common file goes from `at` on. Fragments get their number on the way.
    // And which file is the one it waits for there.
    let mut reach = |at: u64| -> std::io::Result<(u64, Option<usize>)> {
        let (mut to, mut n) = (at.max(plan.head.len() as u64), plan.chunk(at));
        let done: Vec<Ranges> = jobs.iter().map(|j| j.done()).collect();
        while let Some(c) = plan.chunks.get(n) {
            let from = c.from + to - c.at;
            let end = done[c.track].reach(from).min(c.from + c.len);
            let all = done[c.track].reach(c.from) >= c.from + c.len;
            // Not all of it: only the picture is of use then, and it has the right number already.
            // Whoever jumped into the middle of it does not wait for what lies before.
            if end < c.from + c.len || !all && c.track > 0 {
                return Ok((if c.track == 0 { c.at + end - c.from } else { to }, Some(c.track)));
            }
            if all && !numbered[n] {
                plan.number(&file, c)?;
                numbered[n] = true;
            }
            to = c.at + c.len;
            n += 1;
        }
        Ok((to, None))
    };
    let r = thread::scope(|s| {
        let runs: Vec<_> = jobs.iter().zip(&counts).map(|(j, c)| s.spawn(move || {
            j.run(None, |have, net, lanes| { c[0].store(have, SeqCst); c[1].store(net, SeqCst); c[2].store(lanes as u64, SeqCst) })
        })).collect();
        // For each file: where somebody waits for it.
        let (mut saved, mut eyes) = (Instant::now(), vec![None::<u64>; jobs.len()]);
        while !runs.iter().all(|r| r.is_finished()) {
            for at in play::wishes() {
                if eyes.iter().all(|e| e.is_none()) {
                    play::pieces(plan.pieces(&formats.iter().map(|f| f["vcodec"].as_str().filter(|c| *c != "none").or(f["acodec"].as_str()).unwrap_or("")).collect::<Vec<_>>()));
                }
                let first = plan.chunk(at).min(plan.chunks.len() - 1);
                let own = plan.chunks[first].track;
                for (k, j) in jobs.iter().enumerate() {
                    // The other one stays where it is if somebody waits for it close to here.
                    if k != own && eyes[k].is_some_and(|e| plan.chunk(e).abs_diff(first) < 8) { continue }
                    eyes[k] = (k == own).then_some(at);
                    let next = plan.chunks[first..].iter().find(|c| c.track == k);
                    j.look_at(next.map_or(j.size, |c| c.from + if c.at < at && k == 0 { at - c.at } else { 0 }));
                }
            }
            let mut slow = vec![];
            for at in eyes.iter().flatten() {
                let (to, who) = reach(*at)?;
                play::tell(*at, to);
                slow.extend(who);
            }
            if eyes.iter().any(|e| e.is_some()) {
                jobs.iter().enumerate().for_each(|(k, j)| j.calm(!slow.is_empty() && !slow.contains(&k)));
            }
            if saved.elapsed() > Duration::from_secs(1) {
                save();
                saved = Instant::now();
            }
            // One of them gave up: the other is of no use alone.
            if runs.iter().any(|r| r.is_finished()) && jobs.iter().any(|j| j.failed()) {
                jobs.iter().for_each(|j| j.give_up());
            }
            ui.progress(sum(0), start + sum(1), Some(whole), sum(2) as usize);
            thread::park_timeout(Duration::from_millis(15));
        }
        let all: Vec<Res<()>> = runs.into_iter().map(|r| r.join().unwrap_or_else(|_| fail(NETWORK, "Something went wrong"))).collect();
        // What one says after the other failed is only an echo.
        let bad = all.into_iter().filter_map(|r| r.err()).min_by_key(|f| f.msg.is_empty());
        bad.map_or(Ok(()), Err)
    });
    if let Err(f) = r {
        save();
        if f.code == PAUSED { ui.say("Paused. Run it again to continue.") }
        return Err(f);
    }
    if play::wanted().is_some() {
        // All of it, also what was jumped over: from now on it is read without asking.
        play::tell(0, reach(0)?.0);
    }
    ui.progress(whole, start + sum(1), Some(whole), 0);
    let made = shop.join(&name);
    let good = fs::File::create(&made).and_then(|to| plan.finish(&file, &to, &tags.join().unwrap_or_default()));
    if good.is_err_and(|e| e.kind() == std::io::ErrorKind::InvalidData) {
        // Not as its index promised. Then it stays as it was watched: in fragments, which most players take.
        reach(0)?;
        let _ = fs::remove_file(&made);
        deliver::rename(&part, &made)?;
    }
    drop((hold, jobs, file));
    deliver::hand_over(&mut ui, o, url, &shop, &made, dir, None, start + sum(1))?;
    Ok(true)
}

fn tags(info: &Value) -> mp4::Tags {
    let s = |k: &str| info[k].as_str().unwrap_or("").to_string();
    let date = s("upload_date");
    let cover = info["thumbnails"].as_array().into_iter().flatten().rev().filter_map(|t| t["url"].as_str()).find(|u| u.split('?').next().is_some_and(|u| u.ends_with(".jpg")));
    let cover = cover.and_then(picture).filter(|b| b.starts_with(&[0xff, 0xd8])).unwrap_or_default();
    mp4::Tags {
        title: s("title"),
        artist: info["artist"].as_str().or(info["channel"].as_str()).or(info["uploader"].as_str()).unwrap_or("").into(),
        date: if date.len() == 8 { format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..]) } else { date },
        from: s("webpage_url"),
        cover,
        chapters: info["chapters"].as_array().into_iter().flatten().filter_map(|c| Some((c["start_time"].as_f64()?, c["title"].as_str()?.to_string()))).collect(),
    }
}

/// A small picture from the web.
pub fn picture(url: &str) -> Option<Vec<u8>> {
    Net::new(vec![], &[]).small(url, None, 4 << 20, Duration::from_secs(10))?.1
}

/// What `look` found, kept for the download that follows, so that nobody waits for it twice.
pub fn note(url: &str) -> Option<PathBuf> {
    let mut id = Sha::new();
    id.update(url.as_bytes());
    Some(crate::index::data_dir()?.join("looks").join(format!("{}.json", &id.hex()[..20])))
}

/// Notes from the last hours; the addresses in older ones have run out.
pub fn remembered(url: &str) -> Option<Value> {
    let p = note(url)?;
    let old = fs::metadata(&p).ok()?.modified().ok()?.elapsed().ok()?;
    if old > Duration::from_secs(3 * 3600) { return None }
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}

pub fn remember(url: &str, info: &Value) {
    let Some(p) = note(url) else { return };
    let Some(dir) = p.parent() else { return };
    let _ = fs::create_dir_all(dir);
    // Yesterday's are of no use to anybody.
    for f in fs::read_dir(dir).into_iter().flatten().flatten() {
        if f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.duration_since(UNIX_EPOCH).is_ok() && t.elapsed().is_ok_and(|e| e > Duration::from_secs(86400))) {
            let _ = fs::remove_file(f.path());
        }
    }
    let _ = crate::app::write_private(&p, &info.to_string());
}

pub fn forget(url: &str) {
    if let Some(p) = note(url) { let _ = fs::remove_file(p); }
}

#[cfg(test)]
#[test]
fn ways() {
    let f = |id: &str, p: &str, ext: &str, v: &str, a: &str, h: u64| json!({"format_id": id, "url": "https://h/x", "protocol": p, "ext": ext, "vcodec": v, "acodec": a, "height": h, "width": h * 2});
    let tube = json!({"formats": [f("140", "https", "m4a", "none", "mp4a", 0), f("251", "https", "webm", "none", "opus", 0), f("18", "https", "mp4", "avc1", "mp4a", 360), f("136", "https", "mp4", "avc1", "none", 720), f("137", "https", "mp4", "avc1", "none", 1080), f("313", "https", "webm", "vp9", "none", 1080)]});
    let ids = |w: Way| match w { Way::Join(v) => v.iter().map(|f| f["format_id"].as_str().unwrap().to_string()).collect::<Vec<_>>().join("+"), Way::File(f) => format!("file {}", f["format_id"]), Way::Stream(f) => format!("stream {}", f["format_id"]), Way::Theirs => "theirs".into() };
    assert_eq!(ids(choose(&tube, false, 0, true, true)), "137+140");
    assert_eq!(ids(choose(&tube, false, 720, true, true)), "136+140");
    assert_eq!(ids(choose(&tube, false, 144, true, true)), "136+140");
    assert_eq!(ids(choose(&tube, true, 0, true, true)), "140");
    assert_eq!(ids(choose(&tube, false, 0, true, false)), "theirs");
    assert_eq!(ids(choose(&tube, false, 0, false, false)), "file \"18\"");
    let post = json!({"formats": [f("hls", "m3u8_native", "mp4", "avc1", "mp4a", 720), {"format_id": "http", "url": "https://h/y", "protocol": "https", "ext": "mp4", "height": 1280, "width": 720}]});
    assert_eq!(ids(choose(&post, false, 0, true, true)), "file \"http\"");
    assert_eq!(why("ERROR: [youtube] abc: Private video. Sign in if you were invited"), "Private video");
    assert_eq!(why("ERROR: This format is DRM protected; Try selecting another format"), "This video is copy protected");
    assert_eq!(why("ERROR: [twitter] 1: Error(s) while querying API: Not found"), "Error(s) while querying API: Not found");
}
