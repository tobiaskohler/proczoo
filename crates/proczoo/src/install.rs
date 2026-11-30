//! `proczoo mcp --install`: adds proczoo to Claude Desktop's configuration.
//! For Codex, VS Code and Cursor it prints the entry and where it goes, and
//! changes nothing.
//!
//! Shows what it will change, asks first (default "No"), keeps a backup of
//! the old file, and only touches its own entry. An old entry of an early
//! test server ("proczoo-spike") is offered for removal, because the new
//! server replaces it.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};

const OLD_TEST_ENTRY: &str = "proczoo-spike";

/// Where Claude Desktop keeps its configuration on this OS.
pub fn claude_desktop_config() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        return home
            .map(|h| h.join("Library/Application Support/Claude/claude_desktop_config.json"));
    }
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(|a| {
            PathBuf::from(a)
                .join("Claude")
                .join("claude_desktop_config.json")
        });
    }
    match std::env::var_os("XDG_CONFIG_HOME") {
        Some(x) if !x.is_empty() => {
            Some(PathBuf::from(x).join("Claude/claude_desktop_config.json"))
        }
        _ => home.map(|h| h.join(".config/Claude/claude_desktop_config.json")),
    }
}

/// The configuration with proczoo's entry added (or updated). Returns the
/// new document and whether the old test entry is present.
pub fn with_proczoo(
    config: Option<&str>,
    exe: &Path,
    drop_test_entry: bool,
) -> Result<(Value, bool)> {
    let mut doc: Value = match config {
        Some(text) if !text.trim().is_empty() => serde_json::from_str(text)
            .context("the existing configuration is not valid JSON; nothing changed")?,
        _ => json!({}),
    };
    let Some(root) = doc.as_object_mut() else {
        bail!("the existing configuration is not a JSON object; nothing changed");
    };
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(servers) = servers.as_object_mut() else {
        bail!("\"mcpServers\" in the configuration is not an object; nothing changed");
    };
    let had_test = servers.contains_key(OLD_TEST_ENTRY);
    if drop_test_entry {
        servers.remove(OLD_TEST_ENTRY);
    }
    servers.insert(
        "proczoo".into(),
        json!({ "command": exe.to_string_lossy(), "args": ["mcp"] }),
    );
    Ok((doc, had_test))
}

fn ask(question: &str) -> bool {
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim(), "y" | "Y" | "yes" | "Yes")
}

/// The interactive install.
pub fn run() -> Result<()> {
    let path = claude_desktop_config()
        .context("cannot find where Claude Desktop keeps its configuration")?;
    let exe = std::env::current_exe().context("cannot find the proczoo program itself")?;
    let exe = exe.canonicalize().unwrap_or(exe);
    let old = std::fs::read_to_string(&path).ok();
    let (_, had_test) = with_proczoo(old.as_deref(), &exe, false)?;
    let drop_test = had_test
        && ask(&format!(
            "Your configuration still has the old test server \"{OLD_TEST_ENTRY}\". Remove it (proczoo replaces it)?"
        ));
    let (doc, _) = with_proczoo(old.as_deref(), &exe, drop_test)?;
    let new = serde_json::to_string_pretty(&doc)? + "\n";
    println!("Claude Desktop configuration: {}", path.display());
    println!("proczoo will be started as: {} mcp", exe.display());
    if old.as_deref() == Some(new.as_str()) {
        println!("Already set up. Nothing to change.");
        return Ok(());
    }
    if !ask("Write this change?") {
        println!("Nothing changed.");
        return Ok(());
    }
    if let Some(text) = &old {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();
        let backup = path.with_extension(format!("json.backup-{stamp}"));
        std::fs::write(&backup, text)
            .with_context(|| format!("cannot write the backup {}", backup.display()))?;
        println!("Backup of the old file: {}", backup.display());
    } else if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, new).with_context(|| format!("cannot write {}", path.display()))?;
    println!(
        "Done. Quit Claude Desktop completely (⌘Q) and open it again, then ask: \"show me my zoo\"."
    );
    Ok(())
}

/// MCP hosts `--install` knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Host {
    Claude,
    Codex,
    Vscode,
    Cursor,
}

/// A TOML basic string.
fn toml_string(s: &str) -> String {
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What to add for `host`, and where (for the hosts proczoo doesn't edit).
pub fn snippet(host: Host, exe: &Path) -> (String, String) {
    let cmd = exe.display().to_string();
    let pretty = |v: Value| serde_json::to_string_pretty(&v).unwrap_or_default();
    match host {
        Host::Codex => (
            "Add this to ~/.codex/config.toml (or run: codex mcp add proczoo -- <path> mcp):"
                .into(),
            format!(
                "[mcp_servers.proczoo]\ncommand = {}\nargs = [\"mcp\"]",
                toml_string(&cmd)
            ),
        ),
        Host::Vscode => (
            "Add this to .vscode/mcp.json in your project (or your user mcp.json):".into(),
            pretty(
                json!({ "servers": { "proczoo": { "type": "stdio", "command": cmd, "args": ["mcp"] } } }),
            ),
        ),
        Host::Cursor | Host::Claude => (
            "Add this to ~/.cursor/mcp.json (merge it with what is there):".into(),
            pretty(json!({ "mcpServers": { "proczoo": { "command": cmd, "args": ["mcp"] } } })),
        ),
    }
}

/// `--install codex|vscode|cursor`: prints, changes nothing.
pub fn show(host: Host) -> Result<()> {
    let exe = std::env::current_exe().context("cannot find the proczoo program itself")?;
    let exe = exe.canonicalize().unwrap_or(exe);
    let (where_, text) = snippet(host, &exe);
    println!("{where_}\n\n{text}\n\nproczoo did not change any file. Restart the app afterwards.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_its_entry_and_keeps_the_others() {
        let old = r#"{"mcpServers":{"other":{"command":"/x/other","args":["mcp"]},"proczoo-spike":{"command":"/y"}},"theme":"dark"}"#;
        let (doc, had) =
            with_proczoo(Some(old), Path::new("/usr/local/bin/proczoo"), true).unwrap();
        assert!(had);
        assert_eq!(doc["theme"], "dark", "other settings stay");
        assert_eq!(
            doc["mcpServers"]["other"]["command"], "/x/other",
            "other servers stay"
        );
        assert!(
            doc["mcpServers"].get("proczoo-spike").is_none(),
            "the test server is gone when asked"
        );
        assert_eq!(doc["mcpServers"]["proczoo"]["args"][0], "mcp");
        let (keep, _) = with_proczoo(Some(old), Path::new("/p"), false).unwrap();
        assert!(
            keep["mcpServers"].get("proczoo-spike").is_some(),
            "kept unless asked"
        );
    }

    #[test]
    fn snippets_for_other_hosts_quote_the_path() {
        let odd = Path::new(r#"C:\Program Files\pro"czoo\proczoo.exe"#);
        let (_, codex) = snippet(Host::Codex, odd);
        assert!(
            codex.contains(r#"command = "C:\\Program Files\\pro\"czoo\\proczoo.exe""#),
            "{codex}"
        );
        let (_, vs) = snippet(Host::Vscode, odd);
        let v: Value = serde_json::from_str(&vs).unwrap();
        assert_eq!(
            v["servers"]["proczoo"]["command"],
            odd.display().to_string()
        );
        let (_, cur) = snippet(Host::Cursor, Path::new("/p"));
        let v: Value = serde_json::from_str(&cur).unwrap();
        assert_eq!(v["mcpServers"]["proczoo"]["args"][0], "mcp");
    }

    #[test]
    fn creates_a_config_and_refuses_broken_ones() {
        let (doc, _) = with_proczoo(None, Path::new("/p"), false).unwrap();
        assert_eq!(doc["mcpServers"]["proczoo"]["command"], "/p");
        assert!(with_proczoo(Some("{not json"), Path::new("/p"), false).is_err());
        assert!(with_proczoo(Some("[1]"), Path::new("/p"), false).is_err());
    }
}
