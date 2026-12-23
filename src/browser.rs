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

/// Firefox names extensions itself, in the manifest.
const FOX: &str = "superfetcher@superfetcher.pages.dev";

/// Did a browser start us? Chrome passes the extension's address; Firefox
/// passes the path of our description file and the extension's name.
pub fn called(args: &[String]) -> bool {
    args.first().is_some_and(|a| a.starts_with("chrome-extension://")) || args.len() == 2 && args[0].ends_with(".json") && args[1].contains('@')
}

/// Answers one message: four length bytes, then JSON, both ways.
pub fn answer(args: &[String]) {
    let reply = (|| -> Result<Value, String> {
        if args[0].trim_end_matches('/') != format!("chrome-extension://{ID}") && args.get(1).is_none_or(|a| a != FOX) {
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
        app::ask("POST", "/api/add", &json!({"items": v["add"]}), true).unwrap_or_else(|| Err("The app did not start".into()))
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
    let fox = json!({"name": NAME, "description": "Superfetcher", "path": me, "type": "stdio", "allowed_extensions": [FOX]}).to_string();
    let home = app::home();
    let (seen, hosts) = if cfg!(target_os = "macos") {
        (home.join("Library/Application Support/Firefox"), home.join("Library/Application Support/Mozilla/NativeMessagingHosts"))
    } else {
        (home.join(".mozilla"), home.join(".mozilla/native-messaging-hosts"))
    };
    if cfg!(windows) {
        let file = data.join("native-host-firefox.json");
        fs::write(&file, &fox)?;
        let key = format!("HKCU\\Software\\Mozilla\\NativeMessagingHosts\\{NAME}");
        let _ = std::process::Command::new("reg").args(["add", &key, "/ve", "/t", "REG_SZ", "/d"]).arg(&file).arg("/f").output();
    } else {
        // Firefox itself, then the relatives that keep a folder of their own.
        let more = [".librewolf", ".zen", ".waterfox", ".floorp"].map(|n| (home.join(n), home.join(n).join("native-messaging-hosts")));
        for (seen, hosts) in std::iter::once((seen, hosts)).chain(more) {
            if seen.is_dir() && fs::create_dir_all(&hosts).is_ok() {
                let _ = fs::write(hosts.join(format!("{NAME}.json")), &fox);
            }
        }
    }
    launcher(&me)?;
    if found.is_empty() {
        return Ok(());
    }
    println!("Browser button ready for: {}\n\nLast step, once per browser:\n  1. Open chrome://extensions\n  2. Turn on Developer mode\n  3. Choose \"Load unpacked\" and pick\n     {}\n\nSafari, Firefox and others: drag the bookmark from https://superfetcher.pages.dev/#get", found.join(", "), ext.display());
    Ok(())
}

/// A small app made here, by the system's own tools: it needs no Apple certificate,
/// and unlike a script it is told which `superfetcher:` link was clicked.
fn mac(me: &Path) -> Res<()> {
    use std::process::Command;
    let apps = app::home().join("Applications");
    let to = apps.join("Superfetcher.app");
    fs::create_dir_all(&apps)?;
    // In AppleScript a string ends at a quote; `quoted form of` then takes care of the shell.
    let path = me.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
    let run = |more: &str| format!("do shell script (quoted form of \"{path}\") & \" app{more} > /dev/null 2>&1 &\"");
    let script = [
        format!("on run\n{}\nend run", run("")),
        format!("on open location u\n{}\nend open location", run(" \" & (quoted form of u) & \"")),
    ].join("\n");
    let ok = |c: &mut Command| c.output().is_ok_and(|o| o.status.success());
    if !ok(Command::new("osacompile").arg("-o").arg(&to).args(["-e", &script])) {
        return Ok(()); // the browser button still works
    }
    let plist = to.join("Contents/Info.plist");
    ok(Command::new("plutil").args(["-replace", "CFBundleURLTypes", "-json", r#"[{"CFBundleURLName":"Superfetcher","CFBundleURLSchemes":["superfetcher","magnet"]}]"#]).arg(&plist));
    ok(Command::new("plutil").args(["-replace", "CFBundleIdentifier", "-string", "dev.pages.superfetcher"]).arg(&plist));
    ok(Command::new("plutil").args(["-replace", "LSUIElement", "-bool", "true"]).arg(&plist));
    if let Some(png) = data_dir().map(|d| d.join("extension/128.png")) {
        ok(Command::new("sips").args(["-s", "format", "icns"]).arg(&png).arg("--out").arg(to.join("Contents/Resources/applet.icns")));
    }
    ok(Command::new("codesign").args(["--force", "--deep", "-s", "-"]).arg(&to));
    ok(Command::new("/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister").arg("-f").arg(&to));
    println!("Added to your Applications folder.");
    Ok(())
}

/// An entry in the app menu.
fn launcher(me: &Path) -> Res<()> {
    if cfg!(target_os = "linux") {
        let share = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or(app::home().join(".local/share"));
        let (apps, icons) = (share.join("applications"), share.join("icons/hicolor/scalable/apps"));
        fs::create_dir_all(&apps)?;
        fs::create_dir_all(&icons)?;
        fs::write(icons.join("superfetcher.svg"), include_str!("../ui/icon.svg"))?;
        // Quoted as the desktop entry format asks, in case the path has spaces.
        let run = me.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$").replace('%', "%%");
        fs::write(apps.join("superfetcher.desktop"), format!(
            "[Desktop Entry]\nType=Application\nName=Superfetcher\nComment=Download files, videos and torrents\nExec=\"{run}\" app %u\nIcon=superfetcher\nCategories=Network;FileTransfer;\nMimeType=x-scheme-handler/magnet;x-scheme-handler/superfetcher;\nStartupWMClass=superfetcher\n"))?;
        println!("Added to your app menu.");
        // For the bookmark. Magnet links stay with whoever has them.
        let _ = std::process::Command::new("xdg-mime").args(["default", "superfetcher.desktop", "x-scheme-handler/superfetcher"]).stderr(std::process::Stdio::null()).status();
    } else if cfg!(target_os = "macos") {
        mac(me)?;
    } else if cfg!(windows) {
        let ps = format!("$s=(New-Object -ComObject WScript.Shell).CreateShortcut([Environment]::GetFolderPath('Programs')+'\\Superfetcher.lnk');$s.TargetPath='{}';$s.Arguments='app';$s.WindowStyle=7;$s.Save()", me.to_string_lossy().replace('\'', "''"));
        if std::process::Command::new("powershell").args(["-NoProfile", "-Command", &ps]).status().is_ok_and(|s| s.success()) {
            println!("Added to your Start menu.");
        }
        let key = "HKCU\\Software\\Classes\\superfetcher";
        let run = format!("\"{}\" app \"%1\"", me.display());
        for a in [vec![key, "/ve", "/d", "URL:Superfetcher"], vec![key, "/v", "URL Protocol", "/d", ""], vec![&*format!("{key}\\shell\\open\\command"), "/ve", "/d", &run]] {
            let _ = std::process::Command::new("reg").arg("add").args(a).arg("/f").output();
        }
    }
    Ok(())
}
