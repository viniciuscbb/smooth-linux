//! Single-instance lock (`flock`) and detached guard process guaranteeing Zorin's taskbar is always restored.
use std::fs::{File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const PANIC: u32 = 101;
static LOCK: OnceLock<File> = OnceLock::new();

pub fn start() {
    let Ok(exe) = std::env::current_exe() else { return };
    let pid = std::process::id().to_string();
    let _ = Command::new(exe)
        .args(["--guard", &pid])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn detach(pid: u32) {
    let Ok(exe) = std::env::current_exe() else { return };
    unsafe {
        libc::setsid();
    }
    let _ = Command::new(exe)
        .args(["--watch", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn give_back() {
    smooth_platform::taskbar::restore();
}

pub fn watch(pid: u32) {
    if pid == 0 {
        return;
    }
    loop {
        if unsafe { libc::kill(pid as i32, 0) } != 0 {
            smooth_platform::taskbar::restore();
            break;
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

pub fn alone() -> bool {
    if LOCK.get().is_some() {
        return true;
    }
    let dir = smooth_platform::util::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("smooth.lock");
    let Ok(file) = OpenOptions::new().create(true).read(true).write(true).open(path) else {
        return true;
    };
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        let _ = LOCK.set(file);
        true
    } else {
        false
    }
}

pub fn ended(pid: u32, time: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < time {
        if unsafe { libc::kill(pid as i32, 0) } != 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    false
}
