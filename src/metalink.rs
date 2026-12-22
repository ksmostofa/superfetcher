//! Metalink files (.meta4, .metalink): a list of files with their mirrors and checksums.
use crate::util::*;

#[derive(Debug, PartialEq)]
pub struct Item {
    pub name: String,
    pub sha256: Option<String>,
    /// Best first.
    pub urls: Vec<String>,
}

pub fn is(name: &str) -> bool {
    let n = name.split(['?', '#']).next().unwrap_or(name).to_lowercase();
    n.ends_with(".meta4") || n.ends_with(".metalink")
}

/// `&amp;` and friends. One pass, so nothing is undone twice.
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s.trim();
    while let Some(i) = rest.find('&') {
        out += &rest[..i];
        rest = &rest[i..];
        let known = [("&amp;", '&'), ("&lt;", '<'), ("&gt;", '>'), ("&quot;", '"'), ("&apos;", '\'')].into_iter().find(|k| rest.starts_with(k.0));
        match known {
            Some((k, c)) => {
                out.push(c);
                rest = &rest[k.len()..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// Every `<tag ...>text</tag>` in `s`, as (attributes, text).
fn all<'a>(s: &'a str, tag: &str) -> Vec<(&'a str, &'a str)> {
    let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
    let (mut v, mut at) = (vec![], 0);
    while let Some(i) = s[at..].find(&open).map(|i| at + i + open.len()) {
        at = i;
        if !s[i..].starts_with([' ', '>', '\t', '\r', '\n']) {
            continue; // <files> is not <file>
        }
        let Some(j) = s[i..].find('>').map(|j| i + j) else { break };
        let Some(k) = s[j..].find(&close).map(|k| j + k) else { break };
        v.push((&s[i..j], &s[j + 1..k]));
        at = k + close.len();
    }
    v
}

fn attr<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let (_, r) = s.split_once(&format!("{name}="))?;
    let q = r.chars().next().filter(|c| ['"', '\''].contains(c))?;
    r[1..].split(q).next()
}

pub fn read(text: &str) -> Res<Vec<Item>> {
    let items: Vec<Item> = all(text, "file").into_iter().filter_map(|(a, body)| {
        // Version 4 puts the best mirror at 1, version 3 at 100.
        let mut urls: Vec<(i64, String)> = all(body, "url").into_iter().filter_map(|(a, u)| {
            let n = |k| attr(a, k).and_then(|v| v.parse::<i64>().ok());
            let u = plain(u);
            (u.starts_with("https://") || u.starts_with("http://")).then(|| (n("priority").or(n("preference").map(|p| 1000 - p)).unwrap_or(999_999), u))
        }).collect();
        urls.sort_by_key(|u| u.0);
        let sha256 = all(body, "hash").into_iter().find(|(a, _)| attr(a, "type").is_some_and(|t| ["sha-256", "sha256"].contains(&t.to_lowercase().as_str())))
            .map(|h| h.1.trim().to_lowercase()).filter(|h| is_sha256(h));
        // The name comes from a stranger: only its last part counts, never a path.
        let name = plain(attr(a, "name")?);
        let name = crate::net::clean_name(name.rsplit(['/', '\\']).next()?);
        (!urls.is_empty()).then_some(Item { name, sha256, urls: urls.into_iter().map(|u| u.1).collect() })
    }).collect();
    if items.is_empty() { fail(USAGE, "This Metalink file lists nothing to download") } else { Ok(items) }
}

#[cfg(test)]
#[test]
fn both_versions() {
    let sum = "ab".repeat(32);
    let v4 = format!(r#"<metalink xmlns="urn:ietf:params:xml:ns:metalink"><file name="../../etc/a.iso"><size>5</size><hash type="md5">x</hash><hash type="sha-256">{sum}</hash>
        <url priority="2">http://b/a.iso</url><url location="de" priority="1">https://a/a.iso?x=1&amp;y=2</url><url>ftp://c/a.iso</url></file></metalink>"#);
    assert_eq!(read(&v4).unwrap(), [Item { name: "a.iso".into(), sha256: Some(sum.clone()), urls: vec!["https://a/a.iso?x=1&y=2".into(), "http://b/a.iso".into()] }]);
    let v3 = format!(r#"<metalink><files><file name="b"><verification><hash type="sha256">{sum}</hash></verification><resources><url type="http" preference="10">http://x/b</url><url type="http" preference="90">http://y/b</url></resources></file></files></metalink>"#);
    assert_eq!(read(&v3).unwrap()[0].urls, ["http://y/b", "http://x/b"]);
    assert!(read("<html>").is_err());
}
