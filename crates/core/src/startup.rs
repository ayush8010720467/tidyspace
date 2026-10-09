//! Things that start on their own: launch agents and daemons.
//!
//! Read-only. TidySpace shows what runs at login and whether it's running now; turning
//! items off happens in System Settings → General → Login Items, which macOS manages.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    /// ~/Library/LaunchAgents: runs for this user.
    User,
    /// /Library/LaunchAgents: runs for every user at login.
    AllUsers,
    /// /Library/LaunchDaemons: runs in the background for the whole Mac.
    System,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchItem {
    pub label: String,
    /// The .plist that defines it.
    pub plist: String,
    pub program: Option<String>,
    pub scope: Scope,
    pub run_at_load: bool,
    /// Restarted whenever it exits.
    pub keep_alive: bool,
    pub disabled: bool,
    /// Its program is running right now.
    pub running: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Plist {
    label: Option<String>,
    program: Option<String>,
    program_arguments: Option<Vec<String>>,
    #[serde(default)]
    run_at_load: bool,
    keep_alive: Option<serde_json::Value>,
    #[serde(default)]
    disabled: bool,
}

/// Lists launch agents and daemons. `running` is the set of executable paths running now.
pub fn launch_items(home: &Path, running: &std::collections::HashSet<PathBuf>) -> Vec<LaunchItem> {
    let dirs = [
        (home.join("Library/LaunchAgents"), Scope::User),
        (PathBuf::from("/Library/LaunchAgents"), Scope::AllUsers),
        (PathBuf::from("/Library/LaunchDaemons"), Scope::System),
    ];
    let mut out = Vec::new();
    for (dir, scope) in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().is_none_or(|x| x != "plist") {
                continue;
            }
            if let Some(item) = read_item(&path, scope, running) {
                out.push(item);
            }
        }
    }
    out.sort_by(|a, b| (a.scope as u8, &a.label).cmp(&(b.scope as u8, &b.label)));
    out
}

fn read_item(path: &Path, scope: Scope, running: &std::collections::HashSet<PathBuf>) -> Option<LaunchItem> {
    // plutil reads both XML and binary plists.
    let out = std::process::Command::new("/usr/bin/plutil").args(["-convert", "json", "-o", "-"]).arg(path).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let p: Plist = serde_json::from_slice(&out.stdout).ok()?;
    let program = p.program.or_else(|| p.program_arguments.and_then(|a| a.into_iter().next()));
    let keep_alive = match p.keep_alive {
        Some(serde_json::Value::Bool(b)) => b,
        Some(serde_json::Value::Object(_)) => true,
        _ => false,
    };
    Some(LaunchItem {
        label: p.label.unwrap_or_else(|| path.file_stem().unwrap_or_default().to_string_lossy().into_owned()),
        plist: path.to_string_lossy().into_owned(),
        running: program.as_ref().is_some_and(|prog| running.contains(Path::new(prog))),
        program,
        scope,
        run_at_load: p.run_at_load,
        keep_alive,
        disabled: p.disabled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TempDir;

    #[test]
    fn reads_agents_in_xml_and_binary_form() {
        let d = TempDir::new();
        let agents = d.0.join("Library/LaunchAgents");
        std::fs::create_dir_all(&agents).unwrap();
        std::fs::write(
            agents.join("com.example.sync.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>com.example.sync</string>
  <key>ProgramArguments</key><array><string>/opt/example/sync</string><string>--daemon</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
</dict></plist>"#,
        )
        .unwrap();
        let bin = agents.join("com.example.bin.plist");
        std::fs::write(&bin, r#"<plist version="1.0"><dict><key>Label</key><string>com.example.bin</string><key>Program</key><string>/opt/x</string></dict></plist>"#).unwrap();
        assert!(std::process::Command::new("/usr/bin/plutil").args(["-convert", "binary1"]).arg(&bin).status().unwrap().success());
        std::fs::write(agents.join("notes.txt"), "not a plist").unwrap();

        let running = [PathBuf::from("/opt/example/sync")].into_iter().collect();
        let items: Vec<_> = launch_items(&d.0, &running).into_iter().filter(|i| i.scope == Scope::User).collect();
        assert_eq!(items.len(), 2);
        let sync = items.iter().find(|i| i.label == "com.example.sync").unwrap();
        assert!(sync.run_at_load && sync.keep_alive && sync.running && !sync.disabled);
        assert_eq!(sync.program.as_deref(), Some("/opt/example/sync"));
        let b = items.iter().find(|i| i.label == "com.example.bin").unwrap();
        assert_eq!(b.program.as_deref(), Some("/opt/x"));
        assert!(!b.running && !b.run_at_load);
    }
}
