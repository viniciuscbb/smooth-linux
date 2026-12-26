//! X11 ARGB32 window management, XShape click-through regions, MIT-SHM zero-copy presentation,
//! XFixes clipboard selection events, Unix socket IPC, and `poll()`-based event loop.
use smooth_platform::Result;
use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::shape::{self, SK, SO};
use x11rb::protocol::shm;
use x11rb::protocol::xfixes::{self, SelectionEventMask};
use x11rb::protocol::xproto::{
    self, AtomEnum, ColormapAlloc, ConnectionExt as _, CreateWindowAux, EventMask, ImageFormat,
    PropMode, Rectangle, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

#[allow(non_camel_case_types)]
pub mod vk {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct VIRTUAL_KEY(pub u16);
    pub const VK_BACK: VIRTUAL_KEY = VIRTUAL_KEY(0x08);
    pub const VK_TAB: VIRTUAL_KEY = VIRTUAL_KEY(0x09);
    pub const VK_RETURN: VIRTUAL_KEY = VIRTUAL_KEY(0x0D);
    pub const VK_SHIFT: VIRTUAL_KEY = VIRTUAL_KEY(0x10);
    pub const VK_CONTROL: VIRTUAL_KEY = VIRTUAL_KEY(0x11);
    pub const VK_MENU: VIRTUAL_KEY = VIRTUAL_KEY(0x12);
    pub const VK_ESCAPE: VIRTUAL_KEY = VIRTUAL_KEY(0x1B);
    pub const VK_SPACE: VIRTUAL_KEY = VIRTUAL_KEY(0x20);
    pub const VK_PRIOR: VIRTUAL_KEY = VIRTUAL_KEY(0x21);
    pub const VK_NEXT: VIRTUAL_KEY = VIRTUAL_KEY(0x22);
    pub const VK_END: VIRTUAL_KEY = VIRTUAL_KEY(0x23);
    pub const VK_HOME: VIRTUAL_KEY = VIRTUAL_KEY(0x24);
    pub const VK_LEFT: VIRTUAL_KEY = VIRTUAL_KEY(0x25);
    pub const VK_UP: VIRTUAL_KEY = VIRTUAL_KEY(0x26);
    pub const VK_RIGHT: VIRTUAL_KEY = VIRTUAL_KEY(0x27);
    pub const VK_DOWN: VIRTUAL_KEY = VIRTUAL_KEY(0x28);
    pub const VK_INSERT: VIRTUAL_KEY = VIRTUAL_KEY(0x2D);
    pub const VK_DELETE: VIRTUAL_KEY = VIRTUAL_KEY(0x2E);
    pub const VK_0: VIRTUAL_KEY = VIRTUAL_KEY(b'0' as u16);
    pub const VK_1: VIRTUAL_KEY = VIRTUAL_KEY(b'1' as u16);
    pub const VK_9: VIRTUAL_KEY = VIRTUAL_KEY(b'9' as u16);
    pub const VK_A: VIRTUAL_KEY = VIRTUAL_KEY(b'A' as u16);
    pub const VK_C: VIRTUAL_KEY = VIRTUAL_KEY(b'C' as u16);
    pub const VK_D: VIRTUAL_KEY = VIRTUAL_KEY(b'D' as u16);
    pub const VK_E: VIRTUAL_KEY = VIRTUAL_KEY(b'E' as u16);
    pub const VK_G: VIRTUAL_KEY = VIRTUAL_KEY(b'G' as u16);
    pub const VK_I: VIRTUAL_KEY = VIRTUAL_KEY(b'I' as u16);
    pub const VK_L: VIRTUAL_KEY = VIRTUAL_KEY(b'L' as u16);
    pub const VK_M: VIRTUAL_KEY = VIRTUAL_KEY(b'M' as u16);
    pub const VK_P: VIRTUAL_KEY = VIRTUAL_KEY(b'P' as u16);
    pub const VK_R: VIRTUAL_KEY = VIRTUAL_KEY(b'R' as u16);
    pub const VK_S: VIRTUAL_KEY = VIRTUAL_KEY(b'S' as u16);
    pub const VK_V: VIRTUAL_KEY = VIRTUAL_KEY(b'V' as u16);
    pub const VK_X: VIRTUAL_KEY = VIRTUAL_KEY(b'X' as u16);
    pub const VK_APPS: VIRTUAL_KEY = VIRTUAL_KEY(0x5D);
    pub const VK_F10: VIRTUAL_KEY = VIRTUAL_KEY(0x79);
}

pub use vk::VIRTUAL_KEY;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// Composition from an input method (such as Chinese, Japanese or Korean).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ime {
    Preedit(String, usize),
    Commit(String),
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ev {
    Move(isize, i32, i32),
    Leave(isize),
    Press(isize, Button, i32, i32),
    Release(isize, Button, i32, i32),
    Lost,
    Wheel(isize, i32, i32, i32),
    Key(u16),
    Char(char),
    Ime(Ime),
    Active(isize, bool),
    Shell(u32, isize),
    Clipboard,
    Settings(u32),
    Display,
    Resumed,
    Visible(bool),
    Power,
    Strip,
    Explorer,
    Ending,
    Call(Call),
    Drag(isize, Option<(i32, i32)>),
    Drop(isize, Vec<String>, Option<String>),
    Ask(isize, usize, crate::uia::Ask),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    Show = 1,
    Quit = 2,
}

pub const WAKE: u32 = 1;
pub const STRIP: u32 = 2;

thread_local! {
    static TEXT_CURSOR: Cell<bool> = const { Cell::new(false) };
    static MODS: Cell<u16> = const { Cell::new(0) };
    static CAPTURED: Cell<Option<isize>> = const { Cell::new(None) };
}

static QUEUE: OnceLock<Mutex<VecDeque<Ev>>> = OnceLock::new();
fn queue() -> &'static Mutex<VecDeque<Ev>> {
    QUEUE.get_or_init(|| Mutex::new(VecDeque::new()))
}

static WAKE_PIPE: OnceLock<(i32, i32)> = OnceLock::new();
static XCONN: OnceLock<Mutex<Option<XState>>> = OnceLock::new();

struct ShmSlot {
    seg: u32,
    ptr: *mut u8,
    cap: usize,
    last_used: Option<Instant>,
}

unsafe impl Send for ShmSlot {}

impl ShmSlot {
    fn empty() -> Self {
        Self { seg: 0, ptr: std::ptr::null_mut(), cap: 0, last_used: None }
    }
    fn detach(&mut self, conn: &RustConnection) {
        if self.seg != 0 {
            let _ = shm::detach(conn, self.seg);
            self.seg = 0;
        }
        if !self.ptr.is_null() {
            unsafe {
                libc::shmdt(self.ptr as *const libc::c_void);
            }
            self.ptr = std::ptr::null_mut();
        }
        self.cap = 0;
        self.last_used = None;
    }
    fn ensure(&mut self, conn: &RustConnection, bytes: usize) -> bool {
        if self.cap >= bytes && !self.ptr.is_null() && self.seg != 0 {
            return true;
        }
        self.detach(conn);
        let cap = bytes.next_power_of_two().max(262_144);
        let shmid = unsafe { libc::shmget(libc::IPC_PRIVATE, cap, libc::IPC_CREAT | 0o600) };
        if shmid < 0 {
            return false;
        }
        let ptr = unsafe { libc::shmat(shmid, std::ptr::null(), 0) };
        if ptr as isize == -1 {
            unsafe {
                libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
            }
            return false;
        }
        let Ok(seg) = conn.generate_id() else {
            unsafe {
                libc::shmdt(ptr);
                libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
            }
            return false;
        };
        let attached = shm::attach(conn, seg, shmid as u32, true)
            .ok()
            .and_then(|c| c.check().ok())
            .is_some();
        unsafe {
            libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
        }
        if !attached {
            unsafe {
                libc::shmdt(ptr);
            }
            return false;
        }
        self.seg = seg;
        self.ptr = ptr as *mut u8;
        self.cap = cap;
        self.last_used = None;
        true
    }
}

impl Drop for ShmSlot {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                libc::shmdt(self.ptr as *const libc::c_void);
            }
            self.ptr = std::ptr::null_mut();
        }
    }
}

struct XState {
    conn: RustConnection,
    screen_num: usize,
    root: u32,
    depth32: u8,
    visual32: u32,
    colormap32: u32,
    gc_map: std::collections::HashMap<u32, u32>,
    keysyms: Vec<u32>,
    min_kc: u8,
    kpk: usize,
    has_shm: bool,
    shm_slots: [ShmSlot; 2],
    shm_idx: usize,
}

fn wake_pipe() -> (i32, i32) {
    *WAKE_PIPE.get_or_init(|| {
        let mut fds = [0i32; 2];
        unsafe {
            libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC);
        }
        (fds[0], fds[1])
    })
}

pub fn wake() {
    let (_, w) = wake_pipe();
    let b = [1u8];
    unsafe {
        let _ = libc::write(w, b.as_ptr() as _, 1);
    }
}

fn drain_wake() {
    let (r, _) = wake_pipe();
    let mut buf = [0u8; 64];
    loop {
        let n = unsafe { libc::read(r, buf.as_mut_ptr() as _, buf.len()) };
        if n <= 0 {
            break;
        }
    }
}

fn xstate() -> &'static Mutex<Option<XState>> {
    XCONN.get_or_init(|| {
        if std::env::var_os("DISPLAY").is_none() {
            return Mutex::new(None);
        }
        let Ok((conn, screen_num)) = RustConnection::connect(None) else {
            return Mutex::new(None);
        };
        let screen = &conn.setup().roots[screen_num];
        let root = screen.root;
        let mut visual32 = screen.root_visual;
        let mut depth32 = screen.root_depth;
        'find: for d in &screen.allowed_depths {
            if d.depth == 32 {
                for v in &d.visuals {
                    if v.class == xproto::VisualClass::TRUE_COLOR {
                        visual32 = v.visual_id;
                        depth32 = 32;
                        break 'find;
                    }
                }
            }
        }
        let colormap32 = conn.generate_id().unwrap_or(0);
        if depth32 == 32 && colormap32 != 0 {
            let _ = conn.create_colormap(ColormapAlloc::NONE, colormap32, root, visual32);
        }
        let min_kc = conn.setup().min_keycode;
        let max_kc = conn.setup().max_keycode;
        let (keysyms, kpk) = conn
            .get_keyboard_mapping(min_kc, max_kc - min_kc + 1)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| (r.keysyms, r.keysyms_per_keycode as usize))
            .unwrap_or_default();
        let has_shm = shm::query_version(&conn).ok().and_then(|c| c.reply().ok()).is_some();
        if xfixes::query_version(&conn, 5, 0).ok().and_then(|c| c.reply().ok()).is_some() {
            if let Ok(Ok(clip)) = conn.intern_atom(false, b"CLIPBOARD").map(|c| c.reply()) {
                let _ = xfixes::select_selection_input(
                    &conn,
                    root,
                    clip.atom,
                    SelectionEventMask::SET_SELECTION_OWNER,
                );
            }
        }
        let _ = conn.flush();
        Mutex::new(Some(XState {
            conn,
            screen_num,
            root,
            depth32,
            visual32,
            colormap32,
            gc_map: std::collections::HashMap::new(),
            keysyms,
            min_kc,
            kpk,
            has_shm,
            shm_slots: [ShmSlot::empty(), ShmSlot::empty()],
            shm_idx: 0,
        }))
    })
}

fn sock_path() -> PathBuf {
    smooth_platform::util::data_dir().join("smooth.sock")
}

pub fn push(e: Ev) {
    if let Ok(mut q) = queue().lock() {
        if let (Ev::Move(a, ..), Some(Ev::Move(b, ..))) = (&e, q.back()) {
            if a == b {
                q.pop_back();
            }
        }
        q.push_back(e);
    }
    wake();
}

pub fn next() -> Option<Ev> {
    queue().lock().ok()?.pop_front()
}

pub fn cleanup_ipc() {
    let _ = std::fs::remove_file(sock_path());
}

pub fn text_cursor(on: bool) {
    TEXT_CURSOR.set(on);
}

pub fn register() -> Result<()> {
    let _ = wake_pipe();
    // Start single-instance Unix domain socket listener
    let path = sock_path();
    let _ = std::fs::create_dir_all(path.parent().unwrap_or_else(|| std::path::Path::new("/tmp")));
    let _ = std::fs::remove_file(&path);
    if let Ok(listener) = UnixListener::bind(&path) {
        smooth_platform::util::thread("ipc", move || {
            for stream in listener.incoming().flatten() {
                let mut s = stream;
                let mut buf = [0u8; 16];
                if let Ok(n) = s.read(&mut buf) {
                    let msg = &buf[..n];
                    if msg.starts_with(b"quit") {
                        push(Ev::Call(Call::Quit));
                    } else {
                        push(Ev::Call(Call::Show));
                    }
                    let pid = std::process::id().to_string();
                    let _ = s.write_all(pid.as_bytes());
                }
            }
        });
    }
    Ok(())
}

pub fn host() -> Result<isize> {
    Ok(1)
}

pub fn pair(x: i32, y: i32, w: i32, h: i32) -> Result<(isize, isize)> {
    let mut guard = xstate().lock().map_err(|_| "xstate lock failed".to_string())?;
    let Some(xs) = guard.as_mut() else {
        return Err("X11 DISPLAY is not available".into());
    };
    let wid = xs.conn.generate_id().map_err(|e| e.to_string())?;
    let aux = CreateWindowAux::new()
        .background_pixel(0)
        .border_pixel(0)
        .colormap(if xs.depth32 == 32 { xs.colormap32 } else { 0 })
        .override_redirect(1)
        .event_mask(
            EventMask::EXPOSURE
                | EventMask::POINTER_MOTION
                | EventMask::ENTER_WINDOW
                | EventMask::LEAVE_WINDOW
                | EventMask::BUTTON_PRESS
                | EventMask::BUTTON_RELEASE
                | EventMask::KEY_PRESS
                | EventMask::KEY_RELEASE
                | EventMask::FOCUS_CHANGE,
        );
    xs.conn
        .create_window(
            xs.depth32,
            wid,
            xs.root,
            x as i16,
            y as i16,
            w.max(1) as u16,
            h.max(1) as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            xs.visual32,
            &aux,
        )
        .map_err(|e| e.to_string())?;
    // Tag window as dock + skip taskbar/pager
    if let (Ok(Ok(wtype)), Ok(Ok(dock))) = (
        xs.conn.intern_atom(false, b"_NET_WM_WINDOW_TYPE").map(|c| c.reply()),
        xs.conn.intern_atom(false, b"_NET_WM_WINDOW_TYPE_DOCK").map(|c| c.reply()),
    ) {
        let _ = xs.conn.change_property32(PropMode::REPLACE, wid, wtype.atom, AtomEnum::ATOM, &[dock.atom]);
    }
    if let (Ok(Ok(pid_a)), Ok(Ok(class_a))) = (
        xs.conn.intern_atom(false, b"_NET_WM_PID").map(|c| c.reply()),
        xs.conn.intern_atom(false, b"WM_CLASS").map(|c| c.reply()),
    ) {
        let _ = xs.conn.change_property32(PropMode::REPLACE, wid, pid_a.atom, AtomEnum::CARDINAL, &[std::process::id()]);
        let _ = xs.conn.change_property8(PropMode::REPLACE, wid, class_a.atom, AtomEnum::STRING, b"smooth\0Smooth\0");
    }
    let gc = xs.conn.generate_id().map_err(|e| e.to_string())?;
    let _ = xs.conn.create_gc(gc, wid, &xproto::CreateGCAux::new());
    xs.gc_map.insert(wid, gc);
    // Start fully click-through until region() is called with islands/panels.
    let _ = shape::rectangles(&xs.conn, SO::SET, SK::INPUT, xproto::ClipOrdering::UNSORTED, wid, 0, 0, &[]);
    let _ = xs.conn.flush();
    let _ = xs.screen_num;
    Ok((wid as isize, wid as isize))
}

/// Blit premultiplied BGRA framebuffer pixels onto a sub-rectangle `(x, y, w, h)` of an X11 32-bit window.
/// Uses zero-copy MIT-SHM when supported by the X server, falling back transparently to chunked `PutImage`.
pub fn present_rect(win: isize, x: i32, y: i32, w: u32, h: u32, bgra: &[u8]) {
    if win == 0 || w == 0 || h == 0 || bgra.len() < (w * h * 4) as usize {
        return;
    }
    let Ok(mut guard) = xstate().lock() else { return };
    let Some(xs) = guard.as_mut() else { return };
    let wid = win as u32;
    let Some(&gc) = xs.gc_map.get(&wid) else { return };
    if xs.has_shm {
        let bytes = (w as usize) * (h as usize) * 4;
        let idx = xs.shm_idx;
        xs.shm_idx ^= 1;
        let slot = &mut xs.shm_slots[idx];
        if slot.ensure(&xs.conn, bytes) {
            if slot.last_used.is_some_and(|t| t.elapsed() < Duration::from_millis(8)) {
                let _ = xs.conn.sync();
            }
            unsafe {
                std::ptr::copy_nonoverlapping(bgra.as_ptr(), slot.ptr, bytes);
            }
            if shm::put_image(
                &xs.conn,
                wid,
                gc,
                w as u16,
                h as u16,
                0,
                0,
                w as u16,
                h as u16,
                x as i16,
                y as i16,
                xs.depth32,
                u8::from(ImageFormat::Z_PIXMAP),
                false,
                slot.seg,
                0,
            )
            .is_ok()
            {
                slot.last_used = Some(Instant::now());
                let _ = xs.conn.flush();
                return;
            }
        }
        xs.has_shm = false;
    }
    let row_bytes = (w * 4) as usize;
    // Keep each PutImage well below the X11 max request size (~256 KB safe chunk).
    let max_rows = (200_000 / row_bytes.max(1)).max(1) as u32;
    let mut row_y = 0u32;
    while row_y < h {
        let chunk_h = max_rows.min(h - row_y);
        let start = (row_y as usize) * row_bytes;
        let end = ((row_y + chunk_h) as usize) * row_bytes;
        let _ = xs.conn.put_image(
            ImageFormat::Z_PIXMAP,
            wid,
            gc,
            w as u16,
            chunk_h as u16,
            x as i16,
            (y + row_y as i32) as i16,
            0,
            xs.depth32,
            &bgra[start..end],
        );
        row_y += chunk_h;
    }
    let _ = xs.conn.flush();
}

/// Blit premultiplied BGRA framebuffer pixels onto an X11 32-bit window in safe chunks.
pub fn present(win: isize, w: u32, h: u32, bgra: &[u8]) {
    present_rect(win, 0, 0, w, h, bgra);
}

pub fn region(input: isize, boxes: &[(i32, i32, i32, i32, i32)]) {
    let Ok(mut guard) = xstate().lock() else { return };
    let Some(xs) = guard.as_mut() else { return };
    let rects: Vec<Rectangle> = boxes
        .iter()
        .filter(|b| b.2 > b.0 && b.3 > b.1)
        .map(|&(l, t, r, b, _)| Rectangle { x: l as i16, y: t as i16, width: (r - l) as u16, height: (b - t) as u16 })
        .collect();
    let _ = shape::rectangles(&xs.conn, SO::SET, SK::INPUT, xproto::ClipOrdering::UNSORTED, input as u32, 0, 0, &rects);
    let _ = xs.conn.flush();
}

pub fn visible(h: isize, on: bool) {
    if h == 0 {
        return;
    }
    let Ok(mut guard) = xstate().lock() else { return };
    let Some(xs) = guard.as_mut() else { return };
    if on {
        let _ = xs.conn.map_window(h as u32);
    } else {
        let _ = xs.conn.unmap_window(h as u32);
    }
    let _ = xs.conn.flush();
}

pub fn raise(h: isize) {
    if h == 0 {
        return;
    }
    let Ok(mut guard) = xstate().lock() else { return };
    let Some(xs) = guard.as_mut() else { return };
    let _ = xs.conn.configure_window(h as u32, &xproto::ConfigureWindowAux::new().stack_mode(xproto::StackMode::ABOVE));
    let _ = xs.conn.flush();
}

pub fn destroy(h: isize) {
    if h == 0 {
        return;
    }
    let Ok(mut guard) = xstate().lock() else { return };
    let Some(xs) = guard.as_mut() else { return };
    let wid = h as u32;
    if let Some(gc) = xs.gc_map.remove(&wid) {
        let _ = xs.conn.free_gc(gc);
    }
    let _ = xs.conn.destroy_window(wid);
    let _ = xs.conn.flush();
}

pub fn nudge(_h: isize) {
    wake();
}

pub fn captured() -> bool {
    CAPTURED.get().is_some()
}

pub fn capture(h: Option<isize>) {
    CAPTURED.set(h);
}

/// Release any implicit X11 pointer grab held by the main shell connection so another connection
/// (such as the XDND drag-out thread) can cleanly grab the pointer while the mouse button is held.
pub fn ungrab_pointer() {
    CAPTURED.set(None);
    let Ok(mut guard) = xstate().lock() else { return };
    let Some(xs) = guard.as_mut() else { return };
    let _ = xs.conn.ungrab_pointer(x11rb::CURRENT_TIME);
    let _ = xs.conn.sync();
}

pub fn focus(h: isize) {
    if h == 0 {
        return;
    }
    let Ok(mut guard) = xstate().lock() else { return };
    let Some(xs) = guard.as_mut() else { return };
    let _ = xs.conn.set_input_focus(xproto::InputFocus::POINTER_ROOT, h as u32, x11rb::CURRENT_TIME);
    let _ = xs.conn.flush();
}

pub fn held(k: VIRTUAL_KEY) -> bool {
    let m = MODS.get();
    match k {
        vk::VK_SHIFT => m & 0x01 != 0,
        vk::VK_CONTROL => m & 0x04 != 0,
        vk::VK_MENU => m & 0x08 != 0,
        _ => false,
    }
}

pub fn caret(_h: isize, _x: i32, _y: i32, _height: i32) {}

pub fn there() -> bool {
    sock_path().exists()
}

pub fn call(c: Call) -> Option<u32> {
    let mut s = UnixStream::connect(sock_path()).ok()?;
    let msg = match c {
        Call::Quit => b"quit".as_slice(),
        Call::Show => b"show".as_slice(),
    };
    let _ = s.write_all(msg);
    let mut buf = [0u8; 32];
    let n = s.read(&mut buf).ok()?;
    String::from_utf8_lossy(&buf[..n]).trim().parse().ok()
}

fn keysym_to_vk(sym: u32) -> Option<u16> {
    match sym {
        0xff1b => Some(vk::VK_ESCAPE.0),
        0xff0d | 0xff8d => Some(vk::VK_RETURN.0),
        0xff08 => Some(vk::VK_BACK.0),
        0xff09 | 0xfe20 => Some(vk::VK_TAB.0),
        0x0020 => Some(vk::VK_SPACE.0),
        0xff51 => Some(vk::VK_LEFT.0),
        0xff52 => Some(vk::VK_UP.0),
        0xff53 => Some(vk::VK_RIGHT.0),
        0xff54 => Some(vk::VK_DOWN.0),
        0xff50 => Some(vk::VK_HOME.0),
        0xff57 => Some(vk::VK_END.0),
        0xff55 => Some(vk::VK_PRIOR.0),
        0xff56 => Some(vk::VK_NEXT.0),
        0xff63 => Some(vk::VK_INSERT.0),
        0xffff => Some(vk::VK_DELETE.0),
        0xffc7 => Some(vk::VK_F10.0),
        0x0030..=0x0039 => Some(sym as u16),
        0x0061..=0x007a => Some((sym - 32) as u16),
        0x0041..=0x005a => Some(sym as u16),
        _ => None,
    }
}

/// Poll X11 events + wakeup pipe, sleeping cleanly up to `timeout_ms` when idle.
pub fn wait_events(timeout_ms: i32) {
    let (rfd, _) = wake_pipe();
    let xfd = xstate().lock().ok().and_then(|g| g.as_ref().map(|xs| xs.conn.stream().as_raw_fd())).unwrap_or(-1);
    let mut fds = [
        libc::pollfd { fd: rfd, events: libc::POLLIN, revents: 0 },
        libc::pollfd { fd: xfd, events: libc::POLLIN, revents: 0 },
    ];
    let nfds = if xfd >= 0 { 2 } else { 1 };
    unsafe {
        libc::poll(fds.as_mut_ptr(), nfds, timeout_ms.max(0));
    }
    drain_wake();
    pump_x11();
}

pub fn pump_x11() {
    let Ok(mut guard) = xstate().lock() else { return };
    let Some(xs) = guard.as_mut() else { return };
    while let Ok(Some(ev)) = xs.conn.poll_for_event() {
        match ev {
            x11rb::protocol::Event::MotionNotify(m) => {
                MODS.set(m.state.bits());
                push(Ev::Move(m.event as isize, m.event_x as i32, m.event_y as i32));
            }
            x11rb::protocol::Event::EnterNotify(e) => {
                MODS.set(e.state.bits());
                push(Ev::Move(e.event as isize, e.event_x as i32, e.event_y as i32));
            }
            x11rb::protocol::Event::LeaveNotify(l) => {
                push(Ev::Leave(l.event as isize));
            }
            x11rb::protocol::Event::ButtonPress(b) => {
                MODS.set(b.state.bits());
                match b.detail {
                    1 => push(Ev::Press(b.event as isize, Button::Left, b.event_x as i32, b.event_y as i32)),
                    2 => push(Ev::Press(b.event as isize, Button::Middle, b.event_x as i32, b.event_y as i32)),
                    3 => push(Ev::Press(b.event as isize, Button::Right, b.event_x as i32, b.event_y as i32)),
                    4 => push(Ev::Wheel(b.event as isize, 120, b.event_x as i32, b.event_y as i32)),
                    5 => push(Ev::Wheel(b.event as isize, -120, b.event_x as i32, b.event_y as i32)),
                    _ => {}
                }
            }
            x11rb::protocol::Event::ButtonRelease(b) => {
                MODS.set(b.state.bits());
                match b.detail {
                    1 => push(Ev::Release(b.event as isize, Button::Left, b.event_x as i32, b.event_y as i32)),
                    2 => push(Ev::Release(b.event as isize, Button::Middle, b.event_x as i32, b.event_y as i32)),
                    3 => push(Ev::Release(b.event as isize, Button::Right, b.event_x as i32, b.event_y as i32)),
                    _ => {}
                }
            }
            x11rb::protocol::Event::KeyPress(k) => {
                MODS.set(k.state.bits());
                if xs.kpk > 0 && k.detail >= xs.min_kc {
                    let shift = k.state.contains(xproto::KeyButMask::SHIFT);
                    let idx = (k.detail - xs.min_kc) as usize * xs.kpk + usize::from(shift && xs.kpk > 1);
                    if let Some(&sym) = xs.keysyms.get(idx) {
                        if let Some(vk) = keysym_to_vk(sym) {
                            push(Ev::Key(vk));
                        }
                        if (0x20..=0x7e).contains(&sym) {
                            if let Some(ch) = char::from_u32(sym) {
                                push(Ev::Char(ch));
                            }
                        } else if (0x0100_0000..=0x0110_ffff).contains(&sym) {
                            if let Some(ch) = char::from_u32(sym - 0x0100_0000) {
                                push(Ev::Char(ch));
                            }
                        }
                    }
                }
            }
            x11rb::protocol::Event::FocusIn(f) => push(Ev::Active(f.event as isize, true)),
            x11rb::protocol::Event::FocusOut(f) => push(Ev::Active(f.event as isize, false)),
            x11rb::protocol::Event::XfixesSelectionNotify(_) => push(Ev::Clipboard),
            _ => {}
        }
    }
}

pub fn cancel_ime(_h: isize) {}

pub fn cursor_confined() -> bool {
    false
}

pub fn release_cursor() {}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cross_thread_push_reaches_main_queue() {
        let handle = std::thread::spawn(|| {
            push(Ev::Call(Call::Quit));
        });
        handle.join().expect("join");
        assert_eq!(next(), Some(Ev::Call(Call::Quit)));
    }
}
