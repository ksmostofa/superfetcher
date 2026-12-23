//! Feeds and pages we keep an eye on: whatever appears on them later is downloaded.
use crate::{app::{Shared, now}, extras::offered, net::Net, util::*};
use serde_json::{Value, json};
use std::{thread, time::Duration};

/// How often to look, in seconds. Friendly to the site, soon enough for people.
const EVERY: u64 = 30 * 60;

fn look(url: &str, only: Option<&str>) -> Res<Vec<String>> {
    Ok(offered(&Net::new(vec![], &[]), url, only)?.into_iter().map(|x| x.1).filter(|u| crate::app::fits(u)).collect())
}

/// Starts following. What is there now counts as known.
pub fn start(q: &Shared, url: &str, only: Option<&str>, audio: bool) -> Res<usize> {
    if !url.starts_with("http") { return fail(USAGE, "Only web addresses can be followed") }
    let seen = look(url, only)?;
    let n = seen.len();
    let mut g = q.lock().unwrap();
    let mut all = g.settings["follow"].as_array().cloned().unwrap_or_default();
    all.retain(|f| f["url"] != url);
    all.push(json!({"url": url, "only": only, "audio": audio, "seen": seen, "checked": now()}));
    g.settings["follow"] = all.into();
    g.save();
    Ok(n)
}

pub fn stop(q: &Shared, url: &str) -> bool {
    let mut g = q.lock().unwrap();
    let Some(all) = g.settings["follow"].as_array_mut() else { return false };
    let had = all.len();
    all.retain(|f| f["url"] != url);
    let gone = all.len() < had;
    g.save();
    gone
}

/// What we follow, without the long memory.
pub fn shown(settings: &Value) -> Value {
    settings["follow"].as_array().into_iter().flatten().map(|f| json!({"url": f["url"], "only": f["only"], "checked": f["checked"], "error": f["error"]})).collect()
}

pub fn run(q: Shared) {
    let every = std::env::var("SUPERFETCHER_FOLLOW_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(EVERY);
    loop {
        thread::sleep(Duration::from_secs(every.min(20)));
        let due: Vec<Value> = q.lock().unwrap().settings["follow"].as_array().into_iter().flatten().filter(|f| now().saturating_sub(f["checked"].as_u64().unwrap_or(0)) >= every).cloned().collect();
        for f in due {
            let url = f["url"].as_str().unwrap_or("");
            let got = look(url, f["only"].as_str());
            let mut g = q.lock().unwrap();
            // It may be gone by now.
            let Some(me) = g.settings["follow"].as_array_mut().and_then(|a| a.iter_mut().find(|x| x["url"] == url)) else { continue };
            me["checked"] = now().into();
            let mut new = vec![];
            match got {
                Err(e) => me["error"] = e.msg.into(),
                Ok(links) => {
                    me["error"] = Value::Null;
                    let seen = me["seen"].as_array().cloned().unwrap_or_default();
                    new = links.into_iter().filter(|l| !seen.iter().any(|s| s == l)).collect();
                    // Old ones that left the page are remembered too, in case they come back, but not forever.
                    let skip = (seen.len() + new.len()).saturating_sub(5000);
                    me["seen"] = seen.into_iter().chain(new.iter().map(|n| json!(n))).skip(skip).collect();
                }
            }
            for u in new.iter().rev() {
                let id = g.add(u);
                if f["audio"] == true && let Some(i) = g.item(id) { i["audio"] = true.into(); }
            }
            g.save();
        }
    }
}
