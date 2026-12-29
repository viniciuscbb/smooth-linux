//! Unread app badges on Linux via `com.canonical.Unity.LauncherEntry` D-Bus `Update` signals
//! (used by Telegram, Discord, Slack, Thunderbird, Firefox, Steam, and Electron apps on GNOME/Zorin).
use crate::notify::Cmd;
use crate::Post;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Sender};

/// What to write on the badge of an app, by its lowercase desktop id. Empty string = attention dot.
pub type Numbers = HashMap<String, String>;

fn normalize_desktop_uri(uri: &str) -> String {
    let s = uri.trim().trim_matches('"').trim_start_matches("application://");
    let s = s.strip_suffix(".desktop").unwrap_or(s);
    s.to_ascii_lowercase()
}

/// Listen for Unity LauncherEntry D-Bus updates in a lightweight background watcher.
pub fn start(post: Post<Numbers>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let _ = tx.send(Cmd::Look);
    crate::util::thread("badges", move || {
        // Spawn `dbus-monitor` listening strictly to Unity LauncherEntry Update signals (0% CPU when idle).
        let Ok(mut child) = Command::new("dbus-monitor")
            .args(["--session", "type='signal',interface='com.canonical.Unity.LauncherEntry',member='Update'"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            while let Ok(c) = rx.recv() {
                if matches!(c, Cmd::Stop) {
                    break;
                }
            }
            return;
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            return;
        };
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let mut numbers = Numbers::new();
        let mut current_app: Option<String> = None;
        let mut count_val: Option<i64> = None;
        let mut count_visible: Option<bool> = None;
        let mut urgent: Option<bool> = None;
        let mut expecting_key: Option<&'static str> = None;

        while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
            if let Ok(Cmd::Stop) = rx.try_recv() {
                break;
            }
            let t = line.trim();
            if t.starts_with("signal ") {
                // Flush previous message
                if let Some(app) = current_app.take() {
                    let prev = numbers.clone();
                    if count_visible == Some(true) {
                        if let Some(c) = count_val.filter(|&v| v > 0) {
                            let text = if c > 99 { "99+".to_string() } else { c.to_string() };
                            numbers.insert(app, text);
                        } else {
                            numbers.remove(&app);
                        }
                    } else if count_visible == Some(false) {
                        numbers.remove(&app);
                    } else if urgent == Some(true) {
                        numbers.entry(app).or_default();
                    }
                    if numbers != prev {
                        post(numbers.clone());
                    }
                }
                count_val = None;
                count_visible = None;
                urgent = None;
                expecting_key = None;
            } else if current_app.is_none() && t.starts_with("string \"application://") {
                if let Some(uri) = t.strip_prefix("string ") {
                    current_app = Some(normalize_desktop_uri(uri));
                }
            } else if t == "string \"count\"" {
                expecting_key = Some("count");
            } else if t == "string \"count-visible\"" {
                expecting_key = Some("count-visible");
            } else if t == "string \"urgent\"" {
                expecting_key = Some("urgent");
            } else if let Some(key) = expecting_key.take() {
                match key {
                    "count" => {
                        count_val = t.split_whitespace().last().and_then(|v| v.parse::<i64>().ok());
                    }
                    "count-visible" => {
                        count_visible = t.split_whitespace().last().map(|v| v == "true");
                    }
                    "urgent" => {
                        urgent = t.split_whitespace().last().map(|v| v == "true");
                    }
                    _ => {}
                }
            }
            line.clear();
        }
        let _ = child.kill();
        let _ = child.wait();
    });
    tx
}
