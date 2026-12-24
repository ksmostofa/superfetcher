//! Saves a whole website, for reading it without the internet: every page below the first one,
//! and what the pages need to look right. Afterwards the links lead to the saved copies.
use crate::{Opts, deliver, fetch::{STOP, throttle}, net::*, ui::Ui, util::*};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashSet, VecDeque}, fs, io::Read, path::{Path, PathBuf}, thread, time::{Duration, Instant}};

/// At once. More would be rude to a small site.
const LANES: usize = 4;
const PAGES: usize = 5000;
const FILES: usize = 50_000;
/// Bigger things that a page links to stay where they are; the link still works online.
const BIG: u64 = 50 << 20;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Need {
    /// Somewhere to go.
    Page,
    /// Part of the page.
    Thing,
}

// Pages may be in any encoding. Every byte becomes one character here, and goes back unchanged.
fn wide(b: &[u8]) -> String { b.iter().map(|b| char::from(*b)).collect() }
fn narrow(s: &str) -> Vec<u8> { s.chars().map(|c| c as u8).collect() }

/// Calls `f` for every address in a style sheet and puts in what it answers.
fn styles(css: &str, f: &mut dyn FnMut(Need, &str) -> Option<String>) -> String {
    let (mut out, mut rest) = (String::with_capacity(css.len()), css);
    loop {
        let (a, b) = (rest.find("url("), rest.find("@import"));
        // @import "x.css" has no url(
        let import = b.filter(|b| a.is_none_or(|a| *b < a)).and_then(|b| {
            let t = &rest[b + 7..];
            let q = t.len() - t.trim_start().len();
            t[q..].starts_with(['"', '\'']).then_some(b + 7 + q)
        });
        let Some(at) = import.or(a.map(|a| a + 4)) else { break };
        let skip = rest[at..].len() - rest[at..].trim_start().len();
        let from = at + skip;
        let quote = rest[from..].chars().next().filter(|q| *q == '"' || *q == '\'');
        let begin = from + quote.map_or(0, |_| 1);
        let Some(end) = rest[begin..].find(quote.unwrap_or(')')).map(|e| begin + e) else { break };
        let link = rest[begin..end].trim();
        out.push_str(&rest[..begin]);
        out.push_str(&f(Need::Thing, link).unwrap_or_else(|| link.into()));
        rest = &rest[end..];
    }
    out + rest
}

/// The same for a page. The page's own <base> is given to `base` and taken out.
fn page(html: &str, base: &mut dyn FnMut(&str), f: &mut dyn FnMut(Need, &str) -> Option<String>) -> String {
    let (mut out, mut at) = (String::with_capacity(html.len()), 0);
    let low = html.to_ascii_lowercase();
    while let Some(open) = html[at..].find('<').map(|n| n + at) {
        out.push_str(&html[at..open]);
        if html[open..].starts_with("<!--") {
            let end = html[open..].find("-->").map_or(html.len(), |e| open + e + 3);
            out.push_str(&html[open..end]);
            at = end;
            continue;
        }
        let name: String = low[open + 1..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        // The tag ends at the first > that is not inside quotes.
        let (mut end, mut quote) = (html.len(), None);
        for (n, c) in html[open..].char_indices() {
            match (quote, c) {
                (None, '>') => { end = open + n + 1; break }
                (None, '"' | '\'') => quote = Some(c),
                (Some(q), c) if c == q => quote = None,
                _ => {}
            }
        }
        if name.is_empty() {
            // </a>, <!doctype>, or a lonely <
            out.push('<');
            at = open + 1;
            continue;
        }
        let tag = &html[open..end];
        if name == "base" {
            if let Some((_, v)) = values(tag).into_iter().find(|v| v.0 == "href") { base(&tag[v]) }
        } else {
            out.push_str(&one(&name, tag, f));
        }
        at = end;
        if name == "script" || name == "style" {
            let close = low[at..].find(&format!("</{name}")).map_or(html.len(), |e| at + e);
            if name == "style" { out.push_str(&styles(&html[at..close], f)) } else { out.push_str(&html[at..close]) }
            at = close;
        }
    }
    out + &html[at..]
}

/// (name, where its value is) of everything inside a tag.
fn values(tag: &str) -> Vec<(String, std::ops::Range<usize>)> {
    let (b, mut at, mut out) = (tag.as_bytes(), 1, vec![]);
    while at < b.len() && b[at].is_ascii_alphanumeric() { at += 1 }
    while at < b.len() {
        while at < b.len() && (b[at].is_ascii_whitespace() || b[at] == b'/') { at += 1 }
        let from = at;
        while at < b.len() && !b[at].is_ascii_whitespace() && !b"=>/".contains(&b[at]) { at += 1 }
        let name = tag.get(from..at).unwrap_or("").to_ascii_lowercase();
        while at < b.len() && b[at].is_ascii_whitespace() { at += 1 }
        if at < b.len() && b[at] == b'=' {
            at += 1;
            while at < b.len() && b[at].is_ascii_whitespace() { at += 1 }
            let quote = b.get(at).copied().filter(|q| b"\"'".contains(q));
            at += quote.map_or(0, |_| 1);
            let from = at;
            while at < b.len() && quote.map_or(!b[at].is_ascii_whitespace() && b[at] != b'>', |q| b[at] != q) { at += 1 }
            out.push((name, from..at));
            at += quote.map_or(0, |_| 1);
        } else if from == at {
            at += 1;
        }
    }
    out
}

fn one(name: &str, tag: &str, f: &mut dyn FnMut(Need, &str) -> Option<String>) -> String {
    let all = values(tag);
    let is = |k: &str| all.iter().find(|v| v.0 == k).map_or(String::new(), |v| tag[v.1.clone()].to_ascii_lowercase());
    let rel = is("rel");
    let (mut out, mut at) = (String::new(), 0);
    for (key, r) in &all {
        let old = &tag[r.clone()];
        let new = match (name, key.as_str()) {
            ("a" | "area", "href") | ("iframe" | "frame", "src") => f(Need::Page, old),
            ("link", "href") if ["stylesheet", "icon", "manifest", "preload"].iter().any(|k| rel.contains(k)) => f(Need::Thing, old),
            ("img" | "script" | "source" | "video" | "audio" | "track" | "embed" | "input", "src" | "poster" | "data-src") | ("object", "data") | ("image" | "use", "href" | "xlink:href") => f(Need::Thing, old),
            ("img" | "source", "srcset" | "data-srcset") => Some(old.split(", ").map(|p| {
                let (u, size) = p.trim().split_once(char::is_whitespace).unwrap_or((p.trim(), ""));
                let u = f(Need::Thing, u).unwrap_or_else(|| u.into());
                if size.is_empty() { u } else { format!("{u} {size}") }
            }).collect::<Vec<_>>().join(", ")),
            (_, "style") if old.contains("url(") => Some(styles(old, f)),
            // A checksum of a file that we change would keep it from loading.
            (_, "integrity") => Some(String::new()),
            _ => None,
        };
        if let Some(n) = new {
            out.push_str(&tag[at..r.start]);
            out.push_str(&n);
            at = r.end;
        }
    }
    out + &tag[at..]
}

/// The full address of a link on a page, without what comes after #. None: not something to fetch.
fn whole(base: &str, link: &str) -> Option<(String, String)> {
    let link = String::from_utf8_lossy(&narrow(link)).trim().replace("&amp;", "&").replace("&#38;", "&");
    let (link, mark) = link.split_once('#').map_or((link.as_str(), String::new()), |(l, m)| (l, format!("#{m}")));
    let scheme = link.split(['/', '?']).next().unwrap_or("").split_once(':').map(|x| x.0.to_ascii_lowercase());
    if link.is_empty() || scheme.is_some_and(|s| s != "http" && s != "https") { return None }
    let url = join(base, link);
    let url: String = url.bytes().map(|b| if b.is_ascii_graphic() && !b"\"<>\\^`{|}".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect();
    let url = if url.splitn(4, '/').count() < 4 { url + "/" } else { url };
    Some((url, mark))
}

fn bare(h: &str) -> String {
    h.to_lowercase().trim_start_matches("www.").to_string()
}

/// Where a file of the site goes. `html`: what came was a page.
fn place(url: &str, home: &str, html: bool) -> PathBuf {
    let rest = url.split_once("://").map_or(url, |x| x.1);
    let (path, ask) = rest.split_once('/').map_or(("", ""), |x| x.1.split_once('?').unwrap_or((x.1, "")));
    let mut to = PathBuf::new();
    if bare(host(url)) != bare(home) { to.push("_other"); to.push(clean_name(&host(url).replace(':', "-"))); }
    let mut parts: Vec<String> = path.split('/').filter(|p| !p.is_empty() && *p != "." && *p != "..").map(|p| clean_name(&percent_decode(p).replace(['/', '\\'], "-")).chars().take(100).collect()).collect();
    let mut last = if path.is_empty() || path.ends_with('/') { "index.html".into() } else { parts.pop().unwrap_or("index.html".into()) };
    if !ask.is_empty() {
        let mut id = Sha::new();
        id.update(ask.as_bytes());
        let (stem, ext) = last.rsplit_once('.').map_or((last.as_str(), String::new()), |(s, e)| (s, format!(".{e}")));
        last = format!("{stem}-{}{ext}", &id.hex()[..8]);
    }
    let low = last.to_lowercase();
    if html && !low.ends_with(".html") && !low.ends_with(".htm") && !low.ends_with(".xhtml") { last += ".html" }
    parts.iter().for_each(|p| to.push(p));
    to.push(last);
    to
}

/// From one saved file to another, as a page writes it.
fn way(from: &str, to: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (from.split('/').collect(), to.split('/').collect());
    let same = a[..a.len() - 1].iter().zip(&b[..b.len() - 1]).take_while(|(x, y)| x == y).count();
    let steps = std::iter::repeat_n("..".to_string(), a.len() - 1 - same).chain(b[same..].iter().map(|p| {
        p.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
    }));
    steps.collect::<Vec<_>>().join("/")
}

/// What robots.txt asks everybody to leave alone.
fn robots(text: &str) -> Vec<String> {
    let (mut ours, mut naming, mut out) = (false, false, vec![]);
    for l in text.lines().map(|l| l.split('#').next().unwrap_or("").trim()) {
        let Some((k, v)) = l.split_once(':').map(|(k, v)| (k.trim().to_lowercase(), v.trim())) else { continue };
        match k.as_str() {
            "user-agent" => { ours = v == "*" || naming && ours; naming = true }
            "disallow" => { naming = false; if ours && !v.is_empty() { out.push(v.split(['*', '$']).next().unwrap_or("").to_string()) } }
            _ => naming = false,
        }
    }
    out.retain(|p| !p.is_empty());
    out
}

#[derive(Clone, Debug)]
struct Job { url: String, need: Need }

enum Got {
    /// Where it was in the end, its kind (h, c, f), and all of it.
    Is(String, char, Vec<u8>),
    Not(String),
    Later(String),
}

fn load(net: &Net, j: &Job, first: bool) -> Got {
    let r = match net.open(&j.url, None, None) { Ok(r) => r, Err(e) => return Got::Later(e) };
    let code = r.res.status().as_u16();
    if code == 429 || code >= 500 { return Got::Later(format!("The server answered {code}")) }
    if code != 200 { return Got::Not(format!("The server answered {code}")) }
    let kind = header(&r.res, "content-type").unwrap_or("").to_lowercase();
    let kind = if kind.starts_with("text/html") || kind.starts_with("application/xhtml") { 'h' } else if kind.starts_with("text/css") { 'c' } else { 'f' };
    if first && kind != 'h' { return Got::Not("This is a file, not a website".into()) }
    if header(&r.res, "content-length").and_then(|n| n.parse::<u64>().ok()).is_some_and(|n| n > BIG) { return Got::Not("Too big".into()) }
    let (url, mut b, mut buf, mut body) = (r.url, vec![], vec![0; 64 << 10], r.res.into_body().into_reader());
    loop {
        match body.read(&mut buf) {
            Ok(0) => return Got::Is(url, kind, b),
            Ok(n) => { throttle(n); b.extend_from_slice(&buf[..n]) }
            Err(e) => return Got::Later(e.to_string()),
        }
        if STOP.load(std::sync::atomic::Ordering::SeqCst) { return Got::Later(String::new()) }
        if b.len() as u64 > BIG { return Got::Not("Too big".into()) }
    }
}

pub fn get(net: &Net, start: &str, o: &Opts, dir: &Path) -> Res<()> {
    let stopped = || STOP.load(std::sync::atomic::Ordering::SeqCst);
    let Some((start, _)) = whole(start, start).filter(|s| s.0.starts_with("http")) else { return fail(USAGE, "This needs the address of a website") };
    let shop = deliver::workshop(dir, &format!("site {start}"))?;
    let hold = deliver::hold(&shop)?;
    let notes = shop.join("state.json");
    let name = clean_name(&host(&start).replace(':', "-"));
    let mut ui = Ui::new(&name, o.json, o.quiet);
    ui.rename(&name);
    ui.event(json!({"event": "start", "url": start, "name": name}));
    // address -> (saved as, kind). An empty name: not saved.
    let old: Value = fs::read(&notes).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut done: BTreeMap<String, (String, char)> = old["done"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), (v[0].as_str()?.into(), v[1].as_str()?.chars().next()?)))).collect();
    let mut todo: VecDeque<Job> = old["todo"].as_array().into_iter().flatten().filter_map(|v| Some(Job { url: v[0].as_str()?.into(), need: if v[1] == true { Need::Page } else { Need::Thing } })).collect();
    let mut top = old["top"].as_str().unwrap_or("").to_string();
    let site = shop.join("site");
    fs::create_dir_all(&site)?;
    let save = |done: &BTreeMap<String, (String, char)>, todo: &mut dyn Iterator<Item = &Job>, top: &str| {
        let v = json!({"top": top, "done": done.iter().map(|(k, v)| (k.clone(), json!([v.0, v.1.to_string()]))).collect::<serde_json::Map<_, _>>(), "todo": todo.map(|j| json!([j.url, j.need == Need::Page])).collect::<Vec<_>>()});
        let new = notes.with_extension("new");
        if fs::write(&new, v.to_string()).is_ok() { let _ = fs::rename(&new, &notes); }
    };
    if done.is_empty() || top.is_empty() { (done, todo) = (BTreeMap::new(), [Job { url: start.clone(), need: Need::Page }].into()); top.clear() }
    let origin = start.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
    let shut = robots(&net.small(&format!("{origin}/robots.txt"), None, 1 << 20, Duration::from_secs(10)).and_then(|r| r.1).map_or(String::new(), |b| String::from_utf8_lossy(&b).into_owned()));
    let mut known: HashSet<String> = done.keys().cloned().chain(todo.iter().map(|j| j.url.clone())).collect();
    let mut used: HashSet<String> = done.values().map(|v| v.0.to_lowercase()).collect();
    let (mut bytes, mut tries, mut missing, mut saved) = (0u64, BTreeMap::<String, u32>::new(), 0, Instant::now());
    while !todo.is_empty() {
        let row: Vec<Job> = todo.drain(..todo.len().min(LANES)).collect();
        let first = done.is_empty();
        let got: Vec<Got> = thread::scope(|s| {
            let all: Vec<_> = row.iter().map(|j| s.spawn(move || load(net, j, first))).collect();
            while !all.iter().all(|t| t.is_finished()) {
                ui.progress(bytes, bytes, None, row.len());
                thread::sleep(Duration::from_millis(20));
            }
            all.into_iter().map(|t| t.join().unwrap_or(Got::Not("Something went wrong".into()))).collect()
        });
        if stopped() {
            save(&done, &mut row.iter().chain(&todo), &top);
            ui.say("Paused. Run it again to continue.");
            return fail(PAUSED, "Paused");
        }
        for (j, g) in row.into_iter().zip(got) {
            let (at, kind, b) = match g {
                Got::Is(at, kind, b) => (at, kind, b),
                Got::Later(why) => {
                    let n = tries.entry(j.url.clone()).or_default();
                    *n += 1;
                    if *n < 5 {
                        thread::sleep(Duration::from_millis(200 << *n));
                        todo.push_back(j);
                    } else if done.is_empty() {
                        drop(hold);
                        let _ = fs::remove_dir_all(&shop);
                        return fail(NETWORK, why);
                    } else {
                        // The line is gone rather than this one page: keep the place.
                        if !why.starts_with("The server") && tries.values().filter(|n| **n >= 5).count() > 3 {
                            save(&done, &mut std::iter::once(&j).chain(&todo), &top);
                            return fail(NETWORK, why);
                        }
                        missing += 1;
                        done.insert(j.url, (String::new(), 'f'));
                    }
                    continue;
                }
                Got::Not(why) if done.is_empty() => {
                    drop(hold);
                    let _ = fs::remove_dir_all(&shop);
                    return fail(if why.ends_with("404") { NOT_FOUND } else { USAGE }, why);
                }
                Got::Not(why) => {
                    if why != "Too big" { missing += 1 }
                    done.insert(j.url, (String::new(), 'f'));
                    continue;
                }
            };
            if top.is_empty() {
                // All of the site from its front page; from anywhere else, what lies below.
                let path = at.splitn(4, '/').nth(3).unwrap_or("").split('?').next().unwrap_or("");
                top = format!("{}/{}", bare(host(&at)), path.rsplit_once('/').map_or(String::new(), |x| x.0.to_string() + "/"));
            }
            let inside = |u: &str| {
                let rest = u.split_once("://").map_or(u, |x| x.1);
                let path = rest.find('/').map_or("/", |n| &rest[n..]);
                format!("{}{}", bare(host(u)), path).starts_with(&top) && !shut.iter().any(|p| path.starts_with(p.as_str()))
            };
            // It may have led out of the site.
            if j.need == Need::Page && !inside(&at) && !first {
                done.insert(j.url, (String::new(), 'f'));
                continue;
            }
            bytes += b.len() as u64;
            // Two addresses may lead to one page.
            if at != j.url && let Some(there) = done.get(&at).cloned() {
                done.insert(j.url, there);
                continue;
            }
            let mut to = place(&at, host(&start), kind == 'h').to_string_lossy().replace('\\', "/");
            let mut n = 1;
            while used.contains(&to.to_lowercase()) || site.join(&to).is_dir() {
                let (stem, ext) = to.rsplit_once('.').filter(|x| !x.1.contains('/')).map_or((to.as_str(), String::new()), |(s, e)| (s, format!(".{e}")));
                to = format!("{}-{n}{ext}", stem.strip_suffix(&format!("-{}", n - 1)).filter(|_| n > 1).unwrap_or(stem));
                n += 1;
            }
            let file = site.join(&to);
            // A file may already be where this one needs a folder.
            if fs::create_dir_all(file.parent().unwrap_or(&site)).is_err() {
                to = format!("_more/{}", to.replace('/', "-"));
                fs::create_dir_all(site.join("_more"))?;
            }
            fs::write(site.join(&to), &b)?;
            used.insert(to.to_lowercase());
            let mut base = at.clone();
            let (mut pages, mut links) = (vec![], vec![]);
            if kind != 'f' {
                let text = wide(&b);
                let mut see = |need: Need, l: &str| { links.push((need, l.to_string())); None };
                if kind == 'h' { page(&text, &mut |b| pages.push(b.to_string()), &mut see); } else { styles(&text, &mut see); }
            }
            if let Some((b, _)) = pages.first().and_then(|b| whole(&at, b)) { base = b }
            let count = done.values().filter(|d| d.1 == 'h').count() + todo.iter().filter(|j| j.need == Need::Page).count();
            let mut more = 0;
            for (need, l) in links {
                let Some((u, _)) = whole(&base, &l) else { continue };
                let h = host(&u).split(':').next().unwrap_or("");
                // Pages on the web have no business with this computer or its neighbours.
                let near = host(&u) != host(&start) && (h == "localhost" || h.starts_with('[') || h.bytes().all(|b| b.is_ascii_digit() || b == b'.'));
                if near || known.contains(&u) || known.len() >= FILES || need == Need::Page && (!inside(&u) || count + more >= PAGES) { continue }
                known.insert(u.clone());
                if need == Need::Page { more += 1; todo.push_back(Job { url: u, need }) } else { todo.push_front(Job { url: u, need }) }
            }
            if at != j.url { known.insert(at.clone()); done.insert(at, (to.clone(), kind)); }
            done.insert(j.url, (to, kind));
        }
        if saved.elapsed() > Duration::from_secs(2) {
            save(&done, &mut todo.iter(), &top);
            saved = Instant::now();
        }
        ui.event(json!({"event": "stage", "stage": format!("{} pages, {} to go", done.values().filter(|d| d.1 == 'h').count(), todo.len())}));
    }
    // Now it is known what each address became, so the links can lead there. Made again from the
    // untouched copy each time, so that being stopped here does no harm.
    let made = shop.join(&name);
    let _ = fs::remove_dir_all(&made);
    let mut seen = HashSet::new();
    for (url, (to, kind)) in done.iter().filter(|d| !d.1.0.is_empty()) {
        if !seen.insert(to) { continue }
        let file = made.join(to);
        fs::create_dir_all(file.parent().unwrap_or(&made))?;
        if *kind == 'f' { fs::rename(site.join(to), &file).or_else(|_| fs::copy(site.join(to), &file).map(|_| ()))?; continue }
        let text = wide(&fs::read(site.join(to))?);
        let own = std::cell::RefCell::new(url.clone());
        let mut lead = |_: Need, l: &str| {
            let (u, mark) = whole(&own.borrow(), l)?;
            Some(match done.get(&u) {
                Some((there, _)) if there == to && !mark.is_empty() => mark,
                Some((there, _)) if !there.is_empty() => way(to, there) + &mark,
                // Not here: then where it really is.
                _ => (u + &mark).replace('&', "&amp;"),
            }.bytes().map(char::from).collect())
        };
        let mut base = |b: &str| if let Some((b, _)) = whole(url, b) { *own.borrow_mut() = b };
        fs::write(&file, narrow(&if *kind == 'h' { page(&text, &mut base, &mut lead) } else { styles(&text, &mut lead) }))?;
    }
    let front = done.get(&start).map(|d| d.0.clone()).unwrap_or_default();
    if front != "index.html" && !made.join("index.html").exists() {
        fs::write(made.join("index.html"), format!("<!doctype html><meta http-equiv=refresh content=\"0;url={0}\"><a href=\"{0}\">{1}</a>", way("index.html", &front), name))?;
    }
    if missing > 0 {
        let note = format!("{missing} of {} could not be downloaded", known.len());
        ui.say(&note);
        ui.event(json!({"event": "note", "note": note}));
    }
    drop(hold);
    deliver::hand_over(&mut ui, o, &start, &shop, &made, dir, None, bytes)
}

#[cfg(test)]
#[test]
fn links_are_led() {
    let mut seen = vec![];
    let html = "<!doctype html><a href='/x?a=1&amp;b=2#c'>x</a><img alt=\"a > b\" srcset=\"s.png 1x, l.png 2x\" src=s.png><script>\"<a href='no'>\"</script><style>b{background:url( 'i.png' )}</style><!-- <a href=no> --><p style=\"background:url(j.png)\">\u{e9} < 3</p>";
    let out = page(html, &mut |_| (), &mut |n, l| { seen.push((n, l.to_string())); (l == "s.png").then(|| "S".into()) });
    assert_eq!(out, html.replace("s.png", "S"));
    assert_eq!(seen.iter().map(|s| s.1.as_str()).collect::<Vec<_>>(), ["/x?a=1&amp;b=2#c", "s.png", "l.png", "s.png", "i.png", "j.png"]);
    assert_eq!(whole("https://a.b/c/d", "/x?a=1&amp;b=2#c"), Some(("https://a.b/x?a=1&b=2".into(), "#c".into())));
    assert_eq!(whole("https://a.b", "https://a.b").unwrap().0, "https://a.b/");
    assert!(whole("https://a.b/", "mailto:x@y.z").is_none() && whole("https://a.b/", "#top").is_none() && whole("https://a.b/", "javascript:void(0)").is_none());
    let p = |u: &str, h: bool| place(u, "a.b", h).to_string_lossy().replace('\\', "/");
    assert_eq!((p("https://a.b/", true), p("https://www.a.b/c/d", true), p("https://a.b/c/../../../e.png", false), p("https://z.z/i.css", false)), ("index.html".into(), "c/d.html".into(), "c/e.png".into(), "_other/z.z/i.css".into()));
    assert!(!p("https://a.b/%2e%2e/%2e%2e%2fx", false).split('/').any(|s| s == ".."));
    assert_eq!((way("a/b/c.html", "a/d e.html"), way("index.html", "x/y.html"), way("a.html", "a.html")), ("../d%20e.html".into(), "x/y.html".into(), "a.html".into()));
    assert_eq!(robots("User-agent: Bad\nDisallow: /\n\nUser-agent: *\nDisallow: /private\nDisallow:\nAllow: /x"), ["/private"]);
    assert_eq!(styles("@import \"a.css\"; b{c:url(d.png)}", &mut |_, l| Some(l.to_uppercase())), "@import \"A.CSS\"; b{c:url(D.PNG)}");
}
