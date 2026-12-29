//! Fast bounded file search under `$HOME` (skipping heavy hidden/build directories)
//! plus Linux `inotify` directory watching for live config hot-reload.
use crate::Result;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Keeps a directory watch alive until dropped.
pub struct Watch(Arc<AtomicBool>);
impl Drop for Watch {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Watch `dir` for file writes/renames via Linux `inotify` (0% CPU when idle).
pub fn watch(dir: &Path, mut post: impl FnMut() + Send + 'static) -> Option<Watch> {
    let cpath = CString::new(dir.as_os_str().as_bytes()).ok()?;
    let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    if fd < 0 {
        return None;
    }
    let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_CREATE;
    let wd = unsafe { libc::inotify_add_watch(fd, cpath.as_ptr(), mask) };
    if wd < 0 {
        unsafe { libc::close(fd) };
        return None;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = stop.clone();
    crate::util::thread("file-watch", move || {
        let mut buf = [0u8; 4096];
        while !stop_bg.load(Ordering::Relaxed) {
            let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            let r = unsafe { libc::poll(&mut pfd, 1, 500) };
            if r <= 0 {
                continue;
            }
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n > 0 {
                post();
            }
        }
        unsafe { libc::close(fd) };
    });
    Some(Watch(stop))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub name: String,
    pub path: String,
    pub folder: bool,
}

/// Fast external file index fallback (uses `plocate`/`locate` if installed, otherwise `None`).
pub fn everything(query: &str, max: usize) -> Option<Vec<Hit>> {
    let q = query.trim();
    if q.len() < 2 {
        return None;
    }
    let out = std::process::Command::new("plocate")
        .args(["-i", "-l", &max.to_string(), q])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let hits: Vec<Hit> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let p = Path::new(line.trim());
            let name = p.file_name()?.to_string_lossy().into_owned();
            Some(Hit { name, path: line.trim().to_string(), folder: p.is_dir() })
        })
        .take(max)
        .collect();
    Some(hits)
}

const SKIP: &[&str] = &[".git", "node_modules", "target", ".cache", "__pycache__", ".cargo", ".rustup", ".local", ".npm", ".nvm", ".vscode"];

fn walk(dir: &Path, needle: &str, depth: usize, visited: &mut usize, out: &mut Vec<Hit>, max: usize) {
    if out.len() >= max || depth > 5 || *visited > 6000 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        if out.len() >= max || *visited > 6000 {
            return;
        }
        *visited += 1;
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || SKIP.contains(&name.as_str()) {
            continue;
        }
        let path = e.path();
        let folder = e.file_type().is_ok_and(|t| t.is_dir());
        if name.to_lowercase().contains(needle) {
            out.push(Hit { name, path: path.to_string_lossy().into_owned(), folder });
        }
        if folder {
            walk(&path, needle, depth + 1, visited, out, max);
        }
    }
}

pub fn search(query: &str, max: usize) -> Result<Vec<Hit>> {
    let q = query.trim().to_lowercase();
    if q.len() < 2 {
        return Ok(vec![]);
    }
    let Some(home) = crate::util::home_dir() else { return Ok(vec![]) };
    let mut out = vec![];
    let mut visited = 0usize;
    walk(&home, &q, 0, &mut visited, &mut out, max);
    Ok(out)
}

pub fn elsewhere(_query: &str, _max: usize) -> Vec<Hit> {
    vec![]
}
