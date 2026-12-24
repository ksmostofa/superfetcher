//! A small website, saved for reading offline.
use std::{collections::HashMap, fs, io::{BufRead, BufReader, Write}, net::TcpListener, process::{Command, Stdio}, sync::{Arc, Mutex}, thread, time::Duration};

const ME: &str = env!("CARGO_BIN_EXE_superfetcher");

fn site(slow: u64) -> (String, Arc<Mutex<HashMap<String, u32>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let asked: Arc<Mutex<HashMap<String, u32>>> = Arc::default();
    let count = asked.clone();
    thread::spawn(move || for c in l.incoming().flatten() {
        let count = count.clone();
        thread::spawn(move || {
            let (mut r, mut line, mut first) = (BufReader::new(&c), String::new(), String::new());
            r.read_line(&mut first).ok()?;
            while r.read_line(&mut line).ok()? > 2 { line.clear() }
            let path = first.split(' ').nth(1)?.to_string();
            let times = { let mut g = count.lock().unwrap(); let n = g.entry(path.clone()).or_default(); *n += 1; *n };
            thread::sleep(Duration::from_millis(slow));
            let (code, kind, body): (_, _, Vec<u8>) = match path.as_str() {
                "/docs/" => ("200 OK", "text/html", b"<html><head><title>D</title><link rel=\"stylesheet\" href=\"/style.css\" integrity=\"sha256-x\"></head><body><a href=\"one\">1</a> <a href=/docs/one/deep?x=1&amp;y=2#part>2</a> <a href=\"/outside\">o</a> <a href=\"/docs/private/x\">p</a> <a href=\"/docs/gone\">g</a> <a href=\"http://127.0.0.2:9/x\">far</a> <a href=\"moved\">m</a><img src=\"http://127.0.0.2:9/spy.png\">\xe9</body></html>".to_vec()),
                "/docs/one" => ("200 OK", "text/html", b"<base href=\"/docs/\"><a href=\"./\">home</a><img src=\"../img/a%20b.png\">".to_vec()),
                "/docs/one/deep?x=1&y=2" => ("200 OK", "text/html; charset=utf-8", b"<a href=\"../one\">up</a><a href=\"#part\">here</a>".to_vec()),
                "/docs/moved" => ("302 Found\r\nLocation: /docs/one", "text/html", vec![]),
                "/style.css" => ("200 OK", "text/css", b"body{background:url(\"img/a%20b.png\")}".to_vec()),
                "/img/a%20b.png" if times == 1 => ("503 Busy", "text/plain", vec![]),
                "/img/a%20b.png" => ("200 OK", "image/png", b"\x89PNG picture".to_vec()),
                "/robots.txt" => ("200 OK", "text/plain", b"User-agent: *\nDisallow: /docs/private\n".to_vec()),
                "/outside" | "/docs/private/x" => ("200 OK", "text/html", b"no".to_vec()),
                _ => ("404 Not Found", "text/plain", vec![]),
            };
            let mut w = &c;
            write!(w, "HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).ok()?;
            w.write_all(&body).ok()
        });
    });
    (base, asked)
}

fn check(dir: &std::path::Path, base: &str) {
    let to = fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).collect::<Vec<_>>();
    assert_eq!(to.len(), 1, "one folder, nothing left behind: {to:?}");
    let read = |p: &str| fs::read(to[0].join(p)).unwrap_or_else(|_| panic!("{p} is missing"));
    let home = read("docs/index.html");
    assert!(home.contains(&0xe9), "bytes of any encoding stay");
    let home = String::from_utf8_lossy(&home).into_owned();
    let deep = fs::read_dir(to[0].join("docs/one")).unwrap().flatten().next().unwrap().file_name().into_string().unwrap();
    for w in ["href=\"../style.css\"", "integrity=\"\"", "href=\"one.html\">1", "href=\"one.html\">m", &format!("href=one/{deep}#part"), &format!("href=\"{base}/outside\""), &format!("href=\"{base}/docs/private/x\""), &format!("href=\"{base}/docs/gone\""), "src=\"http://127.0.0.2:9/spy.png\""] {
        assert!(home.contains(w), "{w} in {home}");
    }
    assert_eq!(String::from_utf8_lossy(&read("docs/one.html")), "<a href=\"index.html\">home</a><img src=\"../img/a%20b.png\">");
    assert_eq!(String::from_utf8_lossy(&read(&format!("docs/one/{deep}"))), "<a href=\"../one.html\">up</a><a href=\"#part\">here</a>");
    assert_eq!(String::from_utf8_lossy(&read("style.css")), "body{background:url(\"img/a%20b.png\")}");
    assert_eq!(read("img/a b.png"), b"\x89PNG picture");
    assert!(String::from_utf8_lossy(&read("index.html")).contains("docs/index.html"));
}

fn temp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("sf-mirror-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("out")).unwrap();
    d
}

#[test]
fn saves_all_below_a_page_and_goes_on_after_a_pause() {
    let (base, asked) = site(0);
    let d = temp("plain");
    let run = |base: &str, d: &std::path::Path| Command::new(ME).args(["--site", "--json", "--child", "-d"]).arg(d.join("out")).arg(format!("{base}/docs/")).env("XDG_DATA_HOME", d.join("data")).env("HOME", d).env("USERPROFILE", d).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let r = run(&base, &d);
    let r = { let mut r = r; let hold = r.stdin.take(); let o = r.wait_with_output().unwrap(); drop(hold); o };
    assert!(r.status.success(), "{} {}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
    check(&d.join("out"), &base);
    let g = asked.lock().unwrap();
    assert!(!g.contains_key("/outside") && !g.contains_key("/docs/private/x") && g["/docs/one"] <= 2, "{g:?}");
    drop(g);
    let _ = fs::remove_dir_all(&d);

    let (base, asked) = site(150);
    let d = temp("pause");
    let mut r = run(&base, &d);
    while !asked.lock().unwrap().contains_key("/docs/one") { thread::sleep(Duration::from_millis(5)) }
    drop(r.stdin.take());
    assert_eq!(r.wait().unwrap().code(), Some(130));
    let mut r = run(&base, &d);
    let hold = r.stdin.take();
    assert!(r.wait_with_output().unwrap().status.success());
    drop(hold);
    check(&d.join("out"), &base);
    assert_eq!(asked.lock().unwrap()["/docs/"], 1, "what was here is not asked for again");
    let _ = fs::remove_dir_all(&d);
}
