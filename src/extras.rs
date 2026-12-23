//! Small helpers around a download: every link on a page, a folder for each kind of file,
//! unpacking, and what the computer does when everything is through.
use crate::{net::Net, util::*};
use std::{fs, io::Read, path::{Path, PathBuf}, process::{Command, Stdio}, sync::Mutex};

/// Does `name` fit `*.pdf` or `report-?.zip`? Several patterns are separated by commas.
pub fn like(name: &str, patterns: &str) -> bool {
    fn one(n: &[u8], p: &[u8]) -> bool {
        match (p.first(), n.first()) {
            (None, x) => x.is_none(),
            (Some(b'*'), _) => (0..=n.len()).any(|i| one(&n[i..], &p[1..])),
            (Some(b'?'), Some(_)) => one(&n[1..], &p[1..]),
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b) && one(&n[1..], &p[1..]),
            _ => false,
        }
    }
    // Many stars in a row take forever and mean nothing more.
    patterns.split(',').map(str::trim).filter(|p| !p.is_empty() && p.matches('*').count() < 6).any(|p| one(name.as_bytes(), p.as_bytes()))
}

fn ending(name: &str) -> String {
    name.rsplit_once('.').filter(|(s, _)| !s.is_empty()).map_or(String::new(), |x| x.1.to_lowercase())
}

const KINDS: [(&str, &str); 6] = [
    ("Videos", "mp4 mkv webm mov avi m4v mpg mpeg wmv flv ts m2ts 3gp ogv"),
    ("Music", "mp3 m4a flac ogg opus wav aac wma aiff mka"),
    ("Pictures", "jpg jpeg png gif webp avif heic svg tif tiff bmp psd raw"),
    ("Documents", "pdf epub doc docx odt xls xlsx ods ppt pptx odp txt md csv mobi azw3 djvu rtf"),
    ("Archives", "zip 7z rar tar gz tgz xz txz zst bz2 lz4 br"),
    ("Programs", "exe msi msix dmg pkg deb rpm apk appimage flatpak snap iso img jar whl run"),
];

/// The folder for this kind of file, or none.
pub fn kind(name: &str) -> Option<&'static str> {
    let e = ending(name);
    KINDS.iter().find(|k| k.1.split(' ').any(|x| x == e)).map(|k| k.0)
}

/// Every link on a page whose file name fits. With no pattern: everything that is a known kind of file.
pub fn grab(net: &Net, page: &str, only: Option<&str>) -> Res<Vec<String>> {
    let fits: Vec<String> = offered(net, page, only)?.into_iter().map(|x| x.1).collect();
    if fits.is_empty() { fail(NOT_FOUND, "No files like that are linked on this page") } else { Ok(fits) }
}

/// What a page or a feed offers now, as (name, link).
pub fn offered(net: &Net, page: &str, only: Option<&str>) -> Res<Vec<(String, String)>> {
    let o = net.open(page, None, None).or_else(|e| fail(NETWORK, e))?;
    if !o.res.status().is_success() {
        return fail(NOT_FOUND, format!("The server answered {}", o.res.status().as_u16()));
    }
    let (base, mut b) = (o.url.clone(), vec![]);
    o.res.into_body().into_reader().take(16 << 20).read_to_end(&mut b)?;
    let text = String::from_utf8_lossy(&b);
    if let Some(all) = feed(&text, &base) {
        return Ok(all.into_iter().filter(|(n, u)| only.is_none_or(|p| like(n, p) || like(&crate::net::url_name(u), p))).collect());
    }
    let all = links(&text, &base);
    let name = |u: &str| percent_decode(u.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or(""));
    Ok(all.into_iter().map(|u| (name(&u), u)).filter(|(n, _)| only.map_or_else(|| kind(n).is_some(), |p| like(n, p))).collect())
}

/// The entries of an RSS or Atom feed (podcasts, torrents, video channels), or none if this is no feed.
fn feed(xml: &str, base: &str) -> Option<Vec<(String, String)>> {
    let head: String = xml.chars().take(2000).collect::<String>().to_ascii_lowercase();
    if !["<rss", "<feed", "<rdf:rdf"].iter().any(|t| head.contains(t)) { return None }
    let plain = |s: &str| s.trim().trim_start_matches("<![CDATA[").trim_end_matches("]]>").trim().replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&apos;", "'").replace("&amp;", "&");
    // The text of <tag ...>text</tag>, and the value of a word inside <tag word="...">.
    let inside = |e: &str, tag: &str| { let i = e.find(&format!("<{tag}"))?; let r = &e[i..]; let a = r.find('>')?; Some(plain(&r[a + 1..a + 1 + r[a + 1..].find("</")?])) };
    let word = |tag: &str, w: &str| { let i = tag.find(&format!(" {w}="))? + w.len() + 2; let q = tag[i..].chars().next().filter(|q| "\"'".contains(*q))?; Some(plain(tag[i + 1..].split(q).next()?)) };
    let start = if xml.contains("<item") { "<item" } else { "<entry" };
    Some(xml.split(start).skip(1).filter_map(|e| {
        let tags = |t: &str| e.match_indices(&format!("<{t}")).filter_map(|(i, _)| e[i..].find('>').map(|n| &e[i..i + n])).collect::<Vec<_>>();
        let (links, files) = (tags("link"), tags("enclosure"));
        let url = files.iter().find_map(|t| word(t, "url"))
            .or_else(|| links.iter().find(|t| word(t, "rel").as_deref() == Some("enclosure")).and_then(|t| word(t, "href")))
            .or_else(|| inside(e, "link").filter(|l| !l.is_empty() && !l.contains('<')))
            .or_else(|| links.iter().find_map(|t| word(t, "href")))?;
        let url = if crate::torrent::is_magnet(&url) { url } else { crate::net::join(base, &url) };
        Some((inside(e, "title").unwrap_or_default(), url))
    }).collect())
}

fn links(html: &str, base: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    // In ASCII lower case every byte keeps its place.
    let low = html.to_ascii_lowercase();
    for word in ["href", "src"] {
        for (i, _) in low.match_indices(word) {
            let rest = html[i + word.len()..].trim_start();
            let Some(rest) = rest.strip_prefix('=').map(str::trim_start) else { continue };
            let link = match rest.chars().next() {
                Some(q @ ('"' | '\'')) => rest[1..].split(q).next().unwrap_or(""),
                _ => rest.split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or(""),
            }.trim().replace("&amp;", "&");
            if link.is_empty() || link.starts_with('#') || link.contains(':') && !link.starts_with("http://") && !link.starts_with("https://") {
                continue;
            }
            let url = crate::net::join(base, &link);
            let url = url.split('#').next().unwrap_or("").to_string();
            if !out.contains(&url) {
                out.push(url);
            }
        }
    }
    out
}

/// Where the last finished download is.
pub static LAST: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Unpacks next to the archive, in a folder of its own. None if it is no archive.
pub fn unpack(file: &Path) -> Res<Option<PathBuf>> {
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let low = name.to_lowercase();
    let Some(end) = [".tar.gz", ".tar.xz", ".tar.zst", ".tar.bz2", ".tgz", ".txz", ".tar", ".zip", ".7z", ".rar"].into_iter().find(|e| low.ends_with(e)) else { return Ok(None) };
    let dir = file.parent().unwrap_or(Path::new("."));
    let work = dir.join(format!(".{}.unpacking", &name[..name.len() - end.len()]));
    fs::create_dir_all(&work)?;
    let (f, w) = (file.as_os_str(), work.as_os_str());
    // bsdtar opens nearly everything, and is what "tar" means on Windows and Mac.
    let mut ways: Vec<(&str, Vec<&std::ffi::OsStr>)> = vec![("bsdtar", vec!["-xf".as_ref(), f, "-C".as_ref(), w])];
    if low.contains(".t") || !cfg!(target_os = "linux") {
        ways.push(("tar", vec!["-xf".as_ref(), f, "-C".as_ref(), w]));
    }
    if end == ".zip" {
        ways.push(("unzip", vec!["-q".as_ref(), "-o".as_ref(), f, "-d".as_ref(), w]));
    }
    let out = std::ffi::OsString::from(format!("-o{}", work.display()));
    ways.extend(["7z", "7zz"].map(|t| (t, vec!["x".as_ref(), "-y".as_ref(), out.as_os_str(), f])));
    let done = ways.iter().any(|(t, a)| Command::new(t).args(a).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()));
    if !done {
        let _ = fs::remove_dir_all(&work);
        return fail(DISK, format!("{name} could not be unpacked. The archive itself is fine to keep"));
    }
    // One folder inside is the folder people want. Anything else gets one.
    let inside: Vec<_> = fs::read_dir(&work)?.flatten().collect();
    let (from, called) = match &inside[..] {
        [one] if one.path().is_dir() => (one.path(), one.file_name().to_string_lossy().into_owned()),
        _ => (work.clone(), name[..name.len() - end.len()].to_string()),
    };
    let to = crate::deliver::free_name(dir, &called);
    crate::deliver::rename(&from, &to)?;
    let _ = fs::remove_dir(&work);
    Ok(Some(to))
}

/// "sleep" or "off", for a night of downloads.
pub fn rest(how: &str) {
    let c: &[&str] = match (std::env::consts::OS, how) {
        ("windows", "off") => &["shutdown", "/s", "/t", "0"],
        ("windows", _) => &["rundll32.exe", "powrprof.dll,SetSuspendState", "0,1,0"],
        ("macos", "off") => &["osascript", "-e", "tell application \"System Events\" to shut down"],
        ("macos", _) => &["pmset", "sleepnow"],
        (_, "off") => &["systemctl", "poweroff"],
        _ => &["systemctl", "suspend"],
    };
    let _ = Command::new(c[0]).args(&c[1..]).stdin(Stdio::null()).status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_feeds() {
        let rss = r#"<?xml version="1.0"?><rss><channel><title>Show</title><link>https://s.org</link><item><title><![CDATA[One & all]]></title><link>https://s.org/1</link><enclosure url="https://s.org/1.mp3?a=1&amp;b=2" length="1"/></item>
            <item><title>Two</title><link>magnet:?xt=urn:btih:abc&amp;dn=x</link></item></channel></rss>"#;
        assert_eq!(feed(rss, "https://s.org/feed").unwrap(), [("One & all".into(), "https://s.org/1.mp3?a=1&b=2".into()), ("Two".to_string(), "magnet:?xt=urn:btih:abc&dn=x".to_string())]);
        let atom = r#"<feed><entry><title>Film</title><link rel="alternate" href="/watch?v=1"/></entry></feed>"#;
        assert_eq!(feed(atom, "https://y.org/f").unwrap(), [("Film".to_string(), "https://y.org/watch?v=1".to_string())]);
        assert!(feed("<html><a href=x.pdf>", "https://y.org").is_none() && feed("<rss><item><title>é", "https://y.org").unwrap().is_empty());
    }

    #[test]
    fn finds_links() {
        let html = r##"<A HREF="a.pdf">x</a> <a href='/b/c%20d.zip?x=1&amp;y=2#top'> <img src=//cdn.x/p.png> <a href="mailto:a@b"> <a href="#x"> <a href="a.pdf"> <a href="https://o.org/z">é"##;
        assert_eq!(links(html, "https://h.org/dir/page.html"), ["https://h.org/dir/a.pdf", "https://h.org/b/c%20d.zip?x=1&y=2", "https://o.org/z", "https://cdn.x/p.png"]);
        assert!(like("Report.PDF", "*.zip, *.pdf") && like("a1.zip", "a?.zip") && !like("a12.zip", "a?.zip") && !like("x", "") && !like("x", "*******"));
        assert!(kind("a.tar.gz") == Some("Archives") && kind("Film.MKV") == Some("Videos") && kind(".zip").is_none() && kind("x").is_none());
    }
}
