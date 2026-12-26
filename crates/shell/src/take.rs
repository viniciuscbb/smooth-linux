//! Native X11 XDND v5 drag source: drags screenshots, files, and text out of the pill or clipboard
//! history directly into any X11 application (browsers, Telegram, Discord, Nautilus, Electron, GIMP, etc.).
use crate::jobs::{Link, Msg};
use crate::win;
use std::collections::HashSet;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::shape::{self, SK};
use x11rb::protocol::xproto::{
    self, Atom, AtomEnum, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask,
    GrabMode, GrabStatus, KeyButMask, MapState, PropMode, Property, SelectionNotifyEvent,
    SelectionRequestEvent, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// What is being dragged.
pub enum Load {
    Files(Vec<String>),
    Text(String),
}

/// One of ours is under way, so our own windows do not want it.
pub static OURS: AtomicBool = AtomicBool::new(false);

const XDND_VERSION: u32 = 5;
const XC_HAND2: u16 = 60;

struct Atoms {
    xdnd_aware: Atom,
    xdnd_proxy: Atom,
    xdnd_selection: Atom,
    xdnd_enter: Atom,
    xdnd_position: Atom,
    xdnd_status: Atom,
    xdnd_leave: Atom,
    xdnd_drop: Atom,
    xdnd_finished: Atom,
    xdnd_type_list: Atom,
    xdnd_action_copy: Atom,
    targets: Atom,
    timestamp: Atom,
    incr: Atom,
    text_uri_list: Atom,
    gnome_copied: Atom,
    image_png: Atom,
    image_jpeg: Atom,
    utf8_string: Atom,
    text_plain_utf8: Atom,
    text_plain: Atom,
    string: Atom,
    net_wm_pid: Atom,
    stamp: Atom,
}

impl Atoms {
    fn intern_all(conn: &RustConnection) -> Option<Self> {
        let a = |name: &[u8]| conn.intern_atom(false, name).ok()?.reply().ok().map(|r| r.atom);
        Some(Self {
            xdnd_aware: a(b"XdndAware")?,
            xdnd_proxy: a(b"XdndProxy")?,
            xdnd_selection: a(b"XdndSelection")?,
            xdnd_enter: a(b"XdndEnter")?,
            xdnd_position: a(b"XdndPosition")?,
            xdnd_status: a(b"XdndStatus")?,
            xdnd_leave: a(b"XdndLeave")?,
            xdnd_drop: a(b"XdndDrop")?,
            xdnd_finished: a(b"XdndFinished")?,
            xdnd_type_list: a(b"XdndTypeList")?,
            xdnd_action_copy: a(b"XdndActionCopy")?,
            targets: a(b"TARGETS")?,
            timestamp: a(b"TIMESTAMP")?,
            incr: a(b"INCR")?,
            text_uri_list: a(b"text/uri-list")?,
            gnome_copied: a(b"x-special/gnome-copied-files")?,
            image_png: a(b"image/png")?,
            image_jpeg: a(b"image/jpeg")?,
            utf8_string: a(b"UTF8_STRING")?,
            text_plain_utf8: a(b"text/plain;charset=utf-8")?,
            text_plain: a(b"text/plain")?,
            string: AtomEnum::STRING.into(),
            net_wm_pid: a(b"_NET_WM_PID")?,
            stamp: a(b"_SMOOTH_XDND_STAMP")?,
        })
    }
}

struct PreparedPayload {
    uri_list: Option<Vec<u8>>,
    gnome_copied: Option<Vec<u8>>,
    png_bytes: Option<Vec<u8>>,
    jpeg_bytes: Option<Vec<u8>>,
    plain_text: Vec<u8>,
}

impl PreparedPayload {
    fn from_load(load: Load) -> Option<Self> {
        match load {
            Load::Files(paths) => {
                let paths: Vec<String> = paths.into_iter().filter(|p| !p.is_empty()).collect();
                if paths.is_empty() {
                    return None;
                }
                let uris: Vec<String> = paths.iter().map(|p| file_uri(p)).collect();
                let uri_list = format!("{}\r\n", uris.join("\r\n")).into_bytes();
                let gnome_copied = format!("copy\n{}", uris.join("\n")).into_bytes();
                let plain_text = paths.join("\n").into_bytes();
                let mut png_bytes = None;
                let mut jpeg_bytes = None;
                if paths.len() == 1 {
                    let low = paths[0].to_ascii_lowercase();
                    if low.ends_with(".png") {
                        png_bytes = std::fs::read(&paths[0]).ok();
                    } else if low.ends_with(".jpg") || low.ends_with(".jpeg") {
                        jpeg_bytes = std::fs::read(&paths[0]).ok();
                    }
                }
                Some(Self {
                    uri_list: Some(uri_list),
                    gnome_copied: Some(gnome_copied),
                    png_bytes,
                    jpeg_bytes,
                    plain_text,
                })
            }
            Load::Text(t) => Some(Self {
                uri_list: None,
                gnome_copied: None,
                png_bytes: None,
                jpeg_bytes: None,
                plain_text: t.into_bytes(),
            }),
        }
    }

    fn offered(&self, a: &Atoms) -> Vec<Atom> {
        let mut out = Vec::with_capacity(8);
        if self.uri_list.is_some() {
            out.push(a.text_uri_list);
        }
        if self.gnome_copied.is_some() {
            out.push(a.gnome_copied);
        }
        if self.png_bytes.is_some() {
            out.push(a.image_png);
        }
        if self.jpeg_bytes.is_some() {
            out.push(a.image_jpeg);
        }
        out.push(a.utf8_string);
        out.push(a.text_plain_utf8);
        out.push(a.text_plain);
        out.push(a.string);
        out
    }

    fn bytes_for(&self, a: &Atoms, target: Atom) -> Option<&[u8]> {
        if target == a.text_uri_list {
            self.uri_list.as_deref()
        } else if target == a.gnome_copied {
            self.gnome_copied.as_deref()
        } else if target == a.image_png {
            self.png_bytes.as_deref()
        } else if target == a.image_jpeg {
            self.jpeg_bytes.as_deref()
        } else if target == a.utf8_string || target == a.text_plain_utf8 || target == a.text_plain || target == a.string {
            Some(&self.plain_text)
        } else {
            None
        }
    }
}

/// Convert a local filesystem path into an RFC 3986 `file://` URI for XDND `text/uri-list`.
pub(crate) fn file_uri(path: &str) -> String {
    let mut out = String::from("file://");
    out.reserve(path.len() + 16);
    if !path.starts_with('/') {
        out.push('/');
    }
    for &b in path.as_bytes() {
        let keep = b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'.' | b'_' | b'~');
        if keep {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

#[derive(Clone, Copy, Debug)]
struct Target {
    win: u32,
    proxy: u32,
    version: u32,
    accepted: bool,
    waiting_status: bool,
    status_since: Instant,
    pending_pos: Option<(i16, i16, u32)>,
    last_time: u32,
}

struct IncrTransfer {
    requestor: u32,
    property: Atom,
    target_atom: Atom,
    data: Vec<u8>,
    offset: usize,
    chunk_size: usize,
}

/// Begin dragging while the left mouse button is held down.
/// Replies asynchronously with `Msg::Dragged` on motion and `Msg::Taken(accepted)` on drop/cancel.
pub fn start(link: &Link, load: Load) -> bool {
    if std::env::var_os("DISPLAY").is_none() {
        return false;
    }
    let Some(payload) = PreparedPayload::from_load(load) else {
        return false;
    };
    if OURS.swap(true, Relaxed) {
        return false;
    }
    // Release the main X11 connection's implicit passive button grab so our XDND connection
    // can immediately grab the pointer across all screens and windows.
    win::ungrab_pointer();
    let link = link.clone();
    let ok = std::thread::Builder::new()
        .name("drag".into())
        .spawn(move || {
            let dropped = run_xdnd(&link, &payload);
            OURS.store(false, Relaxed);
            link.send(Msg::Taken(dropped));
        })
        .is_ok();
    if !ok {
        OURS.store(false, Relaxed);
    }
    ok
}

fn poll_x(conn: &RustConnection, timeout_ms: i32) {
    let mut pfd = libc::pollfd {
        fd: conn.stream().as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    unsafe {
        libc::poll(&mut pfd, 1, timeout_ms.max(0));
    }
}

fn server_timestamp(conn: &RustConnection, win: u32, stamp_atom: Atom) -> u32 {
    let _ = conn.change_property8(PropMode::APPEND, win, stamp_atom, AtomEnum::STRING, &[]);
    let _ = conn.flush();
    let deadline = Instant::now() + Duration::from_millis(80);
    while Instant::now() < deadline {
        while let Ok(Some(ev)) = conn.poll_for_event() {
            if let Event::PropertyNotify(p) = ev {
                if p.window == win && p.atom == stamp_atom {
                    return p.time;
                }
            }
        }
        poll_x(conn, 10);
    }
    x11rb::CURRENT_TIME
}

fn make_drag_cursor(conn: &RustConnection) -> u32 {
    let Ok(font) = conn.generate_id() else { return x11rb::NONE };
    if conn.open_font(font, b"cursor").is_err() {
        return x11rb::NONE;
    }
    let Ok(cursor) = conn.generate_id() else {
        let _ = conn.close_font(font);
        return x11rb::NONE;
    };
    let ok = conn
        .create_glyph_cursor(cursor, font, font, XC_HAND2, XC_HAND2 + 1, 0, 0, 0, 0xFFFF, 0xFFFF, 0xFFFF)
        .is_ok();
    let _ = conn.close_font(font);
    if ok { cursor } else { x11rb::NONE }
}

fn prop_u32_first(conn: &RustConnection, win: u32, prop: Atom) -> Option<u32> {
    conn.get_property(false, win, prop, AtomEnum::ANY, 0, 4)
        .ok()?
        .reply()
        .ok()?
        .value32()?
        .next()
}

fn xdnd_info(conn: &RustConnection, a: &Atoms, win: u32) -> Option<(u32, u32, u32)> {
    if let Some(proxy) = prop_u32_first(conn, win, a.xdnd_proxy).filter(|&p| p != 0) {
        if prop_u32_first(conn, proxy, a.xdnd_proxy) == Some(proxy) {
            if let Some(ver) = prop_u32_first(conn, proxy, a.xdnd_aware).filter(|&v| v >= 3) {
                return Some((win, proxy, ver.min(XDND_VERSION)));
            }
        }
    }
    let ver = prop_u32_first(conn, win, a.xdnd_aware)?;
    (ver >= 3).then_some((win, win, ver.min(XDND_VERSION)))
}

fn point_inside_input_shape(conn: &RustConnection, win: u32, lx: i16, ly: i16) -> bool {
    let Ok(Ok(r)) = shape::get_rectangles(conn, win, SK::INPUT).map(|c| c.reply()) else {
        return true;
    };
    if r.rectangles.is_empty() {
        return false;
    }
    r.rectangles.iter().any(|rc| {
        lx >= rc.x
            && ly >= rc.y
            && (lx as i32) < (rc.x as i32 + rc.width as i32)
            && (ly as i32) < (rc.y as i32 + rc.height as i32)
    })
}

fn find_xdnd_descendant(conn: &RustConnection, a: &Atoms, win: u32, lx: i16, ly: i16, depth: u8) -> Option<(u32, u32, u32)> {
    if let Some(hit) = xdnd_info(conn, a, win) {
        return Some(hit);
    }
    if depth == 0 {
        return None;
    }
    let tree = conn.query_tree(win).ok()?.reply().ok()?;
    for &child in tree.children.iter().rev() {
        let Ok(Ok(attr)) = conn.get_window_attributes(child).map(|c| c.reply()) else { continue };
        if attr.map_state != MapState::VIEWABLE || attr.class == WindowClass::INPUT_ONLY {
            continue;
        }
        let Ok(Ok(g)) = conn.get_geometry(child).map(|c| c.reply()) else { continue };
        let cx = lx - g.x;
        let cy = ly - g.y;
        if cx < 0 || cy < 0 || cx >= g.width as i16 || cy >= g.height as i16 {
            continue;
        }
        if let Some(hit) = find_xdnd_descendant(conn, a, child, cx, cy, depth - 1) {
            return Some(hit);
        }
    }
    None
}

fn find_xdnd_target(
    conn: &RustConnection,
    root: u32,
    src_win: u32,
    a: &Atoms,
    my_pid: u32,
    own_wins: &mut HashSet<u32>,
    rx: i16,
    ry: i16,
) -> Option<(u32, u32, u32)> {
    let tree = conn.query_tree(root).ok()?.reply().ok()?;
    for &wid in tree.children.iter().rev() {
        if wid == src_win || own_wins.contains(&wid) {
            continue;
        }
        let Ok(Ok(attr)) = conn.get_window_attributes(wid).map(|c| c.reply()) else { continue };
        if attr.map_state != MapState::VIEWABLE || attr.class == WindowClass::INPUT_ONLY {
            continue;
        }
        let Ok(Ok(g)) = conn.get_geometry(wid).map(|c| c.reply()) else { continue };
        let lx = rx - g.x;
        let ly = ry - g.y;
        if lx < 0 || ly < 0 || lx >= g.width as i16 || ly >= g.height as i16 {
            continue;
        }
        if prop_u32_first(conn, wid, a.net_wm_pid) == Some(my_pid) {
            own_wins.insert(wid);
            continue;
        }
        if !point_inside_input_shape(conn, wid, lx, ly) {
            continue;
        }
        return find_xdnd_descendant(conn, a, wid, lx, ly, 6);
    }
    None
}

fn send_xdnd(conn: &RustConnection, dest_win: u32, proxy: u32, kind: Atom, data: [u32; 5]) {
    let ev = ClientMessageEvent::new(32, dest_win, kind, data);
    let _ = conn.send_event(false, proxy, EventMask::NO_EVENT, ev);
    let _ = conn.flush();
}

fn send_enter(conn: &RustConnection, src_win: u32, a: &Atoms, t: &Target, offered: &[Atom]) {
    let flags = (t.version << 24) | u32::from(offered.len() > 3);
    let data = [
        src_win,
        flags,
        offered.first().copied().unwrap_or(0),
        offered.get(1).copied().unwrap_or(0),
        offered.get(2).copied().unwrap_or(0),
    ];
    send_xdnd(conn, t.win, t.proxy, a.xdnd_enter, data);
}

fn send_position(conn: &RustConnection, src_win: u32, a: &Atoms, t: &mut Target, rx: i16, ry: i16, time: u32) {
    let packed = ((rx.max(0) as u32) << 16) | (ry.max(0) as u32 & 0xFFFF);
    send_xdnd(conn, t.win, t.proxy, a.xdnd_position, [src_win, 0, packed, time, a.xdnd_action_copy]);
    t.waiting_status = true;
    t.status_since = Instant::now();
    t.pending_pos = None;
    if time != 0 {
        t.last_time = time;
    }
}

fn send_leave(conn: &RustConnection, src_win: u32, a: &Atoms, t: &Target) {
    send_xdnd(conn, t.win, t.proxy, a.xdnd_leave, [src_win, 0, 0, 0, 0]);
}

fn send_drop(conn: &RustConnection, src_win: u32, a: &Atoms, t: &Target) {
    send_xdnd(conn, t.win, t.proxy, a.xdnd_drop, [src_win, 0, t.last_time, 0, 0]);
}

#[allow(clippy::too_many_arguments)]
fn handle_selection_request(
    conn: &RustConnection,
    a: &Atoms,
    payload: &PreparedPayload,
    offered: &[Atom],
    sel_time: u32,
    max_direct: usize,
    req: &SelectionRequestEvent,
    incrs: &mut Vec<IncrTransfer>,
    served_data: &mut bool,
) {
    if req.selection != a.xdnd_selection {
        return;
    }
    let prop = if req.property == 0 { req.target } else { req.property };
    let mut written = false;

    if req.target == a.targets {
        let mut list = Vec::with_capacity(offered.len() + 2);
        list.push(a.targets);
        list.push(a.timestamp);
        list.extend_from_slice(offered);
        written = conn
            .change_property32(PropMode::REPLACE, req.requestor, prop, AtomEnum::ATOM, &list)
            .is_ok();
    } else if req.target == a.timestamp {
        written = conn
            .change_property32(PropMode::REPLACE, req.requestor, prop, AtomEnum::INTEGER, &[sel_time])
            .is_ok();
    } else if let Some(bytes) = payload.bytes_for(a, req.target) {
        if bytes.len() <= max_direct {
            written = conn
                .change_property8(PropMode::REPLACE, req.requestor, prop, req.target, bytes)
                .is_ok();
            if written {
                *served_data = true;
            }
        } else {
            let _ = conn.change_window_attributes(
                req.requestor,
                &xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            );
            let total = bytes.len().min(u32::MAX as usize) as u32;
            written = conn
                .change_property32(PropMode::REPLACE, req.requestor, prop, a.incr, &[total])
                .is_ok();
            if written {
                *served_data = true;
                incrs.push(IncrTransfer {
                    requestor: req.requestor,
                    property: prop,
                    target_atom: req.target,
                    data: bytes.to_vec(),
                    offset: 0,
                    chunk_size: max_direct.clamp(65_536, 262_144),
                });
            }
        }
    }

    let notify = SelectionNotifyEvent {
        response_type: xproto::SELECTION_NOTIFY_EVENT,
        sequence: 0,
        time: req.time,
        requestor: req.requestor,
        selection: req.selection,
        target: req.target,
        property: if written { prop } else { x11rb::NONE },
    };
    let _ = conn.send_event(false, req.requestor, EventMask::NO_EVENT, notify);
    let _ = conn.flush();
}

fn advance_incr(conn: &RustConnection, incrs: &mut Vec<IncrTransfer>, win: u32, atom: Atom) -> bool {
    let Some(idx) = incrs.iter().position(|t| t.requestor == win && t.property == atom) else {
        return false;
    };
    let done = {
        let tr = &mut incrs[idx];
        if tr.offset >= tr.data.len() {
            let _ = conn.change_property8(PropMode::REPLACE, tr.requestor, tr.property, tr.target_atom, &[]);
            true
        } else {
            let end = (tr.offset + tr.chunk_size).min(tr.data.len());
            let _ = conn.change_property8(
                PropMode::REPLACE,
                tr.requestor,
                tr.property,
                tr.target_atom,
                &tr.data[tr.offset..end],
            );
            tr.offset = end;
            false
        }
    };
    let _ = conn.flush();
    if done {
        incrs.remove(idx);
    }
    true
}

fn run_xdnd(link: &Link, payload: &PreparedPayload) -> bool {
    let Ok((conn, screen_num)) = RustConnection::connect(None) else { return false };
    let root = conn.setup().roots[screen_num].root;
    let Some(a) = Atoms::intern_all(&conn) else { return false };
    let Ok(src_win) = conn.generate_id() else { return false };
    let aux = CreateWindowAux::new()
        .override_redirect(1)
        .event_mask(EventMask::PROPERTY_CHANGE);
    if conn
        .create_window(0, src_win, root, -10, -10, 1, 1, 0, WindowClass::INPUT_OUTPUT, 0, &aux)
        .is_err()
    {
        return false;
    }
    let offered = payload.offered(&a);
    let _ = conn.change_property32(PropMode::REPLACE, src_win, a.xdnd_type_list, AtomEnum::ATOM, &offered);
    let sel_time = server_timestamp(&conn, src_win, a.stamp);
    let _ = conn.set_selection_owner(src_win, a.xdnd_selection, sel_time);
    let _ = conn.flush();

    let cursor = make_drag_cursor(&conn);
    let mut grabbed = false;
    for _ in 0..3 {
        let mask = EventMask::POINTER_MOTION | EventMask::BUTTON_RELEASE | EventMask::BUTTON_PRESS;
        if let Ok(Ok(r)) = conn
            .grab_pointer(false, root, mask, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, cursor, x11rb::CURRENT_TIME)
            .map(|c| c.reply())
        {
            if r.status == GrabStatus::SUCCESS {
                grabbed = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    if !grabbed {
        let _ = conn.destroy_window(src_win);
        if cursor != x11rb::NONE {
            let _ = conn.free_cursor(cursor);
        }
        let _ = conn.flush();
        return false;
    }

    // Confirm left mouse button is still pressed after acquiring the grab.
    let initial = conn.query_pointer(root).ok().and_then(|c| c.reply().ok());
    if initial.as_ref().is_some_and(|q| !q.mask.contains(KeyButMask::BUTTON1)) {
        let _ = conn.ungrab_pointer(x11rb::CURRENT_TIME);
        let _ = conn.destroy_window(src_win);
        if cursor != x11rb::NONE {
            let _ = conn.free_cursor(cursor);
        }
        let _ = conn.flush();
        return false;
    }

    let max_direct = (conn.maximum_request_bytes() / 2).clamp(65_536, 4 * 1024 * 1024);
    let my_pid = std::process::id();
    let mut own_wins: HashSet<u32> = HashSet::new();
    let mut target: Option<Target> = None;
    let mut incrs: Vec<IncrTransfer> = Vec::new();
    let mut served_data = false;
    let mut last_drag_msg = Instant::now() - Duration::from_secs(1);
    let mut last_lookup = Instant::now() - Duration::from_secs(1);
    let mut last_pos = initial.map_or((0i16, 0i16), |q| (q.root_x, q.root_y));
    let mut last_time = sel_time;
    let mut cancelled = false;
    let mut released = false;

    link.send(Msg::Dragged);

    let update_pointer = |conn: &RustConnection,
                          rx: i16,
                          ry: i16,
                          time: u32,
                          target: &mut Option<Target>,
                          own_wins: &mut HashSet<u32>,
                          last_lookup: &mut Instant| {
        if last_lookup.elapsed() >= Duration::from_millis(18) || target.is_none() {
            *last_lookup = Instant::now();
            let hit = find_xdnd_target(conn, root, src_win, &a, my_pid, own_wins, rx, ry);
            let same = match (target.as_ref(), hit) {
                (Some(cur), Some((w, p, _))) => cur.win == w && cur.proxy == p,
                (None, None) => true,
                _ => false,
            };
            if !same {
                if let Some(old) = target.take() {
                    send_leave(conn, src_win, &a, &old);
                }
                if let Some((w, p, ver)) = hit {
                    let mut t = Target {
                        win: w,
                        proxy: p,
                        version: ver,
                        accepted: false,
                        waiting_status: false,
                        status_since: Instant::now(),
                        pending_pos: None,
                        last_time: time,
                    };
                    send_enter(conn, src_win, &a, &t, &offered);
                    send_position(conn, src_win, &a, &mut t, rx, ry, time);
                    *target = Some(t);
                }
                return;
            }
        }
        if let Some(t) = target.as_mut() {
            if !t.waiting_status || t.status_since.elapsed() >= Duration::from_millis(120) {
                send_position(conn, src_win, &a, t, rx, ry, time);
            } else {
                t.pending_pos = Some((rx, ry, time));
            }
        }
    };

    // Prime initial target under cursor right away.
    update_pointer(&conn, last_pos.0, last_pos.1, sel_time, &mut target, &mut own_wins, &mut last_lookup);

    while !released && !cancelled {
        let mut latest_motion: Option<(i16, i16, u32)> = None;
        while let Ok(Some(ev)) = conn.poll_for_event() {
            match ev {
                Event::MotionNotify(m) => {
                    latest_motion = Some((m.root_x, m.root_y, m.time));
                    last_pos = (m.root_x, m.root_y);
                    if m.time != 0 {
                        last_time = m.time;
                    }
                }
                Event::ButtonRelease(b) if b.detail == 1 => {
                    last_pos = (b.root_x, b.root_y);
                    if b.time != 0 {
                        last_time = b.time;
                    }
                    released = true;
                    break;
                }
                Event::ButtonPress(b) if b.detail != 1 => {
                    cancelled = true;
                    break;
                }
                Event::ClientMessage(cm) if cm.type_ == a.xdnd_status => {
                    let d = cm.data.as_data32();
                    if let Some(t) = target.as_mut().filter(|t| t.win == d[0] || t.proxy == d[0]) {
                        t.accepted = (d[1] & 1) != 0;
                        t.waiting_status = false;
                        if let Some((px, py, pt)) = t.pending_pos.take() {
                            send_position(&conn, src_win, &a, t, px, py, pt);
                        }
                    }
                }
                Event::SelectionRequest(req) => {
                    handle_selection_request(&conn, &a, payload, &offered, sel_time, max_direct, &req, &mut incrs, &mut served_data);
                }
                Event::PropertyNotify(p) if p.state == Property::DELETE => {
                    advance_incr(&conn, &mut incrs, p.window, p.atom);
                }
                _ => {}
            }
        }
        if let Some((rx, ry, t)) = latest_motion {
            if last_drag_msg.elapsed() >= Duration::from_millis(8) {
                last_drag_msg = Instant::now();
                link.send(Msg::Dragged);
            }
            if !released && !cancelled {
                update_pointer(&conn, rx, ry, t, &mut target, &mut own_wins, &mut last_lookup);
            }
        }
        if !released && !cancelled {
            if smooth_platform::util::pressed(0x1B) {
                cancelled = true;
                break;
            }
            poll_x(&conn, 12);
        }
    }

    // Release pointer grab immediately so the desktop and target app stay responsive.
    let _ = conn.ungrab_pointer(x11rb::CURRENT_TIME);
    let _ = conn.flush();

    // Make sure our target matches the exact release coordinates.
    if released && !cancelled {
        last_lookup = Instant::now() - Duration::from_secs(1);
        update_pointer(&conn, last_pos.0, last_pos.1, last_time, &mut target, &mut own_wins, &mut last_lookup);
        if target.as_ref().is_some_and(|t| t.waiting_status) {
            let wait_until = Instant::now() + Duration::from_millis(80);
            while Instant::now() < wait_until && target.as_ref().is_some_and(|t| t.waiting_status) {
                while let Ok(Some(ev)) = conn.poll_for_event() {
                    match ev {
                        Event::ClientMessage(cm) if cm.type_ == a.xdnd_status => {
                            let d = cm.data.as_data32();
                            if let Some(t) = target.as_mut().filter(|t| t.win == d[0] || t.proxy == d[0]) {
                                t.accepted = (d[1] & 1) != 0;
                                t.waiting_status = false;
                            }
                        }
                        Event::SelectionRequest(req) => {
                            handle_selection_request(&conn, &a, payload, &offered, sel_time, max_direct, &req, &mut incrs, &mut served_data);
                        }
                        Event::PropertyNotify(p) if p.state == Property::DELETE => {
                            advance_incr(&conn, &mut incrs, p.window, p.atom);
                        }
                        _ => {}
                    }
                }
                if target.as_ref().is_some_and(|t| t.waiting_status) {
                    poll_x(&conn, 10);
                }
            }
        }
    }

    let mut dropped = false;
    if released && !cancelled {
        if let Some(mut t) = target.take() {
            if t.accepted {
                if last_time != 0 {
                    t.last_time = last_time;
                }
                send_drop(&conn, src_win, &a, &t);
                let mut deadline = Instant::now() + Duration::from_secs(3);
                let mut last_served: Option<Instant> = None;
                let mut finished = false;
                while !finished && Instant::now() < deadline {
                    while let Ok(Some(ev)) = conn.poll_for_event() {
                        match ev {
                            Event::SelectionRequest(req) => {
                                let was = served_data;
                                handle_selection_request(&conn, &a, payload, &offered, sel_time, max_direct, &req, &mut incrs, &mut served_data);
                                if served_data && !was || served_data {
                                    last_served = Some(Instant::now());
                                }
                                deadline = Instant::now() + Duration::from_secs(2);
                            }
                            Event::PropertyNotify(p) if p.state == Property::DELETE => {
                                if advance_incr(&conn, &mut incrs, p.window, p.atom) {
                                    last_served = Some(Instant::now());
                                    deadline = Instant::now() + Duration::from_secs(2);
                                }
                            }
                            Event::ClientMessage(cm) if cm.type_ == a.xdnd_finished => {
                                let d = cm.data.as_data32();
                                if d[0] == t.win || d[0] == t.proxy {
                                    // XDND v5 bit 0 of data[1] indicates acceptance; v3/v4 targets leave it 0.
                                    dropped = (d[1] & 1) != 0 || served_data;
                                    finished = true;
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    if !finished {
                        // Fallback for apps that read XdndSelection without sending XdndFinished.
                        if served_data && incrs.is_empty() && last_served.is_some_and(|s| s.elapsed() >= Duration::from_millis(400)) {
                            dropped = true;
                            break;
                        }
                        poll_x(&conn, 16);
                    }
                }
            } else {
                send_leave(&conn, src_win, &a, &t);
            }
        }
    } else if let Some(t) = target.take() {
        send_leave(&conn, src_win, &a, &t);
    }

    let _ = conn.destroy_window(src_win);
    if cursor != x11rb::NONE {
        let _ = conn.free_cursor(cursor);
    }
    let _ = conn.flush();
    dropped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uri_percent_encodes_spaces_and_special_chars() {
        assert_eq!(file_uri("/home/vini/shot.png"), "file:///home/vini/shot.png");
        assert_eq!(
            file_uri("/home/vini/Captura de tela #1 (2026).png"),
            "file:///home/vini/Captura%20de%20tela%20%231%20%282026%29.png"
        );
        assert_eq!(file_uri("/tmp/ação.png"), "file:///tmp/a%C3%A7%C3%A3o.png");
    }

    #[test]
    fn prepared_payload_builds_uri_list_and_gnome_format() {
        let p = PreparedPayload::from_load(Load::Files(vec!["/tmp/my shot.png".into()])).unwrap();
        assert_eq!(p.uri_list.as_deref(), Some(b"file:///tmp/my%20shot.png\r\n".as_slice()));
        assert_eq!(p.gnome_copied.as_deref(), Some(b"copy\nfile:///tmp/my%20shot.png".as_slice()));
        assert_eq!(p.plain_text, b"/tmp/my shot.png");
    }
}
