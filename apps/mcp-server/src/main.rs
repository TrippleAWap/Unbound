//! Unbound's MCP server: the editor's avatar operations as tools for an AI client, over
//! stdio (newline-delimited JSON-RPC 2.0). Edits live in the opened session until
//! `save_project` writes them to the recipe file the editor reads too.

mod schema;
mod tools;
mod view;

use std::io::{BufRead, Write};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Windows' own is slow when many threads take and free memory at once, as they do here.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Protocol versions this server speaks, newest first.
const PROTOCOLS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Edits VRChat avatars from .unitypackage files, and makes them \
from model files (.vrm, .fbx, .glb, .pmx), without Unity. Open one with open_project, look around with list_objects and inspect_object, edit, check with \
render_avatar and avatar_performance, then save_project. Objects are named by path below the \
avatar root (\"Armature/Hips\"), by a name no other object has, or by the #id shown for \
duplicates. Every edit can be undone. The file itself is never changed: edits are saved \
beside it, and what you or the Unbound editor save shows up in the other. upload_avatar and \
edit_uploaded_avatar write to the user's VRChat account: call them only when they ask for that.";

fn send(v: &Value) {
    let mut out = std::io::stdout().lock();
    // A client that went away closes stdin too, which ends the server.
    let _ = writeln!(out, "{v}").and_then(|()| out.flush());
}

fn reply(id: &Value, result: Value) {
    send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
}

fn fail(id: &Value, code: i32, message: &str) {
    let error = json!({ "code": code, "message": message });
    send(&json!({ "jsonrpc": "2.0", "id": id, "error": error }));
}

fn initialize(params: &Value) -> Value {
    let asked = params["protocolVersion"].as_str().unwrap_or("");
    let version = PROTOCOLS
        .into_iter()
        .find(|v| *v == asked)
        .unwrap_or(PROTOCOLS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "unbound", "version": env!("CARGO_PKG_VERSION") },
        "instructions": INSTRUCTIONS,
    })
}

/// Runs a tool call, telling the client it is still alive meanwhile (a first render compiles
/// shaders for minutes) if it asked for progress.
fn call(server: &mut tools::Server, params: &Value) -> Value {
    let name = params["name"].as_str().unwrap_or("").to_string();
    let args = match &params["arguments"] {
        Value::Null => json!({}),
        v => v.clone(),
    };
    let token = params["_meta"]["progressToken"].clone();
    let (done, wait) = channel::<()>();
    let ticker = (!token.is_null()).then(|| {
        std::thread::spawn(move || {
            let start = Instant::now();
            while wait.recv_timeout(Duration::from_secs(5)) == Err(RecvTimeoutError::Timeout) {
                let progress =
                    json!({ "progressToken": token, "progress": start.elapsed().as_secs() });
                send(&json!({
                    "jsonrpc": "2.0", "method": "notifications/progress", "params": progress
                }));
            }
        })
    });
    // A bug in one tool must not end the session with its unsaved edits.
    let result =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| server.call(&name, args)));
    drop(done);
    if let Some(t) = ticker {
        let _ = t.join();
    }
    match result {
        Ok(Ok(content)) => json!({ "content": content }),
        Ok(Err(e)) => json!({ "content": [tools::text(e)], "isError": true }),
        Err(_) => json!({
            "content": [tools::text(format!("{name} failed unexpectedly (details on the server's stderr)"))],
            "isError": true
        }),
    }
}

fn main() {
    // Tool calls run on their own thread, so pings are answered while one works.
    let (tx, rx) = channel::<(Value, Value)>();
    let worker = std::thread::spawn(move || {
        let mut server = tools::Server::default();
        for (id, params) in rx {
            let result = call(&mut server, &params);
            reply(&id, result);
        }
    });
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            fail(&Value::Null, -32700, "not JSON");
            continue;
        };
        let Some(id) = msg.get("id").cloned() else {
            // Notifications (initialized, cancelled) need nothing.
            continue;
        };
        let params = msg.get("params").cloned().unwrap_or_default();
        match msg["method"].as_str() {
            Some("initialize") => reply(&id, initialize(&params)),
            Some("ping") => reply(&id, json!({})),
            Some("tools/list") => reply(&id, json!({ "tools": schema::list() })),
            Some("tools/call") => {
                let known = params["name"].as_str().is_some_and(schema::known);
                if known {
                    let _ = tx.send((id, params));
                } else {
                    fail(&id, -32602, &format!("no tool {}", params["name"]));
                }
            }
            Some(m) => fail(&id, -32601, &format!("no method {m}")),
            None => fail(&id, -32600, "no method"),
        }
    }
    drop(tx);
    let _ = worker.join();
}
