//! `superfetcher mcp`: lets AI agents download through the Model Context Protocol.
use serde_json::{Value, json};
use std::{
    io::{BufRead, Write, stdin},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
};

fn tools() -> Value {
    json!([{
        "name": "download",
        "title": "Download a file",
        "description": "Download a URL to disk quickly and safely. Resumes interrupted downloads, verifies published checksums, \
            and reuses identical or older files already on this computer. Returns the path, size, SHA-256 and how it was verified. \
            Use this instead of curl or wget for files. Calling it again with the same arguments resumes.",
        "inputSchema": {"type": "object", "required": ["url"], "properties": {
            "url": {"type": "string", "description": "http or https address"},
            "output": {"type": "string", "description": "Exact absolute path to save to. An existing file is replaced only on success."},
            "directory": {"type": "string", "description": "Absolute folder to save into when output is not given."},
            "sha256": {"type": "string", "description": "Required checksum, if you know it."}
        }},
        "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": true, "openWorldHint": true}
    }])
}

fn download(a: &Value) -> Result<Value, String> {
    let url = a["url"].as_str().ok_or("url is required")?;
    let mut c = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    c.args(["--json", "--child"]);
    for (k, flag) in [("output", "-o"), ("directory", "-d"), ("sha256", "--sha256")] {
        if let Some(v) = a[k].as_str() {
            c.args([flag, v]);
        }
    }
    // The pipe closes if we die, and the child then pauses and saves its place.
    let mut child = c.args(["--", url]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let hold = child.stdin.take();
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    drop(hold);
    let last = String::from_utf8_lossy(&out.stdout).lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok());
    match last {
        Some(v) if v["event"] == "done" => Ok(v),
        Some(v) if v["event"] == "error" => Err(v["message"].as_str().unwrap_or("failed").into()),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
    }
}

pub fn run() {
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let mut jobs = vec![];
    for line in stdin().lock().lines().map_while(Result::ok) {
        let Ok(q) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = q.get("id").cloned() else { continue }; // a notification
        let out = out.clone();
        // One thread per request, so a long download does not block the next.
        jobs.push(thread::spawn(move || {
            let r = match q["method"].as_str().unwrap_or("") {
                "initialize" => Ok(json!({
                    "protocolVersion": q["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "superfetcher", "version": env!("CARGO_PKG_VERSION")}})),
                "ping" => Ok(json!({})),
                "tools/list" => Ok(json!({"tools": tools()})),
                "tools/call" if q["params"]["name"] == "download" => Ok(match download(&q["params"]["arguments"]) {
                    Ok(v) => json!({"content": [{"type": "text", "text": v.to_string()}], "structuredContent": v}),
                    Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
                }),
                m => Err(json!({"code": -32601, "message": format!("Unknown method or tool: {m}")})),
            };
            let mut v = json!({"jsonrpc": "2.0", "id": id});
            match r {
                Ok(r) => v["result"] = r,
                Err(e) => v["error"] = e,
            }
            let mut o = out.lock().unwrap();
            let _ = writeln!(o, "{v}").and_then(|_| o.flush());
        }));
    }
    jobs.into_iter().for_each(|j| drop(j.join()));
}
