//! Local OCR from pictures via `tesseract` when installed. Nothing leaves the computer.
use crate::Result;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

fn tesseract_path() -> Option<&'static str> {
    static FOUND: OnceLock<Option<String>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            Command::new("which")
                .arg("tesseract")
                .stderr(Stdio::null())
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .as_deref()
}

/// Is `tesseract` available locally?
pub fn ready() -> bool {
    tesseract_path().is_some()
}

/// A line of text for each non-empty line recognized in the picture.
pub fn read(path: &str) -> Result<Vec<String>> {
    let bin = tesseract_path().ok_or_else(|| "tesseract not installed".to_string())?;
    let bytes = crate::vault::read(path).map_err(|e| e.to_string())?;
    let mut child = Command::new(bin)
        .args(["stdin", "stdout", "--psm", "3"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&bytes);
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("OCR failed".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect())
}
