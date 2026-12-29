//! Linux installation (`~/.local/bin/smooth` + `.desktop` + autostart) and Claude Code statusline hook.
use smooth_platform::{Error, Result};
use std::io::Read;
use std::path::PathBuf;

type Done = Result<()>;

fn bin_path() -> Option<PathBuf> {
    smooth_platform::util::home_dir().map(|h| h.join(".local/bin/smooth"))
}

fn autostart_path() -> Option<PathBuf> {
    smooth_platform::util::home_dir().map(|h| h.join(".config/autostart/smooth.desktop"))
}

fn app_path() -> Option<PathBuf> {
    smooth_platform::util::home_dir().map(|h| h.join(".local/share/applications/smooth.desktop"))
}

pub fn autostart() -> bool {
    autostart_path().is_some_and(|p| p.exists())
}

pub fn mend_autostart() {
    if autostart() {
        let _ = set_autostart(true);
    }
}

pub fn installed() -> bool {
    bin_path().is_some_and(|p| p.exists())
}

pub fn begin() -> Done {
    install()
}

pub fn set_autostart(on: bool) -> Done {
    let Some(p) = autostart_path() else { return Err("no HOME directory".into()) };
    if on {
        let exe = bin_path().filter(|b| b.exists()).or_else(|| std::env::current_exe().ok()).ok_or("cannot locate executable")?;
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        smooth_platform::apps::write_link(&p, &exe.to_string_lossy(), "", "Smooth floating bar and shell")?;
    } else if p.exists() {
        let _ = std::fs::remove_file(&p);
    }
    Ok(())
}

pub fn install() -> Done {
    let src = std::env::current_exe().map_err(|e| e.to_string())?;
    let dst = bin_path().ok_or("no HOME directory")?;
    if let Some(dir) = dst.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    if src != dst {
        use std::os::unix::fs::PermissionsExt;
        let tmp = dst.with_extension("new");
        std::fs::copy(&src, &tmp).map_err(|e| e.to_string())?;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
        std::fs::rename(&tmp, &dst).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })?;
    }
    if let Some(app) = app_path() {
        if let Some(dir) = app.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        smooth_platform::apps::write_link(&app, &dst.to_string_lossy(), "", "Smooth floating bar and shell")?;
    }
    if autostart() {
        let _ = set_autostart(true);
    }
    let updated = smooth_platform::taskbar::install_hide_panel_extension();
    println!("Installed Smooth to {}", dst.display());
    if updated || !smooth_platform::taskbar::hide_panel_loaded() {
        println!("Note: To hide the GNOME top bar automatically, reload GNOME Shell once (Alt+F2 -> type r -> Enter on X11) or log out and back in.");
    }
    Ok(())
}

pub fn refresh() {}

pub fn uninstall() -> Done {
    let _ = claude_undo();
    smooth_platform::taskbar::restore();
    smooth_platform::taskbar::remove_hide_panel_extension();
    for p in [autostart_path(), app_path(), bin_path()].into_iter().flatten() {
        if p.exists() {
            let _ = std::fs::remove_file(&p);
        }
    }
    Ok(())
}

pub fn failed(e: &Error) {
    eprintln!("Smooth error: {e}");
}

pub fn claude_ready() -> bool {
    smooth_platform::util::data_dir().join("claude.json").exists()
}

pub fn claude_setup() -> std::result::Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let home = smooth_platform::util::home_dir().ok_or("no HOME directory")?;
    let path = home.join(".claude/settings.json");
    let mut obj = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    obj["statusLine"] = serde_json::json!({
        "type": "command",
        "command": format!("\"{}\" --claude-statusline", exe.display()),
    });
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    smooth_core::store::write_atomic(&path, serde_json::to_string_pretty(&obj).unwrap_or_default().as_bytes()).map_err(|e| e.to_string())
}

/// Remove Smooth's statusLine hook from Claude Code and drop the local snapshot file.
pub fn claude_undo() -> Done {
    let _ = std::fs::remove_file(smooth_platform::util::data_dir().join("claude.json"));
    let Some(home) = smooth_platform::util::home_dir() else { return Ok(()) };
    let path = home.join(".claude/settings.json");
    let Ok(text) = std::fs::read_to_string(&path) else { return Ok(()) };
    let Ok(mut obj) = serde_json::from_str::<serde_json::Value>(&text) else { return Ok(()) };
    let ours = obj
        .get("statusLine")
        .and_then(|s| s.get("command"))
        .and_then(|c| c.as_str())
        .is_some_and(|c| c.contains("--claude-statusline"));
    if ours {
        if let Some(map) = obj.as_object_mut() {
            map.remove("statusLine");
        }
        let body = serde_json::to_string_pretty(&obj).map_err(|e| e.to_string())?;
        smooth_core::store::write_atomic(&path, body.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn claude_line() {
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&input) {
        let dir = smooth_platform::util::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let _ = smooth_core::store::write_atomic(&dir.join("claude.json"), input.as_bytes());
        let _ = v;
    }
}
