//! What goes for one site or one kind of file: its own folder, speed, number at a time, hours,
//! quality, login. As every rule has its own place in the line, rules are queues as well.
use crate::{app, extras::like, net::{host, url_name}, util::*};
use serde_json::{Value, json};

pub const KEYS: [&str; 7] = ["dir", "at-once", "limit", "connections", "quality", "login", "hours"];

/// The first rule that fits this address: `example.com` with all below it, or a name like `*.iso`.
pub fn find<'a>(settings: &'a Value, url: &str) -> Option<&'a Value> {
    let (h, name) = (host(url).split(':').next().unwrap_or("").to_lowercase(), url_name(url));
    settings["rules"].as_array()?.iter().find(|r| {
        let at = r["at"].as_str().unwrap_or("");
        if at.contains(['*', '?']) { like(&name, at) } else { !at.is_empty() && (h == at || h.ends_with(&format!(".{at}"))) }
    })
}

/// Whether it may begin now. `active`: the addresses that are running. `open`: what goes for everything else.
pub fn may(settings: &Value, url: &str, active: &[String], open: bool, asked: bool, minute: i64) -> bool {
    let Some(r) = find(settings, url) else { return open || asked };
    let open = match r["hours"].as_str().and_then(app::hours) {
        Some(h) => app::within(h, r["days"].as_str().unwrap_or(app::ALL), minute),
        None => open,
    };
    let same = || active.iter().filter(|u| find(settings, u).is_some_and(|o| o["at"] == r["at"])).count() as u64;
    (open || asked) && r["at-once"].as_u64().is_none_or(|n| same() < n)
}

/// The speed for one download, when the total leaves `each` to everybody. 0 is no limit.
pub fn speed(settings: &Value, url: &str, active: &[String], each: u64) -> u64 {
    let Some(r) = find(settings, url) else { return each };
    let same = active.iter().filter(|u| find(settings, u).is_some_and(|o| o["at"] == r["at"])).count().max(1) as u64;
    match r["limit"].as_u64().filter(|n| *n > 0) {
        Some(n) if each == 0 => (n / same).max(1),
        Some(n) => (n / same).max(1).min(each),
        None => each,
    }
}

/// Changes one thing of a rule, making the rule if there is none. Without `key` the rule goes.
pub fn change(settings: &mut Value, at: &str, key: Option<&str>, value: &str) -> Res<()> {
    let at = at.trim().to_lowercase();
    // People paste whole addresses.
    let at = if at.contains("://") { host(&at).split(':').next().unwrap_or("").to_string() } else { at };
    let at = at.trim_start_matches("www.").trim_end_matches('/').to_string();
    if at.is_empty() || at.contains(['/', ' ']) || !at.contains(['.', '*', '?']) && at != "localhost" {
        return fail(USAGE, "A rule is for a site, like example.com, or for names, like *.iso");
    }
    let mut all = settings["rules"].as_array().cloned().unwrap_or_default();
    let Some(key) = key else {
        let had = all.len();
        all.retain(|r| r["at"] != at);
        if all.len() == had { return fail(NOT_FOUND, format!("There is no rule for {at}")) }
        settings["rules"] = all.into();
        return Ok(());
    };
    let n = || value.parse::<u64>().ok();
    let bad = |m: &str| Fail { code: USAGE, msg: m.into() };
    let mut days = Value::Null;
    let v: Value = match key {
        _ if value == "default" => Value::Null,
        "at-once" => n().filter(|n| (1..=10).contains(n)).ok_or(bad("at-once goes from 1 to 10"))?.into(),
        "connections" => n().filter(|n| (1..=64).contains(n)).ok_or(bad("connections goes from 1 to 64"))?.into(),
        "limit" => crate::speed(value).ok_or(bad("limit is a speed like 500K or 2M"))?.into(),
        "quality" => value.trim_end_matches('p').parse::<u64>().ok().filter(|n| (1..10_000).contains(n)).ok_or(bad("A quality looks like 1080 or 720"))?.into(),
        "login" => crate::site::BROWSERS.iter().find(|b| b.0 == value.to_lowercase()).ok_or(bad("login needs a browser, like firefox"))?.0.into(),
        "hours" => {
            let (d, h) = value.trim().rsplit_once(' ').map_or((None, value), |(d, h)| (Some(d), h));
            if app::hours(h).is_none() { return Err(bad("hours look like 23:00-07:30, or mon-fri 23:00-07:30")) }
            if let Some(d) = d { days = app::days(d).ok_or(bad("Days look like mon-fri or sat,sun"))?.into() }
            h.trim().into()
        }
        "dir" => {
            let d = value.strip_prefix('~').map_or(value.into(), |r| app::home().join(r.trim_start_matches('/')));
            if !d.is_absolute() || std::fs::create_dir_all(&d).is_err() { return Err(bad("That folder cannot be used")) }
            d.to_string_lossy().into()
        }
        _ => return fail(USAGE, format!("A rule has no {key}. There is: {}", KEYS.join(", "))),
    };
    let k = all.iter().position(|r| r["at"] == at).unwrap_or_else(|| { all.push(json!({"at": at})); all.len() - 1 });
    all[k][key] = v;
    if key == "hours" { all[k]["days"] = days }
    all[k].as_object_mut().into_iter().for_each(|o| o.retain(|_, v| !v.is_null()));
    all.retain(|r| r.as_object().is_some_and(|o| o.len() > 1)); // nothing left to say
    settings["rules"] = all.into();
    Ok(())
}

#[cfg(test)]
#[test]
fn rules_apply() {
    let mut s = json!({});
    let set = |s: &mut Value, at: &str, k: &str, v: &str| change(s, at, Some(k), v).is_ok();
    assert!(set(&mut s, "https://www.Example.com/x", "at-once", "1") && set(&mut s, "example.com", "limit", "1M") && set(&mut s, "*.iso", "hours", "sat,sun 01:00-06:00"));
    assert!(!set(&mut s, "example", "limit", "1M") && !set(&mut s, "a.b", "limit", "fast") && !set(&mut s, "a.b", "colour", "red") && !set(&mut s, "a.b", "hours", "never"));
    assert_eq!(s["rules"].as_array().unwrap().len(), 2);
    let on = |u: &str| find(&s, u).map(|r| r["at"].as_str().unwrap());
    assert_eq!((on("https://cdn.example.com:8/a"), on("https://notexample.com/a"), on("http://h/A.ISO?x=1")), (Some("example.com"), None, Some("*.iso")));
    let (a, b) = ("https://example.com/a".to_string(), "https://example.com/b".to_string());
    assert!(may(&s, &a, &[], true, false, 0) && !may(&s, &a, std::slice::from_ref(&b), true, true, 0) && !may(&s, &a, &[], false, false, 0));
    // 1 January 1970 was a Thursday; two days later it is time.
    assert!(!may(&s, "http://h/a.iso", &[], true, false, 120) && may(&s, "http://h/a.iso", &[], false, false, 2 * 1440 + 120) && may(&s, "http://h/a.iso", &[], true, true, 120));
    assert_eq!((speed(&s, &a, &[a.clone(), b.clone()], 0), speed(&s, &a, std::slice::from_ref(&a), 7), speed(&s, "http://h/", &[], 9)), (500_000, 7, 9));
    assert!(set(&mut s, "*.iso", "hours", "default") && s["rules"].as_array().unwrap().len() == 1);
    assert!(change(&mut s, "example.com", None, "").is_ok() && change(&mut s, "example.com", None, "").is_err());
}
