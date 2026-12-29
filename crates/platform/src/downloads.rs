//! Tells when a download finishes by watching the Downloads directory via Linux `inotify`.
use crate::Post;
use smooth_core::downloads::complete;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    pub path: String,
    pub bytes: u64,
}

fn downloads_dir() -> Option<PathBuf> {
    if let Some(p) = crate::apps::xdg_user_dir("XDG_DOWNLOAD_DIR") {
        if p.is_dir() {
            return Some(p);
        }
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let dl = home.join("Downloads");
    if dl.is_dir() {
        return Some(dl);
    }
    // Portuguese / localized fallback
    let dl_pt = home.join("Transferências");
    if dl_pt.is_dir() {
        return Some(dl_pt);
    }
    None
}

static WATCH: AtomicU32 = AtomicU32::new(0);

pub fn stop() {
    WATCH.fetch_add(1, Relaxed);
}

pub fn watch(post: Post<Download>) {
    let me = WATCH.fetch_add(1, Relaxed) + 1;
    crate::util::thread("downloads", move || {
        let Some(dir) = downloads_dir() else { return };
        let Ok(cpath) = CString::new(dir.as_os_str().as_bytes()) else { return };
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return;
        }
        let wd = unsafe { libc::inotify_add_watch(fd, cpath.as_ptr(), libc::IN_MOVED_FROM | libc::IN_MOVED_TO) };
        if wd < 0 {
            unsafe { libc::close(fd) };
            return;
        }
        let mut buf = [0u8; 4096];
        let mut from = String::new();
        let mut from_cookie = 0u32;
        while WATCH.load(Relaxed) == me {
            let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            let r = unsafe { libc::poll(&mut pfd, 1, 500) };
            if r <= 0 {
                continue;
            }
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                continue;
            }
            let mut off = 0usize;
            let n = n as usize;
            let hdr_size = size_of::<libc::inotify_event>();
            while off + hdr_size <= n {
                let ev = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off) as *const libc::inotify_event) };
                let name_len = ev.len as usize;
                let name_end = (off + hdr_size + name_len).min(n);
                let name_bytes = &buf[off + hdr_size..name_end];
                let nul = name_bytes.iter().position(|&b| b == 0).unwrap_or(name_bytes.len());
                let name = String::from_utf8_lossy(&name_bytes[..nul]).into_owned();
                if ev.mask & libc::IN_MOVED_FROM != 0 {
                    from = name;
                    from_cookie = ev.cookie;
                } else if ev.mask & libc::IN_MOVED_TO != 0 {
                    let prev = if ev.cookie == from_cookie { std::mem::take(&mut from) } else { String::new() };
                    if !prev.is_empty() && complete(&prev, &name) {
                        let path = dir.join(&name);
                        if let Ok(m) = path.metadata() {
                            if m.is_file() {
                                post(Download { path: path.to_string_lossy().into_owned(), bytes: m.len() });
                            }
                        }
                    }
                }
                off += hdr_size + name_len;
            }
        }
        unsafe { libc::close(fd) };
    });
}
