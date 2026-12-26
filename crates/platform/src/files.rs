//! Fast bounded file search under `$HOME` (skipping heavy hidden/build directories).
use crate::Result;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub name: String,
    pub path: String,
    pub folder: bool,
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
