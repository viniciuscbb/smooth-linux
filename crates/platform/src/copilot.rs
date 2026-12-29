//! The sessions of GitHub Copilot (app and CLI), from the folder where it keeps them on Linux.
//! Nothing is written there.
use crate::util::{ancestry, started};
use smooth_core::agents::{Agent, Maker};
use smooth_core::copilot::{about, Session};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

pub fn root() -> Option<PathBuf> {
    let home = std::env::var_os("COPILOT_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".copilot")))?;
    Some(home.join("session-state")).filter(|p| p.is_dir())
}

pub type Stamp = Vec<Option<(u64, SystemTime)>>;

pub fn stamp(files: &[PathBuf]) -> Stamp {
    files.iter().map(|f| moved(f)).collect()
}

fn moved(f: &Path) -> Option<(u64, SystemTime)> {
    let m = File::open(f).ok()?.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}

const RECENT: Duration = Duration::from_secs(2 * 86400);
const TAIL: [u64; 2] = [256 << 10, 4 << 20];

struct Kept {
    session: Session,
    to: u64,
    within: Vec<u32>,
}

pub fn read(root: &Path) -> (Vec<Agent>, Vec<PathBuf>) {
    static KEPT: Mutex<Option<HashMap<PathBuf, Kept>>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let kept = kept.get_or_insert_default();
    let (mut agents, mut files) = (vec![], vec![]);
    for dir in std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()) {
        let file = dir.join("events.jsonl");
        let Some((len, _)) = moved(&file).filter(|(_, at)| at.elapsed().unwrap_or_default() < RECENT) else { continue };
        let Some(k) = follow(&file, len, kept.remove(&file)) else { continue };
        let pid = runner(&dir);
        let within = match pid {
            Some(p) if k.within.first() == Some(&p) => k.within,
            Some(p) => ancestry(p),
            None => vec![],
        };
        let (title, project) = about(&std::fs::read_to_string(dir.join("workspace.yaml")).unwrap_or_default());
        let id = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
        agents.push(Agent { id, title, project, run: k.session.run().into(), phase: k.session.phase(pid.is_some()), by: Maker::Copilot, within: within.clone() });
        kept.insert(file.clone(), Kept { within, ..k });
        files.push(file);
    }
    kept.retain(|f, _| files.contains(f));
    (agents, files)
}

fn follow(file: &Path, len: u64, was: Option<Kept>) -> Option<Kept> {
    if let Some(mut k) = was.filter(|k| k.to <= len && len - k.to <= TAIL[1]) {
        k.to += lines(file, k.to, len, &mut k.session)?;
        return Some(k);
    }
    let mut last = None;
    for tail in TAIL {
        let from = len.saturating_sub(tail);
        let mut session = Session::new(from > 0);
        let to = from + lines(file, from, len, &mut session)?;
        let done = session.sure();
        last = Some(Kept { session, to, within: vec![] });
        if done {
            break;
        }
    }
    last
}

fn lines(file: &Path, from: u64, to: u64, s: &mut Session) -> Option<u64> {
    let mut f = File::open(file).ok()?;
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut buf = vec![0u8; (to - from) as usize];
    f.read_exact(&mut buf).ok()?;
    let mut end = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    let slice = &buf[..end];
    let text = String::from_utf8_lossy(slice);
    let mut lines = text.lines();
    if from > 0 {
        let _ = lines.next();
    }
    for line in lines {
        s.read(line);
    }
    if end == 0 && to - from > 0 {
        end = 0;
    }
    Some(end as u64)
}

fn runner(dir: &Path) -> Option<u32> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let pid = e.file_name().to_str()?.strip_prefix("inuse.")?.strip_suffix(".lock")?.parse().ok()?;
        let since = e.metadata().ok()?.modified().ok()?;
        (started(pid)? <= since).then_some(pid)
    })
}
