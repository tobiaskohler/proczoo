//! End to end over stdio, like a real MCP host: `proczoo mcp` answers every
//! tool, stdout carries nothing but JSON-RPC, and no tool ever returns a
//! process's arguments, working directory, environment or path. A canary
//! process carries secret markers in all of those places.

#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

const ARG: &str = "CANARYARG7f3a";
const ENV: &str = "CANARYENV91c2";
const DIR: &str = "CANARYDIR55e0";

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn canary() -> (Kill, u32, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("{DIR}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // On Linux the program itself also lives in the canary directory (macOS
    // kills copies of system programs, so there it is only cwd/args/env).
    let program = if cfg!(target_os = "linux") {
        let copy = dir.join("sleep");
        std::fs::copy("/bin/sleep", &copy).unwrap();
        copy
    } else {
        "/bin/sleep".into()
    };
    let child = Command::new(&program)
        .arg(format!("300{}", "")) // the duration
        .arg(ARG)
        .env("CANARY_SECRET", ENV)
        .current_dir(&dir)
        .spawn();
    // GNU sleep rejects the extra argument; fall back to sh so the argv still carries it.
    let child = match child {
        Ok(mut c) => {
            std::thread::sleep(Duration::from_millis(200));
            if c.try_wait().ok().flatten().is_some() {
                Command::new("/bin/sh")
                    .args(["-c", "exec sleep 300", ARG])
                    .env("CANARY_SECRET", ENV)
                    .current_dir(&dir)
                    .spawn()
                    .unwrap()
            } else {
                c
            }
        }
        Err(e) => panic!("canary: {e}"),
    };
    let pid = child.id();
    (Kill(child), pid, dir)
}

struct Client {
    _child: Kill,
    stdin: std::process::ChildStdin,
    lines: mpsc::Receiver<String>,
    id: u64,
    all: Vec<String>,
}

impl Client {
    fn start() -> Client {
        let mut child = Command::new(env!("CARGO_BIN_EXE_proczoo"))
            .arg("mcp")
            .env(
                "PROCZOO_DATA_DIR",
                std::env::temp_dir().join("proczoo-test-data"),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { return };
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        Client {
            _child: Kill(child),
            stdin,
            lines: rx,
            id: 0,
            all: Vec::new(),
        }
    }

    fn send(&mut self, v: Value) {
        writeln!(self.stdin, "{v}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let id = self.id;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let line = self
                .lines
                .recv_timeout(Duration::from_secs(20))
                .expect("server answered");
            self.all.push(line.clone());
            let v: Value = serde_json::from_str(&line)
                .unwrap_or_else(|e| panic!("stdout line is not JSON ({e}): {line}"));
            assert_eq!(v["jsonrpc"], "2.0", "not JSON-RPC: {line}");
            if v["id"] == id {
                return v;
            }
        }
    }

    fn call(&mut self, name: &str, args: Value) -> Value {
        let r = self.request("tools/call", json!({ "name": name, "arguments": args }));
        assert!(r.get("error").is_none(), "{name}: {r}");
        r["result"].clone()
    }
}

#[test]
fn every_tool_answers_and_nothing_leaks() {
    let (_canary, canary_pid, dir) = canary();
    let mut c = Client::start();
    let init = c.request(
        "initialize",
        json!({
            "protocolVersion": "2025-11-25",
            "capabilities": { "extensions": { "io.modelcontextprotocol/ui": { "mimeTypes": ["text/html;profile=mcp-app"] } } },
            "clientInfo": { "name": "proczoo-test", "version": "0" }
        }),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "proczoo");
    c.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));

    let tools = c.request("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for want in [
        "show_zoo",
        "census",
        "list_creatures",
        "agent_activity",
        "explain_creature",
        "zoo_snapshot",
    ] {
        assert!(names.contains(&want), "{want} missing: {names:?}");
    }
    let page = c.request("resources/read", json!({ "uri": "ui://proczoo/zoo.html" }));
    assert!(
        page["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("<!doctype html>")
    );

    let show = c.call("show_zoo", json!({}));
    assert!(
        show["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("my proczoo"),
        "{show}"
    );
    assert!(show["structuredContent"]["state"]["creatures"].is_array());
    c.call("census", json!({}));
    c.call("list_creatures", json!({ "sort": "cpu", "limit": 50 }));
    let critters = c.call(
        "list_creatures",
        json!({ "species": "critter", "limit": 50 }),
    );
    c.call("agent_activity", json!({}));
    let explained = c.call("explain_creature", json!({ "pid": canary_pid }));
    let text = explained["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(
        text.contains("sleep") || text.contains("\"sh\""),
        "the canary is found by pid: {explained} / {critters}"
    );
    // The landscape comes only to the widget, when it asks; never in a
    // result the model reads.
    assert!(show["structuredContent"]["scenery"].is_null(), "{show}");
    let boot = show["structuredContent"]["boot"].clone();
    let polled = c.call("zoo_snapshot", json!({ "since": 0, "boot": boot }));
    assert!(polled["structuredContent"]["scenery"].is_null(), "{polled}");
    let asked = c.call("zoo_snapshot", json!({ "scenery": true }));
    let scenery = &asked["structuredContent"]["scenery"];
    assert!(
        scenery["sky"].is_number() && scenery["scenery"]["px"].is_string(),
        "{asked}"
    );
    c.call("zoo_snapshot", json!({ "since": 3 }));

    // Everything the server said, except the static widget page itself.
    let everything: String = c
        .all
        .iter()
        .filter(|l| !l.contains("<!doctype html>"))
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    let home = std::env::var("HOME").unwrap_or_default();
    for secret in [ARG, ENV, DIR] {
        assert!(!everything.contains(secret), "{secret} leaked");
    }
    assert!(
        !everything.contains(&dir.to_string_lossy().to_string()),
        "a path leaked"
    );
    if home.len() > 3 {
        let at = everything.find(&home);
        assert!(
            at.is_none(),
            "the home directory leaked: …{}…",
            at.map_or("", |i| &everything
                [i.saturating_sub(80)..(i + 80).min(everything.len())])
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
