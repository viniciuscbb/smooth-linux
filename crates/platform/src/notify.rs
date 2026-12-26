//! Non-intrusive desktop notification listener using `dbus-monitor` on `org.freedesktop.Notifications.Notify`.
//! Keeps GNOME Shell's own notification daemon untouched while feeding the pill and notification list.
use crate::util::now;
use crate::Post;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Sender};

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub aumid: String,
    pub title: String,
    pub body: String,
    pub at: i64,
    pub face: Option<smooth_core::toast::Face>,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Denied,
    All(Vec<Note>, Vec<u32>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    Look,
    Remove(u32),
    Clear,
}

fn extract_quoted(line: &str) -> Option<String> {
    let start = line.find('"')? + 1;
    let end = line.rfind('"')?;
    (end >= start).then(|| line[start..end].to_string())
}

pub fn start(post: Post<Event>) -> Sender<Cmd> {
    let (tx, rx) = channel::<Cmd>();
    let list = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Note>::new()));
    let list_cmd = list.clone();
    let post_cmd = post.clone();

    crate::util::thread("notify-cmd", move || {
        while let Ok(cmd) = rx.recv() {
            let mut g = list_cmd.lock().unwrap();
            match cmd {
                Cmd::Remove(id) => g.retain(|n| n.id != id),
                Cmd::Clear => g.clear(),
                Cmd::Look => {}
            }
            post_cmd(Event::All(g.clone(), vec![]));
        }
    });

    crate::util::thread("notifications", move || {
        let Ok(mut child) = Command::new("dbus-monitor")
            .args(["--session", "interface='org.freedesktop.Notifications',member='Notify'"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            post(Event::Denied);
            return;
        };
        let Some(stdout) = child.stdout.take() else { return };
        let reader = BufReader::new(stdout);
        let mut collecting = false;
        let mut strings: Vec<String> = vec![];
        let mut next_id = 1u32;
        for line in reader.lines().map_while(Result::ok) {
            if line.contains("member=Notify") {
                collecting = true;
                strings.clear();
                continue;
            }
            if !collecting {
                continue;
            }
            if line.trim_start().starts_with("string ") {
                if let Some(s) = extract_quoted(&line) {
                    strings.push(s);
                    // Notify signature: (app_name, replaces_id, app_icon, summary, body, ...)
                    if strings.len() >= 4 {
                        let app = strings[0].clone();
                        let title = strings[2].clone();
                        let body = strings[3].clone();
                        if !title.is_empty() || !body.is_empty() {
                            let id = next_id;
                            next_id += 1;
                            let note = Note { id, app: app.clone(), aumid: app, title, body, at: now(), face: None, link: None };
                            let mut g = list.lock().unwrap();
                            g.insert(0, note);
                            g.truncate(40);
                            post(Event::All(g.clone(), vec![id]));
                        }
                        collecting = false;
                    }
                }
            }
        }
    });
    tx
}
