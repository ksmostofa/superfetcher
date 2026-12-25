//! Many sites answer only people who are logged in, and still show the same post to everybody in
//! the small player they make for other people's pages. When the front door is closed we look there.
use crate::{net::*, site};
use serde_json::{Value, json};
use std::{sync::Mutex, time::{Duration, Instant}};

/// The same thing somewhere else: how to ask yt-dlp for it.
pub struct Other {
    pub url: String,
    pub more: &'static [&'static str],
    title: Option<String>,
    by: Option<String>,
}

fn at(url: &str, home: &str) -> bool {
    let h = host(url).to_lowercase();
    h == home || h.ends_with(&format!(".{home}"))
}

/// Parts of the path: /r/pics/comments/abc -> r, pics, comments, abc
fn steps(url: &str) -> Vec<&str> {
    let rest = url.split_once("://").map_or(url, |x| x.1).split(['?', '#']).next().unwrap_or("");
    rest.split('/').skip(1).filter(|s| !s.is_empty()).collect()
}

/// What apps and short links hand out, facebook.com/share/r/abc or fb.watch/abc, only says where the post is.
pub fn real(url: &str) -> String {
    let points = (at(url, "facebook.com") || at(url, "instagram.com")) && steps(url).first() == Some(&"share") || ["fb.watch", "fb.me", "t.co", "lnkd.in"].iter().any(|h| at(url, h));
    if !points { return url.into() }
    // Looking and downloading want the same answer, and one question is enough.
    static KNOWN: Mutex<Vec<(String, String)>> = Mutex::new(vec![]);
    if let Some(k) = KNOWN.lock().ok().and_then(|k| k.iter().find(|k| k.0 == url).map(|k| k.1.clone())) { return k }
    // Facebook shows the way only to what looks like someone who tapped the link.
    let net = Net::new(vec![("Sec-Fetch-Mode".into(), "navigate".into())], &[url.into(), "https://www.facebook.com/".into(), "https://www.instagram.com/".into()]);
    const TAPS: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";
    let Some((to, _)) = net.small(url, Some(TAPS), 4 << 20, Duration::from_secs(20)).filter(|x| x.0 != url) else { return url.into() };
    let to = place(&to);
    if let Ok(mut k) = KNOWN.lock() {
        k.push((url.into(), to.clone()));
        if k.len() > 50 { k.remove(0); }
    }
    to
}

/// The address without the notes on who shared it. A page that asks to log in says where it would have gone on.
fn place(to: &str) -> String {
    let (path, query) = to.split_once('?').unwrap_or((to, ""));
    let all = || query.split('#').next().unwrap_or("").split('&').filter(|p| !p.is_empty());
    if (path.trim_end_matches('/').ends_with("/login") || path.contains("/login.php") || path.contains("/accounts/login"))
        && let Some(next) = all().find_map(|p| p.strip_prefix("next=")).map(percent_decode_plus)
    {
        return if next.starts_with("http") { place(&next) } else { join(to, &next) };
    }
    let kept: Vec<&str> = all().filter(|p| !["rdid", "share_url", "fs", "mibextid", "igsh", "_rdr", "_rdc"].contains(&p.split('=').next().unwrap_or(""))).collect();
    if kept.is_empty() { path.into() } else { format!("{path}?{}", kept.join("&")) }
}

/// YouTube's player for other pages, for when it takes this line for a robot.
pub fn tube(url: &str, said: &str) -> &'static [&'static str] {
    let robot = (at(url, "youtube.com") || at(url, "youtu.be")) && said.contains("not a bot");
    if robot { &["--extractor-args", "youtube:player_client=web_embedded"] } else { &[] }
}

/// Where else this may be, after yt-dlp said why it did not get it.
pub fn other(url: &str, said: &str) -> Option<Other> {
    let more = tube(url, said);
    (!more.is_empty()).then(|| Other { url: url.into(), more, title: None, by: None })
}

/// Sites that tell strangers nothing at their front door.
pub fn shut(url: &str) -> bool {
    at(url, "reddit.com")
}

/// Where to look at once, without asking the page itself.
pub fn first(url: &str) -> Option<Other> {
    if at(url, "vimeo.com") && !url.contains("player.vimeo.com") {
        return Some(Other { url: vimeo(url)?, more: &[], title: None, by: None });
    }
    if shut(url) {
        let p = reddit(url)?;
        if at(&p.link, "v.redd.it") {
            let url = format!("{}/DASHPlaylist.mpd", p.link.trim_end_matches('/'));
            return Some(Other { url, more: &["--use-extractors", "default"], title: p.title, by: p.by });
        }
        // A post that only points to another site, such as YouTube.
        if p.kind != "image" && p.kind != "gallery" && p.link.starts_with("http") && !at(&p.link, "reddit.com") {
            return Some(Other { url: p.link, more: &[], title: p.title, by: p.by });
        }
    }
    None
}

impl Other {
    /// It keeps the name of the post, and the address somebody asked for.
    pub fn sign(&self, info: &mut Value, url: &str) {
        for (k, v) in [("title", &self.title), ("uploader", &self.by)] {
            if let Some(v) = v { info[k] = v.as_str().into() }
        }
        if info["webpage_url"].is_string() { info["webpage_url"] = url.into() }
    }
}

/// vimeo.com/123 or vimeo.com/123/secret, also in channels and groups.
fn vimeo(url: &str) -> Option<String> {
    let s = steps(url);
    let n = s.iter().position(|x| x.len() > 3 && x.bytes().all(|b| b.is_ascii_digit()))?;
    let key = s.get(n + 1).filter(|k| k.len() >= 8 && k.bytes().all(|b| b.is_ascii_hexdigit()));
    Some(format!("https://player.vimeo.com/video/{}{}", s[n], key.map_or(String::new(), |k| format!("?h={k}"))))
}

#[derive(Clone)]
struct Post {
    link: String,
    kind: String,
    title: Option<String>,
    by: Option<String>,
    photos: Vec<String>,
}

const LIKE: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";

fn reddit(url: &str) -> Option<Post> {
    // Two may want it at the same time, for the video and for the photos. One asks, both get it.
    static LAST: Mutex<Option<(String, Instant, Option<Post>)>> = Mutex::new(None);
    let mut last = LAST.lock().ok()?;
    if let Some((_, _, p)) = last.as_ref().filter(|l| l.0 == url && l.1.elapsed() < Duration::from_secs(60)) { return p.clone() }
    // One lost request is no reason to say that nothing is there.
    let p = embed(url).or_else(|| embed(url));
    *last = Some((url.into(), Instant::now(), p.clone()));
    p
}

fn embed(url: &str) -> Option<Post> {
    let page = |u: &str| {
        let (at, b) = Net::new(vec![], &[]).small(u, Some(LIKE), 4 << 20, Duration::from_secs(25))?;
        Some((at, String::from_utf8_lossy(&b.unwrap_or_default()).into_owned()))
    };
    // What the phone app shares, /r/pics/s/abc, only says where the post is.
    let long = if steps(url).contains(&"s") { page(url)?.0 } else { url.to_string() };
    let s = steps(&long);
    let n = s.iter().position(|x| *x == "comments")?;
    let id = s.get(n + 1).filter(|i| i.bytes().all(|b| b.is_ascii_alphanumeric()))?;
    let front = if n >= 2 { format!("{}/{}", s[n - 2], s[n - 1]) } else { "r/all".into() };
    post(&page(&format!("https://embed.reddit.com/{front}/comments/{id}/x/"))?.1)
}

fn plain(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&#39;", "'").replace("&#x27;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// Reads the page of Reddit's own little player.
fn post(page: &str) -> Option<Post> {
    let data = page.split("<shreddit-screenview-data").nth(1)?.split_once("data=\"")?.1.split('"').next()?;
    let v: Value = serde_json::from_str(&plain(data)).ok()?;
    let v = &v["post"];
    let (link, kind) = (v["url"].as_str()?.to_string(), v["type"].as_str().unwrap_or("").to_string());
    let title = page.split("<h1").nth(1).and_then(|t| t.split_once('>')).and_then(|t| t.1.split('<').next()).map(|t| plain(t.trim())).filter(|t| !t.is_empty());
    let by = page.split("/user/").nth(1).and_then(|t| t.split(['/', '"', '?', '&']).next()).filter(|n| !n.is_empty() && n.len() < 30).map(String::from);
    let picture = |u: &str| [".jpg", ".jpeg", ".png", ".gif", ".webp"].iter().any(|e| u.split('?').next().unwrap_or("").to_lowercase().ends_with(e));
    let mut photos = vec![];
    if kind == "gallery" {
        // preview.redd.it/some-words-v0-ID.jpg?width=640 is a small one of i.redd.it/ID.jpg
        for p in page.split("https://preview.redd.it/").skip(1) {
            let name = p.split(['?', '"', '&', ' ']).next().unwrap_or("");
            let name = name.rsplit_once("-v0-").map_or(name, |x| x.1);
            let big = format!("https://i.redd.it/{name}");
            if picture(&big) && !name.contains('/') && !photos.contains(&big) { photos.push(big) }
        }
    } else if picture(&link) {
        photos.push(link.replacen("http://", "https://", 1));
    }
    Some(Post { link, kind, title, by, photos })
}

/// The value of an attribute in the inside of a tag.
fn attr(tag: &str, name: &str) -> Option<String> {
    let low = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(n) = low[from..].find(name).map(|n| n + from) {
        from = n + name.len();
        let rest = tag[from..].trim_start();
        if !low[..n].ends_with(|c: char| c.is_ascii_whitespace()) { continue }
        let Some(v) = rest.strip_prefix('=').map(str::trim_start) else { continue };
        return Some(plain(match v.chars().next()? {
            q @ ('"' | '\'') => v[1..].split(q).next()?,
            _ => v.split(|c: char| c.is_ascii_whitespace()).next()?,
        }));
    }
    None
}

/// The video a page names for other programs, such as the ones that show a preview of a link.
/// This works on sites nobody has written anything for.
fn named(page: &str, url: &str) -> Option<Value> {
    let tags = |kind: &'static str| page.split(kind).skip(1).map(|t| t.split('>').next().unwrap_or(""));
    let meta: Vec<(String, String)> = tags("<meta").filter_map(|t| Some((attr(t, "property").or_else(|| attr(t, "name"))?.to_lowercase(), attr(t, "content")?))).collect();
    let say = |k: &str| meta.iter().find(|m| m.0 == k && !m.1.trim().is_empty()).map(|m| m.1.trim().to_string());
    let kind = |u: &str| {
        let end = u.split(['?', '#']).next().unwrap_or("").rsplit_once('.').map_or(String::new(), |x| x.1.to_lowercase());
        ["mp4", "m4v", "webm", "mov", "m3u8"].iter().find(|k| **k == end).map(|k| k.to_string())
    };
    let film = |u: String| { let u = join(url, &u); u.starts_with("http").then(|| kind(&u).map(|k| (u, k))).flatten() };
    let card = ["og:video:secure_url", "og:video:url", "og:video", "twitter:player:stream"].iter().filter_map(|k| say(k)).find_map(film);
    // The note for search engines, and last a player on the page itself. One without buttons is only decoration.
    let note = || page.split("application/ld+json").skip(1).filter_map(|t| t.split_once('>')?.1.split("</script").next()).filter(|t| t.contains("VideoObject"))
        .find_map(|t| film(serde_json::from_str::<String>(&format!("\"{}\"", t.split("\"contentUrl\"").nth(1)?.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?.split('"').next()?)).ok()?));
    let player = || page.split("<video").skip(1).filter_map(|t| {
        let (tag, rest) = t.split_once('>')?;
        if !format!(" {} ", tag.to_ascii_lowercase()).contains(" controls") { return None }
        let inside = rest.split("</video").next()?;
        attr(tag, "src").or_else(|| inside.split("<source").nth(1).and_then(|s| attr(s.split('>').next()?, "src")))
    }).find_map(film);
    let (at, ext) = card.or_else(note).or_else(player)?;
    let title = say("og:title").or_else(|| Some(plain(page.split("<title").nth(1)?.split_once('>')?.1.split('<').next()?.trim())).filter(|t| !t.is_empty())).unwrap_or_else(|| host(url).into());
    let number = |k: &str| say(k).and_then(|n| n.parse::<u64>().ok());
    let stream = ext == "m3u8";
    Some(json!({"title": title, "uploader": say("og:site_name"), "webpage_url": url, "thumbnail": say("og:image").map(|i| join(url, &i)),
        "formats": [{"format_id": "page", "url": at, "ext": if stream { "mp4" } else { &ext }, "protocol": if stream { "m3u8_native" } else { "https" },
            "width": number("og:video:width"), "height": number("og:video:height"), "http_headers": {"Referer": url}}]}))
}

/// For a page yt-dlp does not know or could not read.
pub fn card(url: &str) -> Option<Value> {
    let (at, b) = Net::new(vec![], &[]).small(url, None, 4 << 20, Duration::from_secs(12))?;
    named(&String::from_utf8_lossy(&b?), &at)
}

/// The title of an ordinary web page, or None when the address leads to a file.
pub fn title(url: &str) -> Option<String> {
    let (at, b) = Net::new(vec![], &[]).small(url, None, 1 << 20, Duration::from_secs(6))?;
    heading(&String::from_utf8_lossy(&b?), &at)
}

fn heading(page: &str, at: &str) -> Option<String> {
    let start = page.trim_start_matches('\u{feff}').trim_start().chars().take(15).collect::<String>().to_ascii_lowercase();
    if !start.starts_with("<!doctype html") && !start.starts_with("<html") { return None }
    let low = page.to_ascii_lowercase();
    let from = low.find("<title").and_then(|n| Some(n + low[n..].find('>')? + 1));
    let said = from.and_then(|n| Some(plain(page[n..n + low[n..].find("</title")?].trim()))).filter(|t| !t.is_empty());
    Some(said.unwrap_or_else(|| host(at).into()))
}

/// Whether a post there could be read at all; if so, what is missing is really missing.
pub fn read(url: &str) -> bool {
    !at(url, "reddit.com") || reddit(url).is_some()
}

/// Sites whose photos `photos` finds.
pub fn knows(url: &str) -> bool {
    shut(url) || at(url, "instagram.com")
}

/// Photos of a post whose site turns gallery-dl away.
pub fn photos(url: &str) -> Vec<Value> {
    let ext = |u: &str| u.split('?').next().and_then(|u| u.rsplit_once('.')).map_or("jpg".into(), |x| x.1.to_lowercase());
    if at(url, "reddit.com") {
        let Some(p) = reddit(url) else { return vec![] };
        return p.photos.iter().map(|u| json!({"url": u, "ext": ext(u), "title": p.title, "by": p.by})).collect();
    }
    if at(url, "instagram.com") {
        // yt-dlp reads the post anyway, and names the picture of everything that is no video.
        let Ok((Some(info), _)) = site::ask(url, &["--ignore-no-formats-error"], &[], None) else { return vec![] };
        let one = [info.clone()];
        let all = info["entries"].as_array().map_or(&one[..], |v| &v[..]);
        return all.iter().filter(|e| e["formats"].as_array().is_none_or(|f| f.is_empty())).filter_map(|e| {
            let u = e["thumbnail"].as_str()?;
            Some(json!({"url": u, "ext": ext(u), "title": info["description"], "by": info["channel"]}))
        }).collect();
    }
    vec![]
}

#[cfg(test)]
#[test]
fn reads_posts() {
    assert_eq!(vimeo("https://vimeo.com/76979871").unwrap(), "https://player.vimeo.com/video/76979871");
    assert_eq!(vimeo("https://vimeo.com/channels/staffpicks/76979871?x=1").unwrap(), "https://player.vimeo.com/video/76979871");
    assert_eq!(vimeo("https://vimeo.com/76979871/abcdef0123").unwrap(), "https://player.vimeo.com/video/76979871?h=abcdef0123");
    assert!(vimeo("https://vimeo.com/about").is_none());
    let page = |kind: &str, url: &str, more: &str| format!("<a href=\"/user/ann/\">ann</a><h1 class=\"x\">Cats &amp; dogs </h1>{more}<shreddit-screenview-data data=\"{{&quot;post&quot;:{{&quot;url&quot;:&quot;{url}&quot;,&quot;type&quot;:&quot;{kind}&quot;}}}}\"></shreddit-screenview-data>");
    let p = post(&page("video", "https://v.redd.it/abc", "")).unwrap();
    assert_eq!((p.link.as_str(), p.title.as_deref(), p.by.as_deref(), p.photos.len()), ("https://v.redd.it/abc", Some("Cats & dogs"), Some("ann"), 0));
    assert_eq!(post(&page("image", "http://i.imgur.com/A.jpg", "")).unwrap().photos, ["https://i.imgur.com/A.jpg"]);
    let many = "<img src=\"https://preview.redd.it/my-cat-v0-one1.jpg?width=640&amp;s=1\"><img src=\"https://preview.redd.it/my-cat-v0-one1.jpg?width=320\"><img src=\"https://preview.redd.it/two2.png?width=640\">";
    assert_eq!(post(&page("gallery", "https://www.reddit.com/gallery/x", many)).unwrap().photos, ["https://i.redd.it/one1.jpg", "https://i.redd.it/two2.png"]);
    assert!(post("<html>blocked</html>").is_none());
    let at = |p: &str| named(p, "https://a.b/c/d").map(|v| v["formats"][0]["url"].as_str().unwrap().to_string());
    let v = named("<title>x</title><meta property=\"og:title\" content=\"A &amp; B\"><meta content='/v/1.mp4?k=1&amp;l=2' property='og:video' /><meta property=og:video:height content=720>", "https://a.b/c/d").unwrap();
    assert_eq!((v["title"].as_str(), v["formats"][0]["url"].as_str(), v["formats"][0]["height"].as_u64()), (Some("A & B"), Some("https://a.b/v/1.mp4?k=1&l=2"), Some(720)));
    assert_eq!(at(r#"<meta property="og:video" content="https://p.q/embed/1"><script type="application/ld+json">{"@type":"VideoObject","contentUrl":"https:\/\/a.b\/x.m3u8"}</script>"#).unwrap(), "https://a.b/x.m3u8");
    assert_eq!(at("<video class=v controls><source src=\"e.webm\"></video>").unwrap(), "https://a.b/c/e.webm");
    assert!(at("<video autoplay muted src=\"back.mp4\"></video><a href=\"x.mp4\">x</a><meta name=\"é\">").is_none());
    assert!(tube("https://youtu.be/x", "Sign in to confirm you’re not a bot").len() == 2 && tube("https://youtu.be/x", "Private video").is_empty());
}

#[cfg(test)]
#[test]
fn finds_the_real_place() {
    assert_eq!(place("https://www.facebook.com/reel/144/?fs=e&rdid=T&share_url=https%3A%2F%2Fwww.facebook.com%2Fshare%2Fr%2F1E%2F"), "https://www.facebook.com/reel/144/");
    assert_eq!(place("https://www.facebook.com/watch/?v=12&rdid=T"), "https://www.facebook.com/watch/?v=12");
    assert_eq!(place("https://www.facebook.com/login/?next=https%3A%2F%2Fwww.facebook.com%2Fann%2Fposts%2F1%2F%3Frdid%3DT"), "https://www.facebook.com/ann/posts/1/");
    assert_eq!(real("https://www.facebook.com/reel/144/"), "https://www.facebook.com/reel/144/");
}

#[cfg(test)]
#[test]
fn tells_pages_from_files() {
    assert_eq!(heading("\n<!DOCTYPE html><html><title lang=en>Cats &amp; dogs\n</title>", "https://a.b/c").as_deref(), Some("Cats & dogs"));
    assert_eq!(heading("<html><body>hi", "https://a.b/c").as_deref(), Some("a.b"));
    assert!(heading("PK\u{3}\u{4}<html>", "https://a.b/c").is_none() && heading("é", "x").is_none());
}
