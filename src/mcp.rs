//! `superfetcher mcp`: gives AI agents everything the app does, through the Model Context Protocol.
use serde_json::{Value, json};
use std::{
    io::{BufRead, Write, stdin},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
};

fn tools() -> Value {
    let tool = |name: &str, title: &str, about: &str, need: &[&str], props: Value, (reads, breaks): (bool, bool)| json!({
        "name": name, "title": title, "description": about,
        "inputSchema": {"type": "object", "required": need, "properties": props},
        "annotations": {"readOnlyHint": reads, "destructiveHint": breaks, "openWorldHint": true}});
    let text = |d: &str| json!({"type": "string", "description": d});
    let yes = |d: &str| json!({"type": "boolean", "description": d});
    json!([
        tool("download", "Download a file", "Download a URL to disk quickly and safely, and wait for it. Resumes interrupted downloads, verifies published checksums, \
            and reuses identical or older files already on this computer. Returns the path, size, SHA-256 and how it was verified. \
            Use this instead of curl or wget for files. Also takes pages with a video, magnet links and FTP. Calling it again with the same arguments resumes.",
            &["url"], json!({
                "url": text("The address"),
                "output": text("Exact absolute path to save to. An existing file is replaced only on success."),
                "directory": text("Absolute folder to save into when output is not given."),
                "sha256": text("Required checksum, if you know it."),
                "audio": yes("Only the sound of a video."),
                "quality": {"type": "integer", "description": "At most this many lines of picture, such as 1080."},
                "only": text("Which files of a torrent or ZIP: numbers like 1,3-5 or a pattern like *.pdf. Of a ZIP, only those parts are downloaded"),
                "unpack": yes("Unpack the archive when it is here."),
                "subs": yes("Put a video's subtitles in it."),
                "limit": text("Most to use per second, like 500K or 2M"),
                "proxy": text("http://, socks4:// or socks5:// address to go through")}), (false, true)),
        tool("look", "See what a page has", "What there is to download at a page of YouTube, X, Instagram, TikTok, Facebook, Pinterest, LinkedIn, Reddit and some thousand other sites: title, sizes of the video with their bytes, sound, photos in full size. Then use add or download with quality, audio or photos.",
            &["url"], json!({"url": text("The page"), "login": text("Use the person's login from this browser (firefox, chrome, brave, edge, chromium, vivaldi, safari). Only if they said so.")}), (true, false)),
        tool("add", "Add to the list", "Put links in the Superfetcher app's list and return at once. They download in the background, a few at a time, and the person can see them.",
            &["urls"], json!({"urls": {"type": "array", "items": {"type": "string"}}, "audio": yes("Only the sound of videos."), "quality": {"type": "integer", "description": "At most this many lines of picture, such as 720."}, "photos": yes("The photos of a post, all of them, not a video."), "cover": yes("Only the cover picture of a video."), "login": text("Use the person's login from this browser, such as firefox. Only if they said so."), "site": yes("Save the whole website for reading offline: every page below the url, with pictures and styles."), "grab": yes("The urls are pages: add every file they link to."), "only": text("With grab: just names that fit, like *.pdf or *.zip,*.7z")}), (false, false)),
        tool("play", "Play while downloading", "Play a film or song on this computer while it is still downloading: a link, a magnet link, a page with a video, or something in the list. Opens the person's player (mpv, VLC...) unless address is true; then it returns an address any player can open.",
            &["what"], json!({"what": text("A URL, or an id from list"), "file": {"type": "integer", "description": "Which file of a torrent, from torrent_files. Left out: the main one."}, "audio": yes("Only the sound of a video."), "address": yes("Do not open a player, just return the address.")}), (false, false)),
        tool("follow", "Follow a feed or page", "Watch an RSS or Atom feed (podcasts, torrents, video channels) or a web page, and download whatever appears on it from now on, while the app is open. Without url, shows what is followed.",
            &[], json!({"url": text("The feed or page"), "only": text("Just names that fit, like *1080p* or *.pdf"), "audio": yes("Only the sound of videos."), "stop": yes("Stop following it.")}), (false, false)),
        tool("rule", "Rules for a site", "Its own settings for one site (example.com, with all below it) or for names (*.iso): dir, at-once (1-10), limit (like 2M), connections (1-64), quality (like 720), login (a browser; only if the person said so), hours (23:00-07:30, or sat,sun 01:00-06:00). Value default removes one, off as the key removes the rule. Without arguments, shows all rules.",
            &[], json!({"site": text("The site or pattern"), "key": text("What to set, or off"), "value": text("What it should be")}), (false, false)),
        tool("stats", "How much so far", "How many downloads the app has finished, how many bytes, how many of them did not have to be fetched, and since when.", &[], json!({}), (true, false)),
        tool("list", "Show the list", "Everything in the app's list with its id, state, progress and path, messages that came in, and whoever nearby is asking to send something.", &[], json!({}), (true, false)),
        tool("control", "Pause, resume, move or remove", "Change downloads in the list. First, last, up and down move ones that have not begun, and need ids. Pausing a finished torrent ends sharing it. Removing takes them off the list; finished files stay on disk. Clear removes all finished ones.",
            &["action"], json!({"action": {"type": "string", "enum": ["pause", "resume", "first", "last", "up", "down", "remove", "open", "folder", "clear"]}, "ids": {"type": "array", "items": {"type": "integer"}, "description": "Ids from list. Leave out for all of them."}}), (false, true)),
        tool("torrent_files", "Choose files of a torrent or ZIP", "Lists the files of a torrent or ZIP in the list, or gets only some. Of a ZIP, only those parts are downloaded.", &["id"], json!({"id": {"type": "integer"}, "only": text("Numbers to get, like 1,3-5")}), (false, false)),
        tool("settings", "Read or change settings", "Without arguments, shows the app's settings. With key and value, changes one. Keys: dir, at-once (1-10), limit (500K, 2M, off), quality (1080 or best), subs, night (on, off, or hours like 23:00-07:30, or with days like mon-fri 23:00-07:30: start new downloads only then), sort (a folder for each kind of file), unpack (archives), nearby, phone, aria2 (its RPC, for programs made for aria2) (on or off), after (nothing, sleep or off, once everything is done), clipboard (on or off: download links to files as the person copies them), tray (on or off: the icon near the clock), share (keep sharing torrents afterwards: off, always, 2 for twice their size, or 24h), name.",
            &[], json!({"key": text("Which setting"), "value": text("What it should be")}), (false, false)),
        tool("nearby", "Devices nearby", "Phones and computers on this network that can receive files, with Superfetcher, LocalSend or Quick Share open.", &[], json!({}), (true, false)),
        tool("send", "Send to a device nearby", "Send files, folders or text to a phone or computer on this network. The person there has to accept. Only send what the user asked to send.",
            &["to"], json!({"to": text("Its name, part of it, or its address"), "paths": {"type": "array", "items": {"type": "string"}, "description": "Absolute paths of files and folders"}, "text": text("A message instead of files, or with them"), "pin": text("If the device asks for one")}), (false, false)),
        tool("link", "Make a link", "Make a link to files on this computer that anyone can open in any browser, anywhere, with nothing installed. It works while the app is open; remove it from the list to end it. Whoever has the link has the files, so only share what the user asked to share.",
            &[], json!({"paths": {"type": "array", "items": {"type": "string"}, "description": "Absolute paths of files and folders"}, "text": text("A message instead of files")}), (false, false)),
        tool("race", "Race the downloaders", "Race every downloader installed on this computer on the person's own network, with the same real files, and get each one's seconds. Takes a few minutes and downloads some hundred MB, so ask first.", &[], json!({}), (true, false)),
        tool("answer", "Accept or decline", "Answer the device nearby that wants to send something (see asks in list). Ask the user first unless they already said so.",
            &["accept"], json!({"accept": yes("true to take it"), "always": yes("Also take everything from this device from now on")}), (false, false)),
    ])
}

/// Every tool is one of our own commands, so agents and people get the same thing.
fn command(tool: &str, a: &Value) -> Result<Vec<String>, String> {
    let s = |k: &str| match &a[k] { Value::String(s) => Some(s.clone()), Value::Number(n) => Some(n.to_string()), _ => None };
    let list = |k: &str| a[k].as_array().into_iter().flatten().map(|v| v.as_str().map_or_else(|| v.to_string(), String::from)).collect::<Vec<_>>();
    let need = |k: &str| s(k).ok_or(format!("{k} is required"));
    let mut c: Vec<String> = vec!["--json".into()];
    let flags = |c: &mut Vec<String>, all: &[(&str, &str)]| all.iter().for_each(|(k, f)| if let Some(v) = s(k) { c.extend([f.to_string(), v]) } else if a[*k] == true { c.push(f.to_string()) });
    match tool {
        "download" => {
            c.push("--child".into());
            flags(&mut c, &[("output", "-o"), ("directory", "-d"), ("sha256", "--sha256"), ("audio", "--audio"), ("quality", "--quality"), ("only", "--only"), ("unpack", "--unpack"), ("subs", "--subs"), ("limit", "--limit"), ("proxy", "--proxy")]);
            c.extend(["--".into(), need("url")?]);
            return Ok(c);
        }
        "look" => { flags(&mut c, &[("login", "--login")]); c.push("--".into()); c.push(need("url")?) }
        "add" => { flags(&mut c, &[("audio", "--audio"), ("quality", "--quality"), ("photos", "--photos"), ("cover", "--cover"), ("login", "--login"), ("site", "--site"), ("grab", "--grab"), ("only", "--only")]); c.push("--".into()); c.extend(list("urls")) }
        "follow" => { flags(&mut c, &[("only", "--only"), ("audio", "--audio"), ("stop", "--stop")]); c.push("--".into()); c.extend(s("url")) }
        "play" => { flags(&mut c, &[("audio", "--audio"), ("address", "--address")]); c.push("--".into()); c.push(need("what")?); c.extend(s("file")) }
        "rule" => { if let Some(w) = s("site") { c.extend(["--".into(), w, need("key")?]); c.extend(s("value")) } }
        "stats" | "list" | "nearby" => {}
        "race" => c.push("--quick".into()),
        "control" => {
            let (act, ids) = (need("action")?, list("ids"));
            if !["pause", "resume", "first", "last", "up", "down", "remove", "open", "folder", "clear"].contains(&act.as_str()) { return Err(format!("Unknown action {act}")) }
            if act != "clear" { c.extend(if ids.is_empty() { vec!["all".into()] } else { ids }) }
            c.insert(0, act);
            return Ok(c);
        }
        "torrent_files" => { c.push(need("id")?); c.extend(s("only")); c.insert(0, "files".into()); return Ok(c) }
        "settings" => { if let Some(k) = s("key") { c.extend(["--".into(), k, need("value")?]) } c.insert(0, "set".into()); return Ok(c) }
        "send" => { c.extend(["--to".into(), need("to")?]); flags(&mut c, &[("text", "--text"), ("pin", "--pin")]); c.push("--".into()); c.extend(list("paths")) }
        "link" => { flags(&mut c, &[("text", "--text")]); c.push("--".into()); c.extend(list("paths")) }
        "answer" => { c.push(if a["accept"].as_bool().ok_or("accept is required")? { "yes" } else { "no" }.into()); flags(&mut c, &[("always", "--always")]) }
        _ => return Err(format!("Unknown tool: {tool}")),
    }
    c.insert(0, tool.into());
    Ok(c)
}

fn call(tool: &str, a: &Value) -> Result<Value, String> {
    let mut c = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    // The pipe closes if we die, and a download then pauses and saves its place.
    let mut child = c.args(command(tool, a)?).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let hold = child.stdin.take();
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    drop(hold);
    let said = String::from_utf8_lossy(&out.stdout);
    let mut all: Vec<Value> = said.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    if tool == "nearby" && out.status.success() {
        return Ok(json!({"devices": all}));
    }
    match all.pop() {
        Some(v) if v["event"] == "error" => Err(v["message"].as_str().unwrap_or("failed").into()),
        Some(v) if out.status.success() => Ok(v),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
    }
}

pub fn run() {
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let mut jobs = vec![];
    for line in stdin().lock().lines().map_while(Result::ok) {
        let Ok(q) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = q.get("id").cloned() else { continue }; // a notification
        let out = out.clone();
        // One thread per request, so a long download does not block the next.
        jobs.push(thread::spawn(move || {
            let r = match q["method"].as_str().unwrap_or("") {
                "initialize" => Ok(json!({
                    "protocolVersion": q["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "superfetcher", "version": env!("CARGO_PKG_VERSION")}})),
                "ping" => Ok(json!({})),
                "tools/list" => Ok(json!({"tools": tools()})),
                "tools/call" => Ok(match call(q["params"]["name"].as_str().unwrap_or(""), &q["params"]["arguments"]) {
                    Ok(v) => json!({"content": [{"type": "text", "text": v.to_string()}], "structuredContent": v}),
                    Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
                }),
                m => Err(json!({"code": -32601, "message": format!("Unknown method: {m}")})),
            };
            let mut v = json!({"jsonrpc": "2.0", "id": id});
            match r {
                Ok(r) => v["result"] = r,
                Err(e) => v["error"] = e,
            }
            let mut o = out.lock().unwrap();
            let _ = writeln!(o, "{v}").and_then(|_| o.flush());
        }));
    }
    jobs.into_iter().for_each(|j| drop(j.join()));
}
