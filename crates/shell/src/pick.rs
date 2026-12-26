//! File picker (via `zenity` if available) and X11 eyedropper colour picker (`get_image` 1×1 on root).
use crate::jobs::{Link, Msg};
use smooth_core::color::{rgb, Color};
use std::process::{Command, Stdio};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{self, ConnectionExt as _, ImageFormat};
use x11rb::rust_connection::RustConnection;

pub fn file() -> Option<String> {
    let out = Command::new("zenity")
        .args(["--file-selection", "--title=Choose image", "--file-filter=Images | *.png *.jpg *.jpeg *.webp *.svg"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

pub fn colour(link: &Link) {
    let link = link.clone();
    smooth_platform::util::thread("picker", move || {
        let Some((conn, screen_num)) = RustConnection::connect(None).ok() else {
            link.send(Msg::Picked(None));
            return;
        };
        let root = conn.setup().roots[screen_num].root;
        let _ = xproto::grab_pointer(
            &conn,
            false,
            root,
            xproto::EventMask::BUTTON_PRESS | xproto::EventMask::POINTER_MOTION,
            xproto::GrabMode::ASYNC,
            xproto::GrabMode::ASYNC,
            0u32,
            0u32,
            x11rb::CURRENT_TIME,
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
        while let Ok(ev) = conn.wait_for_event() {
            match ev {
                x11rb::protocol::Event::MotionNotify(m) => {
                    let c = sample(&conn, m.root_x, m.root_y);
                    link.send(Msg::Picked(Some((c, m.root_x as i32, m.root_y as i32, false))));
                }
                x11rb::protocol::Event::ButtonPress(b) => {
                    let _ = xproto::ungrab_pointer(&conn, x11rb::CURRENT_TIME);
                    let _ = conn.flush();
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
        let _ = xproto::ungrab_pointer(&conn, x11rb::CURRENT_TIME);
        link.send(Msg::Picked(None));
    });
}
