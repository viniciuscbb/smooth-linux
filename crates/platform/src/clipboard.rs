//! X11 CLIPBOARD reading, watching, and writing (text, file URIs, PNG images).
use crate::image::{self, Pixels};
use std::process::{Command, Stdio};

#[derive(Clone, Debug)]
pub enum Clip {
    Text(String),
    Files(Vec<String>),
    Image(Pixels),
    Png(Vec<u8>),
}

pub fn owner() -> isize {
    0
}

pub fn owner_program() -> Option<String> {
    None
}

pub fn watch(_h: isize) {}

fn cmd_out(bin: &str, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new(bin).args(args).stderr(Stdio::null()).output().ok()?;
    (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
}

pub fn read(_owner: isize) -> Option<Clip> {
    read_changed(0, &mut 0)
}

pub fn read_changed(_owner: isize, last: &mut u32) -> Option<Clip> {
    // Prefer xclip if present, otherwise empty cleanly
    let targets = cmd_out("xclip", &["-selection", "clipboard", "-t", "TARGETS", "-o"])
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if targets.is_empty() {
        return None;
    }
    let hash = crate::util::sha256(targets.as_bytes());
    let sig = u32::from_le_bytes(hash.as_bytes()[..4].try_into().unwrap_or([0; 4]));
    if targets.contains("image/png") {
        if let Some(png) = cmd_out("xclip", &["-selection", "clipboard", "-t", "image/png", "-o"]) {
            let h = u32::from_le_bytes(crate::util::sha256(&png).as_bytes()[..4].try_into().unwrap_or([0; 4]));
            if h == *last {
                return None;
            }
            *last = h;
            return Some(Clip::Png(png));
        }
    }
    if targets.contains("text/uri-list") {
        if let Some(raw) = cmd_out("xclip", &["-selection", "clipboard", "-t", "text/uri-list", "-o"]) {
            let s = String::from_utf8_lossy(&raw);
            let files: Vec<String> = s
                .lines()
                .filter_map(|l| l.trim().strip_prefix("file://"))
                .map(|p| p.replace("%20", " "))
                .collect();
            if !files.is_empty() {
                let h = u32::from_le_bytes(crate::util::sha256(s.as_bytes()).as_bytes()[..4].try_into().unwrap_or([0; 4]));
                if h == *last {
                    return None;
                }
                *last = h;
                return Some(Clip::Files(files));
            }
        }
    }
    if let Some(raw) = cmd_out("xclip", &["-selection", "clipboard", "-o"]) {
        let text = String::from_utf8_lossy(&raw).into_owned();
        if text.is_empty() {
            return None;
        }
        let h = u32::from_le_bytes(crate::util::sha256(text.as_bytes()).as_bytes()[..4].try_into().unwrap_or([0; 4])) ^ sig;
        if h == *last {
            return None;
        }
        *last = h;
        return Some(Clip::Text(text));
    }
    None
}

pub fn write(_owner: isize, c: &Clip) -> bool {
    use std::io::Write;
    let spawn_pipe = |mime: &str, bytes: &[u8]| -> bool {
        let Ok(mut child) = Command::new("xclip")
            .args(["-selection", "clipboard", "-t", mime, "-i"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(bytes);
        }
        child.wait().is_ok_and(|s| s.success())
    };
    match c {
        Clip::Text(t) => spawn_pipe("UTF8_STRING", t.as_bytes()),
        Clip::Files(f) => {
            let body = f.iter().map(|p| format!("file://{p}")).collect::<Vec<_>>().join("\n");
            spawn_pipe("text/uri-list", body.as_bytes())
        }
        Clip::Png(b) => spawn_pipe("image/png", b),
        Clip::Image(p) => {
            let tmp = std::env::temp_dir().join("smooth_clip.png");
            if image::save_png(&tmp, p).is_ok() {
                if let Ok(b) = std::fs::read(&tmp) {
                    let _ = std::fs::remove_file(&tmp);
                    return spawn_pipe("image/png", &b);
                }
            }
            false
        }
    }
}
