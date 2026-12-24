//! A whole swarm on this computer: a tracker, one seeder, and our program.
use librqbit::{AddTorrent, AddTorrentOptions, CreateTorrentOptions, ListenerMode, ListenerOptions, Session, SessionOptions, create_torrent, spawn_utils::BlockingSpawner};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, atomic::{AtomicU16, Ordering::SeqCst}},
    thread,
};

fn bytes(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E3779B97F4A7C15) | 1;
    (0..n).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 32) as u8 }).collect()
}

/// Tells everyone about the seeder at `port`.
fn tracker(port: Arc<AtomicU16>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/announce", l.local_addr().unwrap());
    thread::spawn(move || {
        for c in l.incoming().flatten() {
            let mut r = BufReader::new(&c);
            let mut line = String::new();
            while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let mut b = b"d8:intervali2e5:peers6:\x7f\x00\x00\x01".to_vec();
            b.extend(port.load(SeqCst).to_be_bytes());
            b.push(b'e');
            let _ = write!(&c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len()).and_then(|_| (&c).write_all(&b));
        }
    });
    url
}

fn run(dir: &Path, source: &str, more: &[&str]) -> (Option<i32>, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_superfetcher")).args([source, "--json"]).args(more).current_dir(dir).env("XDG_DATA_HOME", dir.join("data")).output().unwrap();
    (o.status.code(), String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
}

#[tokio::test(flavor = "multi_thread")]
async fn files_folders_and_magnets() {
    let root = std::env::temp_dir().join(format!("superfetcher-torrent-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (seed, get) = (root.join("seed"), root.join("get"));
    fs::create_dir_all(seed.join("album/disc")).unwrap();
    fs::create_dir_all(&get).unwrap();
    let (one, two, three) = (bytes(9 << 20, 1), bytes(3 << 20, 2), bytes(70_000, 3));
    fs::write(seed.join("single.bin"), &one).unwrap();
    let film = bytes(8 << 20, 4);
    fs::write(seed.join("film.mp4"), &film).unwrap();
    fs::write(seed.join("album/a.bin"), &two).unwrap();
    fs::write(seed.join("album/disc/b.bin"), &three).unwrap();

    let port = Arc::new(AtomicU16::new(0));
    let url = tracker(port.clone());
    let listen = ListenerOptions { mode: ListenerMode::TcpOnly, listen_addr: "127.0.0.1:0".parse().unwrap(), ..Default::default() };
    let s = Session::new_with_opts(seed.clone(), SessionOptions { dht: None, listen: Some(listen), ..Default::default() }).await.unwrap();
    port.store(s.listen_addr().unwrap().port(), SeqCst);
    let mut magnets = vec![];
    for (name, at) in [("single.bin", seed.clone()), ("album", seed.join("album")), ("film.mp4", seed.clone())] {
        let t = create_torrent(&seed.join(name), CreateTorrentOptions { name: Some(name), trackers: vec![url.clone()], piece_length: Some(65536) }, &BlockingSpawner::new(2)).await.unwrap();
        let b = t.as_bytes().unwrap();
        fs::write(root.join(format!("{name}.torrent")), &b).unwrap();
        magnets.push(t.as_magnet().to_string());
        let opts = AddTorrentOptions { overwrite: true, output_folder: Some(at.to_string_lossy().into()), ..Default::default() };
        s.add_torrent(AddTorrent::from_bytes(b), Some(opts)).await.unwrap().into_handle().unwrap().wait_until_completed().await.unwrap();
    }

    // Something of the user's with the same name must survive.
    fs::write(get.join("single.bin"), "mine").unwrap();
    let (g, r, m) = (get.clone(), root.clone(), magnets.clone());
    tokio::task::spawn_blocking(move || {
        let (code, said) = run(&g, r.join("single.bin.torrent").to_str().unwrap(), &[]);
        assert_eq!(code, Some(0), "{said}");
        assert!(said.contains("\"verified_against\":\"torrent\""), "{said}");
        let (code, said) = run(&g, &m[1], &[]);
        assert_eq!(code, Some(0), "{said}");
        // Somebody watches from the last quarter on, long before the rest is here.
        let mut c = Command::new(env!("CARGO_BIN_EXE_superfetcher")).args([&m[2], "--json", "--child", "--limit", "1M"]).current_dir(&g).env("XDG_DATA_HOME", g.join("data")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut tell = c.stdin.take().unwrap();
        writeln!(tell, "want 6000000 0").unwrap();
        let (mut done, mut seen) = (0, false);
        for l in BufReader::new(c.stdout.take().unwrap()).lines().map_while(Result::ok) {
            let v: serde_json::Value = serde_json::from_str(&l).unwrap();
            if v["event"] == "progress" { done = v["done"].as_u64().unwrap() }
            if v["event"] == "have" && !seen && v["to"].as_u64().unwrap() >= 6_300_000 {
                let b = fs::read(v["part"].as_str().unwrap()).unwrap();
                assert!(b[6_000_000..6_300_000] == film[6_000_000..6_300_000], "{v}");
                assert!(v["at"] == 6_000_000 && done < 5_000_000, "{v} {done}");
                seen = true;
            }
        }
        assert!(c.wait().unwrap().success() && seen);
        assert!(fs::read(g.join("film.mp4")).unwrap() == film);
        // One file of several, and nothing of the others.
        let some = g.join("some");
        fs::create_dir_all(&some).unwrap();
        let (code, said) = run(&some, &m[1], &["--only", "B.*"]);
        assert_eq!(code, Some(0), "{said}");
        assert!(said.contains("\"event\":\"files\""), "{said}");
        let (code, said) = run(&some, &m[1], &["--only", "?"]);
        assert_eq!(code, Some(2), "{said}");
        assert!(said.contains("a.bin") && said.contains("b.bin"), "{said}");
    }).await.unwrap();
    assert_eq!(fs::read(get.join("single.bin")).unwrap(), b"mine");
    assert!(fs::read(get.join("single-1.bin")).unwrap() == one);
    assert!(fs::read(get.join("album/a.bin")).unwrap() == two);
    assert!(fs::read(get.join("album/disc/b.bin")).unwrap() == three);
    let mut found = vec![];
    fn walk(d: &Path, v: &mut Vec<std::path::PathBuf>) {
        for e in fs::read_dir(d).unwrap().flatten().map(|e| e.path()).filter(|p| !p.file_name().unwrap().to_string_lossy().starts_with('.')) {
            if e.is_dir() { if e.file_name().unwrap() != "data" { walk(&e, v) } } else { v.push(e) }
        }
    }
    walk(&get.join("some"), &mut found);
    assert!(found.len() == 1 && fs::read(&found[0]).unwrap() == three, "{found:?}");
    let left: Vec<_> = fs::read_dir(&get).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).filter(|n| n.starts_with('.')).collect();
    assert!(left.is_empty(), "{left:?}");
    // The app goes on sharing, and somebody gets everything from it alone.
    let (r, m, p, stop) = (root.clone(), magnets[1].clone(), port.clone(), s.clone());
    let rt = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let home = r.join("app");
        let (out, data) = (home.join("out"), home.join("data"));
        fs::create_dir_all(&out).unwrap();
        let mut app = Command::new(env!("CARGO_BIN_EXE_superfetcher")).args(["app", "--no-open"]).env("XDG_DATA_HOME", &data).env("HOME", &home).env("SUPERFETCHER_SILENT", "1").stdout(Stdio::piped()).spawn().unwrap();
        BufReader::new(app.stdout.as_mut().unwrap()).read_line(&mut String::new()).unwrap();
        let ask = |a: &[&str]| -> serde_json::Value {
            let o = Command::new(env!("CARGO_BIN_EXE_superfetcher")).args(a).arg("--json").env("XDG_DATA_HOME", &data).env("HOME", &home).output().unwrap();
            serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{a:?} {o:?}"))
        };
        let until = |what: &str, fits: &dyn Fn(&serde_json::Value) -> bool| {
            let begun = std::time::Instant::now();
            loop {
                let i = ask(&["list"])["items"][0].clone();
                if fits(&i) { return i }
                assert!(begun.elapsed().as_secs() < 60, "never {what}: {i}");
                thread::sleep(std::time::Duration::from_millis(200));
            }
        };
        ask(&["set", "dir", out.to_str().unwrap()]);
        assert_eq!(ask(&["set", "share", "1"])["share"], "1");
        ask(&["add", &m]);
        let i = until("sharing", &|i| i["state"] == "done" && i["giving"] == true && i["port"].is_u64());
        assert_eq!(ask(&["clear"]), serde_json::json!({}));
        assert_eq!(ask(&["list"])["items"].as_array().unwrap().len(), 1, "what is shared stays in sight");
        rt.block_on(stop.stop());
        p.store(i["port"].as_u64().unwrap() as u16, SeqCst);
        let last = r.join("last");
        fs::create_dir_all(&last).unwrap();
        let before: Vec<_> = ["a.bin", "disc/b.bin"].map(|f| fs::metadata(out.join("album").join(f)).unwrap().modified().unwrap()).into();
        let (code, said) = run(&last, &m, &[]);
        assert_eq!(code, Some(0), "{said}");
        assert!(fs::read(last.join("album/a.bin")).unwrap() == two && fs::read(last.join("album/disc/b.bin")).unwrap() == three);
        // Given once in full: that was the limit.
        let i = until("over", &|i| i["giving"].is_null());
        assert!(i["gave"].as_u64().unwrap() >= i["size"].as_u64().unwrap() && i["note"].is_null(), "{i}");
        let after: Vec<_> = ["a.bin", "disc/b.bin"].map(|f| fs::metadata(out.join("album").join(f)).unwrap().modified().unwrap()).into();
        assert_eq!(before, after, "shared files are never written to");
        let _ = app.kill();
        let _ = app.wait();
        // Files that were changed since are left as they are, and not fetched again.
        fs::write(out.join("album/a.bin"), "edited").unwrap();
        let o = Command::new(env!("CARGO_BIN_EXE_superfetcher")).arg("--give").arg(r.join("album.torrent")).arg(out.join("album")).env("XDG_DATA_HOME", &data).stdin(Stdio::piped()).output().unwrap();
        assert!(o.status.code() != Some(0) || o.stdout.is_empty(), "{o:?}");
        assert_eq!(fs::read(out.join("album/a.bin")).unwrap(), b"edited");
    }).await.unwrap();
    let _ = fs::remove_dir_all(root);
}
