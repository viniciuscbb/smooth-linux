//! Asking another program something: start it in its own process group without a terminal,
//! talk to it line by line, and ensure it and any children are terminated afterwards.
use std::io::{BufRead, BufReader, Read, Result, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

/// More than any answer worth waiting for.
const MOST: u64 = 8 << 20;

/// What to do about a line the program printed.
pub enum Next {
    Listen,
    Say(String),
    /// That was all.
    End,
}

struct GroupGuard(i32);
impl Drop for GroupGuard {
    fn drop(&mut self) {
        if self.0 > 0 {
            unsafe {
                libc::kill(-self.0, libc::SIGKILL);
            }
        }
    }
}

fn wait_for(p: &mut Child, limit: Duration) -> bool {
    let end = Instant::now() + limit;
    loop {
        match p.try_wait() {
            Ok(Some(st)) => return st.success(),
            Ok(None) => {
                if Instant::now() >= end {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return false,
        }
    }
}

/// Run a program with exact arguments, no shell in between, for no longer than `time`.
/// `first` is written to stdin immediately when provided. Returns `true` if it finished cleanly.
pub fn talk(
    exe: &Path,
    args: &[&str],
    dir: &Path,
    time: Duration,
    first: Option<&str>,
    mut hear: impl FnMut(&str) -> Next,
) -> Result<bool> {
    let until = Instant::now() + time;
    let left = || until.saturating_duration_since(Instant::now());
    let mut c = Command::new(exe);
    c.args(args)
        .current_dir(dir)
        .stdin(if first.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    unsafe {
        c.pre_exec(|| {
            libc::setpgid(0, 0);
            Ok(())
        });
    }
    let mut p = c.spawn()?;
    let pgid = p.id() as i32;
    let _guard = GroupGuard(pgid);
    let (tx, rx) = channel::<Vec<u8>>();
    if let Some(out) = p.stdout.take() {
        crate::util::thread("answer", move || {
            let mut out = BufReader::new(out.take(MOST));
            let mut line = vec![];
            while matches!(out.read_until(b'\n', &mut line), Ok(1..)) && tx.send(std::mem::take(&mut line)).is_ok() {}
        });
    }
    let mut mouth = p.stdin.take();
    let mut say = |t: &str| mouth.as_mut().is_some_and(|m| m.write_all(format!("{t}\n").as_bytes()).is_ok());
    let mut fine = first.is_none_or(&mut say);
    while fine {
        match rx.recv_timeout(left()) {
            Ok(line) => match hear(String::from_utf8_lossy(&line).trim()) {
                Next::Listen => {}
                Next::Say(t) => fine = say(&t),
                Next::End => break,
            },
            Err(RecvTimeoutError::Disconnected) => {
                fine = wait_for(&mut p, left());
                break;
            }
            Err(RecvTimeoutError::Timeout) => fine = false,
        }
    }
    drop(mouth);
    drop(_guard);
    let _ = p.wait();
    Ok(fine)
}
