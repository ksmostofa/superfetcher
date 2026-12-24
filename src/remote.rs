//! The app from the command line: `superfetcher list`, `add`, `pause`, `set` and so on.
//! The agent server (mcp.rs) runs these same commands, so whatever people can do, agents can.
use crate::{app, ui::{size, span}, util::*};
use serde_json::{Value, json};

pub const JOBS: [&str; 21] = ["rule", "first", "last", "up", "down", "stats", "add", "look", "play", "follow", "link", "list", "pause", "resume", "remove", "open", "folder", "clear", "set", "answer", "files"];
const HELP: &str = "\
These work on the list in the app. It starts in the background if it is not open.

  superfetcher look URL            what a page has: a video in which sizes, sound, photos
                                   (--login firefox: with your login from that browser)
  superfetcher add URL...          put links in the list (--audio: only the sound;
                                   --quality 720; --photos: all photos of a post; --cover;
                                   --site: the whole website, for reading offline;
                                   --grab: all files the page links to, --only '*.pdf',
                                   which also works for what is in a ZIP)
  superfetcher play URL|ID [N]     watch or listen while it downloads, in mpv, VLC or such
                                   (N: which file of a torrent; --address: only print
                                   the address, for any player)
  superfetcher list                what is in it, and who wants to send you something
  superfetcher pause ID...         or resume, remove, open, folder. \"all\" works too
  superfetcher first ID...         move what is waiting: first, last, up or down
  superfetcher files ID [1,3-5]    the files of a torrent or ZIP, or get only some
  superfetcher link FILE...        a link to files that opens in any browser, anywhere,
                                   while the app is open (--text TEXT: a message)
  superfetcher follow URL          a feed (podcast, torrents, channel) or a page: get what
                                   is new on it from now on (--only '*1080p*', --audio,
                                   --stop). Without URL: what is followed
  superfetcher rule SITE KEY VALUE its own dir, at-once, limit, connections, quality,
                                   login or hours, for a site or names like '*.iso'
                                   (VALUE default: as the rest; rule SITE off: no rule).
                                   Without SITE: all rules
  superfetcher clear               take finished downloads off the list; files stay
  superfetcher stats               how much you have downloaded so far
  superfetcher set                 show the settings
  superfetcher set KEY VALUE       change one: dir, at-once, limit, quality, subs,
                                   night, sort, unpack, after, nearby, phone, name,
                                   clipboard (take links to files as you copy them),
                                   tray (the icon near the clock),
                                   share (torrents afterwards: off, always, 2 for twice
                                   their size, or 24h; pause ID stops one),
                                   night takes hours and days too, like 'mon-fri 23:00-07:30';
                                   aria2 (lets AriaNg and buttons made for aria2 in)
  superfetcher answer yes|no       to someone nearby (--always: also from now on)

      --json                       one JSON object on stdout";

fn call(method: &str, path: &str, body: Value) -> Res<Value> {
    match app::ask(method, path, &body, false) {
        Some(Ok(v)) => Ok(v),
        Some(Err(msg)) => fail(USAGE, if msg.is_empty() { "The app does not know that".into() } else { msg }),
        None => fail(NETWORK, "The app did not start"),
    }
}

fn on(v: &str) -> Res<bool> {
    match v { "on" | "yes" | "true" | "1" => Ok(true), "off" | "no" | "false" | "0" => Ok(false), _ => fail(USAGE, "Say on or off") }
}

fn line(i: &Value) -> String {
    let n = |k: &str| i[k].as_u64().unwrap_or(0);
    let more = match i["state"].as_str().unwrap_or("") {
        "active" if n("total") > 0 => format!("{}% of {}, {}/s{}", n("done") * 100 / n("total"), size(n("total")), size(n("bytes_per_second")),
            i["seconds_left"].as_u64().map_or(String::new(), |s| format!(", {} left", span(s as f64)))),
        "active" if i["link"].is_string() => format!("downloaded {} times, {}", n("times"), i["link"].as_str().unwrap_or("")),
        "failed" => i["error"].as_str().unwrap_or("").into(),
        "done" if i["text"].is_string() => "text".into(),
        "done" if i["giving"] == true => format!("{}, sharing, gave {}", size(n("size")), size(n("gave"))),
        "done" => size(n("size")),
        _ => String::new(),
    };
    format!("{:>4}  {:<8} {}{}", i["id"], i["state"].as_str().unwrap_or(""), i["name"].as_str().unwrap_or(""), if more.is_empty() { more } else { format!("  ({more})") })
}

/// How far this computer's clock is from the world's, in minutes, the way browsers say it.
fn zone() -> Option<i64> {
    let o = std::process::Command::new("date").arg("+%z").output().ok()?;
    let z = String::from_utf8(o.stdout).ok()?.trim().parse::<i64>().ok()?;
    Some(-(z / 100 * 60 + z % 100))
}

/// "67" as "sat,sun"
fn names(days: &str) -> String {
    ["mon", "tue", "wed", "thu", "fri", "sat", "sun"].into_iter().zip('1'..).filter(|d| days.contains(d.1)).map(|d| d.0).collect::<Vec<_>>().join(",")
}

pub fn cli(job: &str, args: &[String]) -> Res<()> {
    let (mut address, mut stop, mut what, mut json, mut audio, mut always, mut plain, mut text, mut grab, mut only) = (false, false, vec![], false, false, false, false, None, false, None::<&String>);
    let (mut quality, mut login, mut photos, mut cover, mut site) = (None, None, false, false, false);
    let mut args = args.iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            _ if plain => what.push(a.as_str()),
            "--" => plain = true,
            "--json" => json = true,
            "--audio" => audio = true,
            "--grab" => grab = true,
            "--site" => site = true,
            "--photos" => photos = true,
            "--cover" => cover = true,
            "--quality" => quality = Some(args.next().and_then(|q| q.trim_end_matches('p').parse::<u64>().ok()).ok_or(Fail { code: USAGE, msg: "A quality looks like 1080 or 720".into() })?),
            "--login" => login = Some(args.next().map(|l| l.to_lowercase()).filter(|l| crate::site::BROWSERS.iter().any(|b| b.0 == l)).ok_or(Fail { code: USAGE, msg: format!("--login needs a browser: {}", crate::site::BROWSERS.map(|b| b.0).join(", ")) })?),
            "--stop" => stop = true,
            "--address" => address = true,
            "--only" => only = Some(args.next().ok_or(Fail { code: USAGE, msg: "--only needs a value".into() })?),
            "--text" => text = Some(args.next().ok_or(Fail { code: USAGE, msg: "--text needs a value".into() })?),
            "--always" => always = true,
            "-h" | "--help" => { println!("{HELP}"); return Ok(()) }
            f if f.starts_with('-') => return fail(USAGE, format!("Unknown option {f}. Try superfetcher {job} --help")),
            w => what.push(w),
        }
    }
    let say = |v: Value, text: String| if json { println!("{v}") } else if !text.is_empty() { println!("{text}") };
    let whole = |u: &str| if u.contains(':') || !u.contains('.') || u.starts_with('-') { u.to_string() } else { format!("https://{u}") };
    let look = |u: &str| -> Res<Value> {
        let mut v = call("POST", "/api/look", json!({"url": whole(u), "login": login}))?;
        v.as_object_mut().map(|o| o.remove("thumb"));
        match v["error"].as_str() {
            Some(e) if v["logins"].as_array().is_some_and(|l| !l.is_empty()) => fail(NETWORK, format!("{e}. With your own login it may work: --login {}", v["logins"][0].as_str().unwrap_or(""))),
            Some(e) => fail(NETWORK, e),
            None => Ok(v),
        }
    };
    match job {
        "look" => {
            let Some(u) = what.first() else { return fail(USAGE, HELP) };
            let v = look(u)?;
            if v["known"] != true {
                say(v, "No video or photos here that it knows of. superfetcher add gets the address itself".into());
                return Ok(());
            }
            let n = |k: &Value| k.as_u64().filter(|n| *n > 0).map_or(String::new(), |n| format!("  {}", size(n)));
            let mut text = vec![[v["title"].as_str(), v["by"].as_str()].into_iter().flatten().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", by ")];
            if let Some(l) = v["list"].as_u64() { text.push(format!("  {l} videos")) }
            text.extend(v["picks"].as_array().into_iter().flatten().map(|p| if p["q"] == 0 { format!("  video{}", n(&p["size"])) } else { format!("  --quality {}{}", p["q"], n(&p["size"])) }));
            if !v["sound"].is_null() { text.push(format!("  --audio{}", n(&v["sound"]))) }
            if let Some(p) = v["photos"].as_array().filter(|p| !p.is_empty()) { text.push(format!("  --photos  {}", p.len())) }
            if v["cover"].is_object() { text.push("  --cover".into()) }
            say(v, text.join("\n"));
        }
        "add" => {
            if what.is_empty() { return fail(USAGE, HELP) }
            if photos || cover {
                let mut items = vec![];
                for u in &what {
                    let v = look(u)?;
                    let had = items.len();
                    if photos { items.extend(v["photos"].as_array().cloned().unwrap_or_default()) }
                    if cover && v["cover"].is_object() { items.push(v["cover"].clone()) }
                    if items.len() == had { return fail(NOT_FOUND, format!("There are no such pictures at {u}")) }
                }
                items.iter_mut().for_each(|i| i["out"] = i["name"].clone());
                let v = call("POST", "/api/add", json!({"items": items}))?;
                say(v.clone(), format!("Added {}", v["added"]));
                return Ok(());
            }
            let found: Vec<String> = if grab {
                let net = crate::net::Net::new(vec![], &[]);
                what.iter().map(|u| crate::extras::grab(&net, &if u.contains("://") { u.to_string() } else { format!("https://{u}") }, only.map(|o| o.as_str()))).collect::<Res<Vec<_>>>()?.concat()
            } else {
                what.iter().flat_map(|u| crate::batch(u)).collect()
            };
            let items: Vec<Value> = found.iter().map(|u| json!({"url": whole(u), "audio": audio, "quality": quality, "login": login, "site": site, "only": only.filter(|_| !grab)})).collect();
            let v = call("POST", "/api/add", json!({"items": items}))?;
            if v["added"] == 0 { return fail(USAGE, "That is not a link the app can take") }
            say(v.clone(), format!("Added {}", v["added"]));
        }
        "play" => {
            let Some(w) = what.first() else { return fail(USAGE, HELP) };
            let id = match w.parse::<u64>() {
                Ok(n) => n,
                Err(_) => {
                    let u = if w.contains(':') { w.to_string() } else { format!("https://{w}") };
                    let v = call("POST", "/api/add", json!({"items": [{"url": u, "audio": audio, "quality": quality, "login": login}]}))?;
                    v["id"].as_u64().ok_or(Fail { code: USAGE, msg: "That is not a link the app can take".into() })?
                }
            };
            let file = what.get(1).map(|n| n.parse::<u64>().map_err(|_| Fail { code: USAGE, msg: "Give the number of a file, from superfetcher files".into() })).transpose()?;
            // What it is may show only after a moment, such as for a video page or a magnet link.
            let begun = std::time::Instant::now();
            let v = loop {
                match call("POST", "/api/play", json!({"id": id, "file": file, "outside": !address})) {
                    Err(f) if f.msg.starts_with("There is nothing") && begun.elapsed().as_secs() < 15 => std::thread::sleep(std::time::Duration::from_millis(300)),
                    r => break r?,
                }
            };
            let text = if address { v["address"].as_str().unwrap_or("").into() } else { format!("Playing {} in {}", v["name"].as_str().unwrap_or(""), v["player"].as_str().unwrap_or("")) };
            say(v.clone(), text);
        }
        "follow" => {
            for u in &what {
                let u = if u.contains("://") { u.to_string() } else { format!("https://{u}") };
                let v = call("POST", "/api/follow", json!({"url": u, "only": only, "audio": audio, "on": !stop}))?;
                if !stop && !json { println!("Following. {} there now; new ones will be downloaded while the app is open", v["there"]) }
            }
            let v = call("GET", "/api/state", Value::Null)?;
            let all = v["settings"]["follow"].as_array().cloned().unwrap_or_default();
            let text: Vec<String> = all.iter().map(|f| format!("{}{}{}", f["url"].as_str().unwrap_or(""), f["only"].as_str().map_or(String::new(), |o| format!("  ({o})")), f["error"].as_str().map_or(String::new(), |e| format!("  {e}")))).collect();
            say(json!({"follow": all}), if !what.is_empty() { String::new() } else if text.is_empty() { "Nothing is followed".into() } else { text.join("\n") });
        }
        "rule" => {
            let given = |from: usize| what[from..].join(" ");
            let body = match what.len() {
                0 => None,
                2 if what[1] == "off" => Some(json!({"at": what[0]})),
                n if n > 2 => {
                    let v = given(2);
                    let v = if what[1] == "dir" && v != "default" && !v.starts_with('~') { std::path::absolute(&v)?.to_string_lossy().into_owned() } else { v };
                    Some(json!({"at": what[0], "key": what[1], "value": v, "zone": (what[1] == "hours").then(zone).flatten()}))
                }
                _ => return fail(USAGE, format!("Say what goes for {}: one of {}, and its value", what[0], crate::rules::KEYS.join(", "))),
            };
            if let Some(b) = body { call("POST", "/api/rule", b)?; }
            let v = call("GET", "/api/state", Value::Null)?;
            let all = v["settings"]["rules"].as_array().cloned().unwrap_or_default();
            let text: Vec<String> = all.iter().map(|r| {
                let has = crate::rules::KEYS.iter().filter(|k| !r[**k].is_null()).map(|k| match *k {
                    "limit" => format!("limit {}/s", size(r[*k].as_u64().unwrap_or(0))),
                    "hours" => format!("hours {}{}", r["days"].as_str().map_or(String::new(), |d| names(d) + " "), r[*k].as_str().unwrap_or("")),
                    k => format!("{k} {}", r[k].as_str().map_or(r[k].to_string(), String::from)),
                });
                format!("{}  {}", r["at"].as_str().unwrap_or(""), has.collect::<Vec<_>>().join(", "))
            }).collect();
            say(json!({"rules": all}), if text.is_empty() { "There are no rules".into() } else { text.join("\n") });
        }
        "link" => {
            if what.is_empty() && text.is_none() { return fail(USAGE, HELP) }
            let paths: Vec<_> = what.iter().map(|p| std::fs::canonicalize(p).map_err(|_| Fail { code: NOT_FOUND, msg: format!("There is no {p}") })).collect::<Res<_>>()?;
            let v = call("POST", "/api/send", json!({"to": "link", "paths": paths, "text": text}))?;
            say(v.clone(), v["link"].as_str().unwrap_or("").into());
        }
        "stats" => {
            let s = call("GET", "/api/state", Value::Null)?["settings"]["sum"].take();
            let n = |k: &str| s[k].as_u64().unwrap_or(0);
            let days = app::now().saturating_sub(n("since")) / 86400 + 1;
            let text = format!("{} download{}, {} in {days} {}{}", n("files"), if n("files") == 1 { "" } else { "s" }, size(n("bytes")), if days == 1 { "day" } else { "days" },
                if n("saved") > 0 { format!(", {} of it was here already", size(n("saved"))) } else { String::new() });
            say(s, text);
        }
        "list" => {
            let v = call("GET", "/api/state", Value::Null)?;
            let ask = &v["nearby"]["ask"];
            let mut text: Vec<String> = v["items"].as_array().into_iter().flatten().map(line).collect();
            if ask.is_object() {
                text.push(format!("{} wants to send you {}, {}. Take it with: superfetcher answer yes", ask["from"].as_str().unwrap_or(""), ask["what"].as_str().unwrap_or(""), size(ask["size"].as_u64().unwrap_or(0))));
            }
            say(json!({"items": v["items"], "asks": ask, "asleep": v["asleep"]}), if text.is_empty() { "Nothing in the list".into() } else { text.join("\n") });
        }
        "pause" | "resume" | "remove" | "open" | "folder" | "first" | "last" | "up" | "down" => {
            let v = call("GET", "/api/state", Value::Null)?;
            let all: Vec<u64> = v["items"].as_array().into_iter().flatten().filter_map(|i| i["id"].as_u64()).collect();
            let ids: Vec<u64> = if what == ["all"] && ["pause", "resume", "remove"].contains(&job) {
                let fits = |i: &&Value| match job { "pause" => ["active", "waiting"].contains(&i["state"].as_str().unwrap_or("")), "resume" => ["paused", "failed"].contains(&i["state"].as_str().unwrap_or("")), _ => true };
                v["items"].as_array().into_iter().flatten().filter(fits).filter_map(|i| i["id"].as_u64()).collect()
            } else {
                what.iter().map(|w| w.parse().ok().filter(|id| all.contains(id)).ok_or(Fail { code: NOT_FOUND, msg: format!("There is no {w} in the list. See: superfetcher list") })).collect::<Res<_>>()?
            };
            if ids.is_empty() && what != ["all"] { return fail(USAGE, "Say which, with its number from superfetcher list") }
            // Several that go first, or down, keep their order.
            let turned: Vec<u64> = if ["first", "down"].contains(&job) { ids.iter().rev().copied().collect() } else { ids.clone() };
            for id in &turned {
                call("POST", "/api/act", json!({"id": id, "action": job}))?;
            }
            say(json!({"action": job, "ids": ids}), String::new());
        }
        "files" => {
            let id = what.first().and_then(|w| w.parse::<u64>().ok()).ok_or(Fail { code: USAGE, msg: "Say which, with its number from superfetcher list".into() })?;
            if let Some(w) = what.get(1) {
                let files: Vec<Vec<u64>> = w.split(',').map(|n| {
                    let (a, b) = n.trim().split_once('-').unwrap_or((n.trim(), n.trim()));
                    match (a.parse::<u64>(), b.parse::<u64>()) { (Ok(a), Ok(b)) if b < 1_000_000 => Ok((a..=b).collect()), _ => fail(USAGE, "Give numbers, like 1,3-5") }
                }).collect::<Res<_>>()?;
                let files = files.concat();
                return call("POST", "/api/only", json!({"id": id, "files": files})).map(|v| say(v, String::new()));
            }
            let v = call("GET", "/api/state", Value::Null)?;
            let Some(i) = v["items"].as_array().into_iter().flatten().find(|i| i["id"] == id) else { return fail(NOT_FOUND, format!("There is no {id} in the list")) };
            let mut i = i.clone();
            if crate::inside::could(&i) { i["files"] = call("POST", "/api/inside", json!({"id": id}))?["files"].take() }
            let text: Vec<String> = i["files"].as_array().into_iter().flatten().enumerate().map(|(n, f)| format!("{:>4}  {}  ({})", n + 1, f["name"].as_str().unwrap_or(""), size(f["size"].as_u64().unwrap_or(0)))).collect();
            say(json!({"files": i["files"], "only": i["only"]}), text.join("\n"));
        }
        "clear" => say(call("POST", "/api/act", json!({"action": "clear"}))?, String::new()),
        "answer" => {
            let yes = on(what.first().copied().unwrap_or(""))?;
            let v = call("GET", "/api/state", Value::Null)?;
            let ask = &v["nearby"]["ask"];
            if !ask.is_object() { return fail(NOT_FOUND, "Nobody is asking") }
            call("POST", "/api/answer", json!({"id": ask["id"], "yes": yes, "always": always}))?;
            say(json!({"answered": yes, "from": ask["from"], "what": ask["what"]}), String::new());
        }
        _ => {
            if let Some(k) = what.first() {
                let Some(v) = what.get(1) else { return fail(USAGE, format!("Say what {k} should be")) };
                let number = |v: &str| v.parse::<u64>().map_err(|_| Fail { code: USAGE, msg: format!("{k} needs a number") });
                match *k {
                    "nearby" | "phone" | "aria2" | "clipboard" | "tray" => call("POST", &format!("/api/{k}"), json!({"on": on(v)?}))?,
                    "night" => {
                        let zone = zone();
                        // "mon-fri 23:00-07:30", or either half of it
                        let v: &str = v;
                        let (d, h) = match v.trim().rsplit_once(' ') { Some((d, h)) => (Some(d), Some(h)), None if app::hours(v).is_some() => (None, Some(v)), None if app::days(v).is_some() => (Some(v), None), None => (None, None) };
                        let mut b = match (d.map(app::days), h.map(app::hours)) {
                            (None, None) => json!({"night": on(v)?}),
                            (Some(None), _) | (_, Some(None)) => return fail(USAGE, "Say on, off, or like 23:00-07:30, or mon-fri 23:00-07:30"),
                            (d, _) => json!({"night": true, "days": d.flatten(), "hours": h}),
                        };
                        if let Some(z) = zone { b["zone"] = z.into() }
                        call("POST", "/api/settings", b)?
                    }
                    "subs" | "sort" | "unpack" => call("POST", "/api/settings", json!({*k: on(v)?}))?,
                    "share" => call("POST", "/api/settings", json!({"share": if *v == "off" || crate::give::rule(v).is_some() { v } else { return fail(USAGE, "share is off, always, how many times the size, like 2, or how long, like 24h") }}))?,
                    "after" => call("POST", "/api/settings", json!({"after": match *v { "nothing" | "stay" => "", "sleep" | "off" => v, _ => return fail(USAGE, "after is nothing, sleep or off") }}))?,
                    "at-once" => call("POST", "/api/settings", json!({"at_once": Some(number(v)?).filter(|n| (1..=10).contains(n)).ok_or(Fail { code: USAGE, msg: "at-once goes from 1 to 10".into() })?}))?,
                    "quality" => call("POST", "/api/settings", json!({"quality": if *v == "best" { 0 } else { number(v.trim_end_matches('p'))? }}))?,
                    "limit" => call("POST", "/api/settings", json!({"limit": if *v == "off" { 0 } else { crate::speed(v).ok_or(Fail { code: USAGE, msg: "limit is a speed like 500K or 2M, or off".into() })? }}))?,
                    "dir" => call("POST", "/api/settings", json!({"dir": if v.starts_with('~') { v.to_string() } else { std::path::absolute(v)?.to_string_lossy().into_owned() }}))?,
                    "name" => call("POST", "/api/settings", json!({"name": v}))?,
                    _ => return fail(USAGE, format!("There is no setting {k}. There is: dir, at-once, limit, quality, subs, night, sort, unpack, after, nearby, phone, aria2, clipboard, tray, share, name")),
                };
            }
            let v = call("GET", "/api/state", Value::Null)?;
            let s = &v["settings"];
            // As it can be typed back in
            let on = s["days"].as_str().unwrap_or("");
            let when = if (1..7).contains(&on.len()) { format!("{} {}", names(on), s["hours"].as_str().unwrap_or("")) } else { s["hours"].as_str().unwrap_or("").into() };
            let all = json!({"dir": s["dir"], "at-once": s["at_once"], "limit": s["limit"], "quality": s["quality"], "subs": s["subs"], "night": if s["night"] == true { json!(when) } else { json!(false) }, "sort": s["sort"], "unpack": s["unpack"], "after": if s["after"] == "" { json!("nothing") } else { s["after"].clone() }, "nearby": v["nearby"]["on"], "phone": v["door"], "aria2": s["aria2"].as_str().map(|k| format!("http://127.0.0.1:{}/jsonrpc with the secret {k}", crate::aria::port())), "clipboard": s["clipboard"], "tray": s["tray"], "share": s["share"], "name": v["nearby"]["name"]});
            let show = |k: &str| match (k, &all[k]) {
                ("limit", v) if v == 0 => "off".into(),
                ("limit", v) => format!("{}/s", size(v.as_u64().unwrap_or(0))),
                ("quality", v) if v == 0 => "best".into(),
                (_, Value::Bool(b)) => if *b { "on".into() } else { "off".to_string() },
                (_, Value::Null) => "off".into(),
                (_, Value::String(s)) => s.clone(),
                (_, v) => v.to_string(),
            };
            let keys = ["dir", "at-once", "limit", "quality", "subs", "night", "sort", "unpack", "after", "nearby", "phone", "aria2", "clipboard", "tray", "share", "name"];
            say(all.clone(), keys.iter().filter(|k| what.first().is_none_or(|w| w == *k)).map(|k| format!("{k:<9} {}", show(k))).collect::<Vec<_>>().join("\n"));
        }
    }
    Ok(())
}
