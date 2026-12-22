//! A whole swarm on this computer: a tracker, one seeder, and our program.
use librqbit::{AddTorrent, AddTorrentOptions, CreateTorrentOptions, ListenerMode, ListenerOptions, Session, SessionOptions, create_torrent, spawn_utils::BlockingSpawner};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::Command,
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
    fs::write(seed.join("album/a.bin"), &two).unwrap();
    fs::write(seed.join("album/disc/b.bin"), &three).unwrap();

    let port = Arc::new(AtomicU16::new(0));
    let url = tracker(port.clone());
    let listen = ListenerOptions { mode: ListenerMode::TcpOnly, listen_addr: "127.0.0.1:0".parse().unwrap(), ..Default::default() };
    let s = Session::new_with_opts(seed.clone(), SessionOptions { dht: None, listen: Some(listen), ..Default::default() }).await.unwrap();
    port.store(s.listen_addr().unwrap().port(), SeqCst);
    let mut magnets = vec![];
    for (name, at) in [("single.bin", seed.clone()), ("album", seed.join("album"))] {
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
    s.stop().await;
    let _ = fs::remove_dir_all(root);
}
