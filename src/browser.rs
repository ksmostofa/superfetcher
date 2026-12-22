//! The link between browsers and the app, over native messaging: a private
//! channel the browser opens only for our extension.
use crate::{app, index::data_dir, util::*};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write, stdin, stdout},
    path::{Path, PathBuf},
};

const NAME: &str = "com.superfetcher.app";
const ID: &str = "nhenbolfnmbiadhppbakcglekcgkepam";
const FILES: [(&str, &[u8]); 5] = [
    ("manifest.json", include_bytes!("../extension/manifest.json")),
    ("worker.js", include_bytes!("../extension/worker.js")),
    ("16.png", include_bytes!("../extension/16.png")),
    ("32.png", include_bytes!("../extension/32.png")),
    ("128.png", include_bytes!("../extension/128.png")),
];

/// Did a browser start us? It passes the extension's address.
pub fn called(args: &[String]) -> bool {
    args.first().is_some_and(|a| a.starts_with("chrome-extension://"))
}

/// Answers one message: four length bytes, then JSON, both ways.
pub fn answer(args: &[String]) {
    let reply = (|| -> Result<Value, String> {
        if args[0].trim_end_matches('/') != format!("chrome-extension://{ID}") {
            return Err("Unknown extension".into());
        }
        let mut n = [0; 4];
        stdin().read_exact(&mut n).map_err(|e| e.to_string())?;
        let n = u32::from_ne_bytes(n) as usize;
        if n > 1 << 20 {
            return Err("Message too long".into());
        }
        let mut b = vec![0; n];
        stdin().read_exact(&mut b).map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_slice(&b).map_err(|e| e.to_string())?;
        app::ask("POST", "/api/add", &json!({"items": v["add"]})).ok_or_else(|| "The app did not start".to_string())
    })();
    let v = match reply {
        Ok(v) if v["added"].as_u64() > Some(0) => json!({"ok": true}),
        Ok(_) => json!({"ok": false, "error": "Nothing to download there"}),
        Err(e) => json!({"ok": false, "error": e}),
    }
    .to_string();
    let mut o = stdout().lock();
    let _ = o.write_all(&(v.len() as u32).to_ne_bytes()).and_then(|_| o.write_all(v.as_bytes())).and_then(|_| o.flush());
}

/// Settings folders of Chrome-family browsers that exist here.
fn browsers() -> Vec<(String, PathBuf)> {
    let home = app::home();
    let base = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or(home.join(".config"))
    };
    ["google-chrome", "google-chrome-beta", "chromium", "BraveSoftware/Brave-Browser", "BraveSoftware/Brave-Origin-Beta", "microsoft-edge",
        "vivaldi", "opera", "net.imput.helium", "ardia", "Google/Chrome", "Chromium", "Microsoft Edge", "Vivaldi", "Arc/User Data"]
        .iter().map(|n| (n.rsplit('/').next().unwrap_or(n).to_string(), base.join(n))).filter(|b| b.1.is_dir()).collect()
}

pub fn install() -> Res<()> {
    let Some(data) = data_dir() else { return fail(DISK, "No home folder to install into") };
    let ext = data.join("extension");
    fs::create_dir_all(&ext)?;
    for (n, b) in FILES {
        fs::write(ext.join(n), b)?;
    }
    let me = std::env::current_exe()?;
    let host = json!({"name": NAME, "description": "Superfetcher", "path": me, "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{ID}/")]}).to_string();
    let mut found = vec![];
    if cfg!(windows) {
        let file = data.join("native-host.json");
        fs::write(&file, &host)?;
        for k in ["Google\\Chrome", "Chromium", "Microsoft\\Edge", "BraveSoftware\\Brave-Browser", "Vivaldi"] {
            let key = format!("HKCU\\Software\\{k}\\NativeMessagingHosts\\{NAME}");
            let ok = std::process::Command::new("reg").args(["add", &key, "/ve", "/t", "REG_SZ", "/d"]).arg(&file).arg("/f").output();
            if ok.is_ok_and(|o| o.status.success()) {
                found.push(k.rsplit('\\').next().unwrap_or(k).to_string());
            }
        }
    } else {
        for (name, dir) in browsers() {
            let d: &Path = &dir.join("NativeMessagingHosts");
            if fs::create_dir_all(d).is_ok() && fs::write(d.join(format!("{NAME}.json")), &host).is_ok() {
                found.push(name);
            }
        }
    }
    if found.is_empty() {
        return fail(DISK, "No Chrome-family browser found");
    }
    println!("Ready for: {}\n\nLast step, once per browser:\n  1. Open chrome://extensions\n  2. Turn on Developer mode\n  3. Choose \"Load unpacked\" and pick\n     {}", found.join(", "), ext.display());
    Ok(())
}
