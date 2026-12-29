//! File picker (`zenity` / `kdialog` / `yad`) and X11 eyedropper colour picker with crosshair cursor & Escape cancel.
use crate::jobs::{Link, Msg};
use smooth_core::color::{rgb, Color};
use std::process::{Command, Stdio};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{self, ConnectionExt as _, ImageFormat};
use x11rb::rust_connection::RustConnection;

fn run_dialog(bin: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(bin).args(args).stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

pub fn picture() -> Option<String> {
    run_dialog("zenity", &["--file-selection", "--title=Choose image", "--file-filter=Images | *.png *.jpg *.jpeg *.webp *.svg *.ico"])
        .or_else(|| run_dialog("kdialog", &["--getopenfilename", ".", "*.png *.jpg *.jpeg *.webp *.svg *.ico"]))
        .or_else(|| run_dialog("yad", &["--file", "--title=Choose image"]))
}

pub fn program() -> Option<String> {
    run_dialog("zenity", &["--file-selection", "--title=Choose application", "--file-filter=Applications | *.desktop *.AppImage *"])
        .or_else(|| run_dialog("kdialog", &["--getopenfilename", "/usr/share/applications", "*.desktop *.AppImage *"]))
        .or_else(|| run_dialog("yad", &["--file", "--title=Choose application"]))
}

pub fn settings(save: bool) -> Option<String> {
    if save {
        run_dialog("zenity", &["--file-selection", "--save", "--confirm-overwrite", "--filename=Smooth.toml", "--file-filter=Smooth settings | *.toml"])
            .or_else(|| run_dialog("kdialog", &["--getsavefilename", "Smooth.toml", "*.toml"]))
            .or_else(|| run_dialog("yad", &["--file", "--save", "--confirm-overwrite", "--filename=Smooth.toml"]))
    } else {
        run_dialog("zenity", &["--file-selection", "--title=Import settings", "--file-filter=Smooth settings | *.toml"])
            .or_else(|| run_dialog("kdialog", &["--getopenfilename", ".", "*.toml"]))
            .or_else(|| run_dialog("yad", &["--file", "--title=Import settings"]))
    }
}

pub fn colour(link: &Link) {
    let link = link.clone();
    smooth_platform::util::thread("picker", move || {
        let Some((conn, screen_num)) = RustConnection::connect(None).ok() else {
            link.send(Msg::Picked(None));
            return;
        };
        let root = conn.setup().roots[screen_num].root;
        // Build standard X11 crosshair cursor (`XC_crosshair = 34` from the `"cursor"` font).
        let (cursor_font, cursor_id) = (|| -> Option<(u32, u32)> {
            let font = conn.generate_id().ok()?;
            let cur = conn.generate_id().ok()?;
            conn.open_font(font, b"cursor").ok()?;
            conn.create_glyph_cursor(cur, font, font, 34, 35, 0, 0, 0, 0xffff, 0xffff, 0xffff).ok()?;
            Some((font, cur))
        })()
        .unwrap_or((0, 0));

        let min = conn.setup().min_keycode;
        let max = conn.setup().max_keycode;
        let esc_kc = conn
            .get_keyboard_mapping(min, max - min + 1)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|m| {
                let kpk = m.keysyms_per_keycode as usize;
                (0..=(max - min) as usize).find_map(|i| {
                    (0..kpk)
                        .any(|j| m.keysyms.get(i * kpk + j).copied() == Some(0xff1b))
                        .then_some(min + i as u8)
                })
            })
            .unwrap_or(9);

        let _ = xproto::grab_pointer(
            &conn,
            false,
            root,
            xproto::EventMask::BUTTON_PRESS | xproto::EventMask::POINTER_MOTION,
            xproto::GrabMode::ASYNC,
            xproto::GrabMode::ASYNC,
            0u32,
            cursor_id,
            x11rb::CURRENT_TIME,
        );
        let _ = xproto::grab_keyboard(
            &conn,
            false,
            root,
            x11rb::CURRENT_TIME,
            xproto::GrabMode::ASYNC,
            xproto::GrabMode::ASYNC,
        );
        let _ = conn.flush();

        let sample = |conn: &RustConnection, x: i16, y: i16| -> Color {
            if let Ok(Ok(img)) = conn.get_image(ImageFormat::Z_PIXMAP, root, x, y, 1, 1, !0).map(|c| c.reply()) {
                if img.data.len() >= 3 {
                    let b = img.data[0] as u32;
                    let g = img.data[1] as u32;
                    let r = img.data[2] as u32;
                    return rgb((r << 16) | (g << 8) | b);
                }
            }
            Color::WHITE
        };
        let cleanup = |conn: &RustConnection| {
            let _ = xproto::ungrab_keyboard(conn, x11rb::CURRENT_TIME);
            let _ = xproto::ungrab_pointer(conn, x11rb::CURRENT_TIME);
            if cursor_id != 0 {
                let _ = conn.free_cursor(cursor_id);
            }
            if cursor_font != 0 {
                let _ = conn.close_font(cursor_font);
            }
            let _ = conn.flush();
        };

        while let Ok(ev) = conn.wait_for_event() {
            match ev {
                x11rb::protocol::Event::MotionNotify(m) => {
                    let c = sample(&conn, m.root_x, m.root_y);
                    link.send(Msg::Picked(Some((c, m.root_x as i32, m.root_y as i32, false))));
                }
                x11rb::protocol::Event::KeyPress(k) if k.detail == esc_kc => {
                    cleanup(&conn);
                    link.send(Msg::Picked(None));
                    return;
                }
                x11rb::protocol::Event::ButtonPress(b) => {
                    cleanup(&conn);
                    if b.detail == 1 {
                        let c = sample(&conn, b.root_x, b.root_y);
                        link.send(Msg::Picked(Some((c, b.root_x as i32, b.root_y as i32, true))));
                    } else {
                        link.send(Msg::Picked(None));
                    }
                    return;
                }
                _ => {}
            }
        }
        cleanup(&conn);
        link.send(Msg::Picked(None));
    });
}
