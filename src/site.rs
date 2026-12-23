//! Videos and sound from sites. yt-dlp says where things are; everything else we do ourselves:
//! getting picture and sound at once over several connections, joining them (mp4.rs), and
//! letting someone watch meanwhile.
use crate::{Opts, deliver, fetch::{EXPIRED, Job, STOP, Source}, mp4, net::*, play, tools, ui::Ui, util::*};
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

/// What the site has at this address, in yt-dlp's words. Err: why not. Ok(None): it does not know the site.
pub fn look(url: &str, headers: &[(String, String)], any: bool) -> Res<Option<Value>> {
    let Some(mut c) = tools::ytdlp() else { return Ok(None) };
    c.args(["-J", "--flat-playlist", "--no-playlist", "--no-warnings", "--use-extractors", if any { "default" } else { "default,-generic" }]);
    for (k, v) in headers {
        c.args(["--add-headers", &format!("{k}:{v}")]);
    }
    let mut child = c.args(["--", url]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let out = thread::spawn(move || { let mut b = vec![]; let _ = out.read_to_end(&mut b); b });
    let err = thread::spawn(move || { let mut b = vec![]; let _ = err.read_to_end(&mut b); String::from_utf8_lossy(&b).into_owned() });
    let begun = Instant::now();
    while child.try_wait()?.is_none() {
        if STOP.load(SeqCst) || begun.elapsed() > Duration::from_secs(90) {
            let _ = child.kill();
            let _ = child.wait();
            return if STOP.load(SeqCst) { fail(PAUSED, "Paused") } else { fail(NETWORK, "The site did not answer") };
        }
        thread::sleep(Duration::from_millis(20));
    }
    let (out, said) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    match serde_json::from_slice::<Value>(&out) {
        Ok(v) if v.is_object() => Ok(Some(v)),
        _ if said.contains("No suitable extractor") || said.contains("Unsupported URL") => Ok(None),
        _ => fail(NETWORK, why(&said)),
    }
}

/// The reason in yt-dlp's complaint, without what only programmers want to read.
pub fn why(said: &str) -> String {
    let l = said.lines().rev().find_map(|l| l.strip_prefix("ERROR: ")).unwrap_or("The video could not be downloaded");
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
    let mut reach = |at: u64| -> std::io::Result<u64> {
        let (mut to, mut n) = (at.max(plan.head.len() as u64), plan.chunk(at));
        let done: Vec<Ranges> = jobs.iter().map(|j| j.done()).collect();
        while let Some(c) = plan.chunks.get(n) {
            let from = c.from + to - c.at;
            let end = done[c.track].reach(from).min(c.from + c.len);
            if done[c.track].reach(c.from) < c.from + c.len {
                // Not all of it: only the picture is of use then, and it has the right number already.
                return Ok(if c.track == 0 { c.at + end - c.from } else { to });
            }
            if !numbered[n] {
                plan.number(&file, c)?;
                numbered[n] = true;
            }
            to = c.at + c.len;
            n += 1;
        }
        Ok(to)
    };
    let r = thread::scope(|s| {
        let runs: Vec<_> = jobs.iter().zip(&counts).map(|(j, c)| s.spawn(move || {
            j.run(None, |have, net, lanes| { c[0].store(have, SeqCst); c[1].store(net, SeqCst); c[2].store(lanes as u64, SeqCst) })
        })).collect();
        let (mut saved, mut eye) = (Instant::now(), None);
        while !runs.iter().all(|r| r.is_finished()) {
            if let Some(at) = play::wanted() {
                if eye != Some(at) {
                    eye = Some(at);
                    let first = plan.chunk(at);
                    for (k, j) in jobs.iter().enumerate() {
                        let next = plan.chunks[first.min(plan.chunks.len())..].iter().find(|c| c.track == k);
                        j.look_at(next.map_or(j.size, |c| c.from + if c.at < at { at - c.at } else { 0 }));
                    }
                }
                play::tell(at, reach(at)?);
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
    if let Some(at) = play::wanted() {
        play::tell(at, reach(at)?);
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
    let cover = cover.and_then(|u| picture(u)).filter(|b| b.starts_with(&[0xff, 0xd8])).unwrap_or_default();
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
    let r = Net::new(vec![], &[]).open(url, None, None).ok().filter(|r| r.res.status() == 200)?;
    let mut b = vec![];
    r.res.into_body().into_reader().take(4 << 20).read_to_end(&mut b).ok()?;
    Some(b)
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
    assert_eq!(why("ERROR: [twitter] 1: Error(s) while querying API: Not found"), "Error(s) while querying API: Not found");
}
