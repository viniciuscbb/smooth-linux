//! X11 ARGB32 window management, XShape click-through regions, MIT-SHM zero-copy presentation,
//! XFixes clipboard selection events, Unix socket IPC, and `poll()`-based event loop.
use smooth_platform::Result;
use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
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
    pub const VK_2: VIRTUAL_KEY = VIRTUAL_KEY(b'2' as u16);
    pub const VK_3: VIRTUAL_KEY = VIRTUAL_KEY(b'3' as u16);
    pub const VK_4: VIRTUAL_KEY = VIRTUAL_KEY(b'4' as u16);
    pub const VK_5: VIRTUAL_KEY = VIRTUAL_KEY(b'5' as u16);
    pub const VK_6: VIRTUAL_KEY = VIRTUAL_KEY(b'6' as u16);
    pub const VK_7: VIRTUAL_KEY = VIRTUAL_KEY(b'7' as u16);
    pub const VK_8: VIRTUAL_KEY = VIRTUAL_KEY(b'8' as u16);
    pub const VK_9: VIRTUAL_KEY = VIRTUAL_KEY(b'9' as u16);
    pub const VK_A: VIRTUAL_KEY = VIRTUAL_KEY(b'A' as u16);
    pub const VK_B: VIRTUAL_KEY = VIRTUAL_KEY(b'B' as u16);
    pub const VK_C: VIRTUAL_KEY = VIRTUAL_KEY(b'C' as u16);
    pub const VK_D: VIRTUAL_KEY = VIRTUAL_KEY(b'D' as u16);
    pub const VK_E: VIRTUAL_KEY = VIRTUAL_KEY(b'E' as u16);
    pub const VK_F: VIRTUAL_KEY = VIRTUAL_KEY(b'F' as u16);
    pub const VK_G: VIRTUAL_KEY = VIRTUAL_KEY(b'G' as u16);
    pub const VK_H: VIRTUAL_KEY = VIRTUAL_KEY(b'H' as u16);
    pub const VK_I: VIRTUAL_KEY = VIRTUAL_KEY(b'I' as u16);
    pub const VK_J: VIRTUAL_KEY = VIRTUAL_KEY(b'J' as u16);
    pub const VK_K: VIRTUAL_KEY = VIRTUAL_KEY(b'K' as u16);
    pub const VK_L: VIRTUAL_KEY = VIRTUAL_KEY(b'L' as u16);
    pub const VK_M: VIRTUAL_KEY = VIRTUAL_KEY(b'M' as u16);
    pub const VK_N: VIRTUAL_KEY = VIRTUAL_KEY(b'N' as u16);
    pub const VK_O: VIRTUAL_KEY = VIRTUAL_KEY(b'O' as u16);
    pub const VK_P: VIRTUAL_KEY = VIRTUAL_KEY(b'P' as u16);
    pub const VK_Q: VIRTUAL_KEY = VIRTUAL_KEY(b'Q' as u16);
    pub const VK_R: VIRTUAL_KEY = VIRTUAL_KEY(b'R' as u16);
    pub const VK_S: VIRTUAL_KEY = VIRTUAL_KEY(b'S' as u16);
    pub const VK_T: VIRTUAL_KEY = VIRTUAL_KEY(b'T' as u16);
    pub const VK_U: VIRTUAL_KEY = VIRTUAL_KEY(b'U' as u16);
    pub const VK_V: VIRTUAL_KEY = VIRTUAL_KEY(b'V' as u16);
    pub const VK_W: VIRTUAL_KEY = VIRTUAL_KEY(b'W' as u16);
    pub const VK_X: VIRTUAL_KEY = VIRTUAL_KEY(b'X' as u16);
    pub const VK_Y: VIRTUAL_KEY = VIRTUAL_KEY(b'Y' as u16);
    pub const VK_Z: VIRTUAL_KEY = VIRTUAL_KEY(b'Z' as u16);
    pub const VK_APPS: VIRTUAL_KEY = VIRTUAL_KEY(0x5D);
    pub const VK_F1: VIRTUAL_KEY = VIRTUAL_KEY(0x70);
    pub const VK_F2: VIRTUAL_KEY = VIRTUAL_KEY(0x71);
    pub const VK_F3: VIRTUAL_KEY = VIRTUAL_KEY(0x72);
    pub const VK_F4: VIRTUAL_KEY = VIRTUAL_KEY(0x73);
    pub const VK_F5: VIRTUAL_KEY = VIRTUAL_KEY(0x74);
    pub const VK_F6: VIRTUAL_KEY = VIRTUAL_KEY(0x75);
    pub const VK_F7: VIRTUAL_KEY = VIRTUAL_KEY(0x76);
    pub const VK_F8: VIRTUAL_KEY = VIRTUAL_KEY(0x77);
    pub const VK_F9: VIRTUAL_KEY = VIRTUAL_KEY(0x78);
    pub const VK_F10: VIRTUAL_KEY = VIRTUAL_KEY(0x79);
    pub const VK_F11: VIRTUAL_KEY = VIRTUAL_KEY(0x7A);
    pub const VK_F12: VIRTUAL_KEY = VIRTUAL_KEY(0x7B);
    pub const VK_OEM_PLUS: VIRTUAL_KEY = VIRTUAL_KEY(0xBB);
    pub const VK_OEM_COMMA: VIRTUAL_KEY = VIRTUAL_KEY(0xBC);
    pub const VK_OEM_MINUS: VIRTUAL_KEY = VIRTUAL_KEY(0xBD);
    pub const VK_OEM_PERIOD: VIRTUAL_KEY = VIRTUAL_KEY(0xBE);
}

pub use vk::VIRTUAL_KEY;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touch {
    Down,
    Move,
    Up,
    Lost,
}

/// A turn of the wheel, or two fingers on a touchpad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wheel {
    pub delta: i32,
    pub fine: bool,
}

const LINE: f32 = 92.0 / 3.0;

impl Wheel {
    pub fn distance(self, lines: u32, h: f32) -> f32 {
        -(self.delta as f32) / 120.0 * (lines as f32 * LINE).min(h)
    }
}

pub fn wheel_lines() -> u32 {
    3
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
    Wheel(isize, Wheel, i32, i32),
    Touch(isize, Touch, i32, i32),
    Keyboard(isize, Option<(i32, i32, i32, i32)>),
    Key(u16),
    Char(char),
    Ime(Ime),
    Active(isize, bool),
    Shell(u32, isize),
    Clipboard,
    Settings(u32),
    Display,
    Plugged,
    Resumed,
    Visible(bool),
    Power,
    Plan,
    Saver(u8, bool),
    Brightness(u8),
    Explorer,
    Strip,
    Ending,
    Call(Call),
    Drag(isize, crate::drop::Load, Option<(i32, i32)>),
    Drop(isize, crate::drop::Load, (i32, i32), Vec<String>, Vec<Vec<u8>>, Option<String>),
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
static WAKE_WRITE_FD: AtomicI32 = AtomicI32::new(-1);
static QUIT_SIGNAL: AtomicBool = AtomicBool::new(false);
static XCONN: OnceLock<Mutex<Option<XState>>> = OnceLock::new();

extern "C" fn on_term_signal(_sig: libc::c_int) {
    QUIT_SIGNAL.store(true, Ordering::Relaxed);
    let fd = WAKE_WRITE_FD.load(Ordering::Relaxed);
    if fd >= 0 {
        let b = 1u8;
        unsafe {
            let _ = libc::write(fd, &b as *const u8 as *const libc::c_void, 1);
        }
    }
}

/// Catch `SIGTERM`, `SIGINT`, and `SIGHUP` so logout/reboot/shutdown always runs `App::leave()`
/// and restores the native Zorin/GNOME taskbar & top bar before the session closes.
pub fn install_signal_handlers() {
    let (_, w) = wake_pipe();
    WAKE_WRITE_FD.store(w, Ordering::Relaxed);
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_term_signal as *const () as usize;
        sa.sa_flags = 0;
        libc::sigemptyset(&mut sa.sa_mask);
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaction(sig, &sa, std::ptr::null_mut());
        }
    }
}

pub fn quit_requested() -> bool {
    QUIT_SIGNAL.load(Ordering::Relaxed)
}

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
    numlock_mask: u16,
    altgr_mask: u16,
    dead: Option<u32>,
    has_shm: bool,
    shm_slots: [ShmSlot; 4],
    shm_idx: usize,
    fallback_buf: Vec<u8>,
}

fn load_keymap(conn: &RustConnection) -> (Vec<u32>, u8, usize, u16, u16) {
    let min_kc = conn.setup().min_keycode;
    let max_kc = conn.setup().max_keycode;
    let (keysyms, kpk) = conn
        .get_keyboard_mapping(min_kc, max_kc - min_kc + 1)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| (r.keysyms, r.keysyms_per_keycode as usize))
        .unwrap_or_default();
    let mut numlock_mask = xproto::KeyButMask::MOD2.bits();
    let mut altgr_mask = xproto::KeyButMask::MOD5.bits();
    if kpk > 0 {
        if let Ok(Ok(mm)) = conn.get_modifier_mapping().map(|c| c.reply()) {
            let kpm = mm.keycodes_per_modifier() as usize;
            if kpm > 0 {
                for mod_idx in 0..8usize {
                    let mask = 1u16 << mod_idx;
                    for &kc in &mm.keycodes[mod_idx * kpm..(mod_idx + 1) * kpm] {
                        if kc == 0 || kc < min_kc {
                            continue;
                        }
                        let base = (kc - min_kc) as usize * kpk;
                        let slice = &keysyms[base..(base + kpk).min(keysyms.len())];
                        if slice.contains(&0xff7f) {
                            numlock_mask = mask;
                        }
                        if slice.contains(&0xfe03) || slice.contains(&0xff7e) {
                            altgr_mask = mask;
                        }
                    }
                }
            }
        }
    }
    (keysyms, min_kc, kpk, numlock_mask, altgr_mask)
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
        let (keysyms, min_kc, kpk, numlock_mask, altgr_mask) = load_keymap(&conn);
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
            numlock_mask,
            altgr_mask,
            dead: None,
            has_shm,
            shm_slots: [ShmSlot::empty(), ShmSlot::empty(), ShmSlot::empty(), ShmSlot::empty()],
            shm_idx: 0,
            fallback_buf: Vec::new(),
        }))
    })
}

fn sock_path() -> PathBuf {
    smooth_platform::util::data_dir().join("smooth.sock")
}

fn push_local(e: Ev) {
    if let Ok(mut q) = queue().lock() {
        match (&e, q.back_mut()) {
            (Ev::Move(a, ..), Some(Ev::Move(b, ..))) | (Ev::Touch(a, Touch::Move, ..), Some(Ev::Touch(b, Touch::Move, ..))) if a == b => {
                q.pop_back();
            }
            (Ev::Wheel(a, new, x, y), Some(Ev::Wheel(b, was, u, v))) if (a, x, y) == (b, u, v) && was.delta.signum() == new.delta.signum() => {
                *was = Wheel { delta: was.delta + new.delta, fine: was.fine || new.fine };
                return;
            }
            _ => {}
        }
        q.push_back(e);
    }
}

pub fn push(e: Ev) {
    push_local(e);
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

fn present_chunked_bgra(xs: &XState, wid: u32, gc: u32, x: i32, y: i32, w: u32, h: u32, bgra: &[u8]) {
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

/// Blit premultiplied **RGBA** framebuffer pixels onto a sub-rectangle `(x, y, w, h)` of an X11
/// 32-bit window, streaming RGBA→BGRA directly into a 4-slot MIT-SHM ring buffer with zero copies.
pub fn present_rect_rgba(win: isize, x: i32, y: i32, w: u32, h: u32, rgba: &[u8]) {
    let bytes = (w as usize).saturating_mul(h as usize).saturating_mul(4);
    if win == 0 || w == 0 || h == 0 || bytes == 0 || rgba.len() < bytes {
        return;
    }
    let Ok(mut guard) = xstate().lock() else { return };
    let Some(xs) = guard.as_mut() else { return };
    let wid = win as u32;
    let Some(&gc) = xs.gc_map.get(&wid) else { return };
    if xs.has_shm {
        let idx = xs.shm_idx;
        xs.shm_idx = (xs.shm_idx + 1) & 3;
        let slot = &mut xs.shm_slots[idx];
        if slot.ensure(&xs.conn, bytes) {
            if slot.last_used.is_some_and(|t| t.elapsed() < Duration::from_millis(4)) {
                let _ = xs.conn.sync();
            }
            let dst = unsafe { std::slice::from_raw_parts_mut(slot.ptr, bytes) };
            smooth_compose::effect::copy_rgba_to_bgra(&rgba[..bytes], dst);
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
    if xs.fallback_buf.len() < bytes {
        xs.fallback_buf.resize(bytes, 0);
    }
    smooth_compose::effect::copy_rgba_to_bgra(&rgba[..bytes], &mut xs.fallback_buf[..bytes]);
    let buf = std::mem::take(&mut xs.fallback_buf);
    present_chunked_bgra(xs, wid, gc, x, y, w, h, &buf[..bytes]);
    xs.fallback_buf = buf;
}

/// Clear a sub-rectangle `(x, y, w, h)` of an X11 32-bit window to transparent without allocating.
pub fn clear_rect(win: isize, x: i32, y: i32, w: u32, h: u32) {
    let bytes = (w as usize).saturating_mul(h as usize).saturating_mul(4);
    if win == 0 || w == 0 || h == 0 || bytes == 0 {
        return;
    }
    let Ok(mut guard) = xstate().lock() else { return };
    let Some(xs) = guard.as_mut() else { return };
    let wid = win as u32;
    let Some(&gc) = xs.gc_map.get(&wid) else { return };
    if xs.has_shm {
        let idx = xs.shm_idx;
        xs.shm_idx = (xs.shm_idx + 1) & 3;
        let slot = &mut xs.shm_slots[idx];
        if slot.ensure(&xs.conn, bytes) {
            if slot.last_used.is_some_and(|t| t.elapsed() < Duration::from_millis(4)) {
                let _ = xs.conn.sync();
            }
            unsafe {
                std::ptr::write_bytes(slot.ptr, 0, bytes);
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
    if xs.fallback_buf.len() < bytes {
        xs.fallback_buf.resize(bytes, 0);
    }
    xs.fallback_buf[..bytes].fill(0);
    let buf = std::mem::take(&mut xs.fallback_buf);
    present_chunked_bgra(xs, wid, gc, x, y, w, h, &buf[..bytes]);
    xs.fallback_buf = buf;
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
        xs.shm_idx = (xs.shm_idx + 1) & 3;
        let slot = &mut xs.shm_slots[idx];
        if slot.ensure(&xs.conn, bytes) {
            if slot.last_used.is_some_and(|t| t.elapsed() < Duration::from_millis(4)) {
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
    present_chunked_bgra(xs, wid, gc, x, y, w, h, bgra);
}

/// Blit premultiplied BGRA framebuffer pixels onto an X11 32-bit window in safe chunks.
pub fn present(win: isize, w: u32, h: u32, bgra: &[u8]) {
    present_rect(win, 0, 0, w, h, bgra);
}

pub fn aim(_at: Vec<(isize, [i16; 4])>) {}

pub fn place(h: isize, x: i32, y: i32, w: i32, h_px: i32) {
    if h == 0 {
        return;
    }
    let Ok(mut guard) = xstate().lock() else { return };
    let Some(xs) = guard.as_mut() else { return };
    let _ = xs.conn.configure_window(
        h as u32,
        &xproto::ConfigureWindowAux::new()
            .x(x)
            .y(y)
            .width(w.max(1) as u32)
            .height(h_px.max(1) as u32),
    );
    let _ = xs.conn.flush();
}

pub fn region(input: isize, origin: (i32, i32), boxes: &[(i32, i32, i32, i32, i32)]) {
    let Ok(mut guard) = xstate().lock() else { return };
    let Some(xs) = guard.as_mut() else { return };
    let rects: Vec<Rectangle> = boxes
        .iter()
        .filter(|b| b.2 > b.0 && b.3 > b.1)
        .map(|&(l, t, r, b, _)| Rectangle {
            x: (l - origin.0) as i16,
            y: (t - origin.1) as i16,
            width: (r - l) as u16,
            height: (b - t) as u16,
        })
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

pub fn below(h: isize, other: isize) {
    if h == 0 || other == 0 || h == other {
        return;
    }
    let Ok(mut guard) = xstate().lock() else { return };
    let Some(xs) = guard.as_mut() else { return };
    let _ = xs.conn.configure_window(
        h as u32,
        &xproto::ConfigureWindowAux::new().sibling(other as u32).stack_mode(xproto::StackMode::BELOW),
    );
    let _ = xs.conn.flush();
}

pub fn keyboard(_h: isize, _on: bool) -> Result<bool> {
    Ok(false)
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

pub fn visual32() -> u32 {
    let Ok(guard) = xstate().lock() else { return 0 };
    guard.as_ref().map_or(0, |xs| xs.visual32)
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

fn is_keypad_sym(sym: u32) -> bool {
    (0xff80..=0xffbd).contains(&sym)
}

fn is_keypad_digit_or_decimal(sym: u32) -> bool {
    (0xffb0..=0xffb9).contains(&sym) || sym == 0xffae || sym == 0xffac
}

fn resolve_keysym(keysyms: &[u32], min_kc: u8, kpk: usize, detail: u8, state_bits: u16, numlock_mask: u16, altgr_mask: u16) -> u32 {
    if kpk == 0 || detail < min_kc {
        return 0;
    }
    let base = (detail - min_kc) as usize * kpk;
    let sym_at = |col: usize| -> u32 {
        if col < kpk { keysyms.get(base + col).copied().unwrap_or(0) } else { 0 }
    };
    let s0 = sym_at(0);
    let s1 = sym_at(1);
    let shift = state_bits & xproto::KeyButMask::SHIFT.bits() != 0;
    let lock = state_bits & xproto::KeyButMask::LOCK.bits() != 0;

    if is_keypad_sym(s0) || is_keypad_sym(s1) {
        if is_keypad_digit_or_decimal(s1) {
            let numlock = state_bits & numlock_mask != 0;
            let level = usize::from(numlock ^ shift);
            let sym = sym_at(level);
            return if sym != 0 { sym } else { s0 };
        }
        return if s0 != 0 { s0 } else { s1 };
    }

    let altgr = state_bits & altgr_mask != 0;
    let mut sym = if altgr && kpk >= 4 && (sym_at(2) != 0 || sym_at(3) != 0) {
        let s = sym_at(2 + usize::from(shift));
        if s != 0 { s } else { sym_at(2) }
    } else {
        let s = sym_at(usize::from(shift));
        if s != 0 { s } else { s0 }
    };

    if lock {
        if (0x0061..=0x007a).contains(&sym) || (0x00e0..=0x00f6).contains(&sym) || (0x00f8..=0x00fe).contains(&sym) {
            sym -= 32;
        } else if shift && ((0x0041..=0x005a).contains(&sym) || (0x00c0..=0x00d6).contains(&sym) || (0x00d8..=0x00de).contains(&sym)) {
            sym += 32;
        }
    }
    sym
}

fn keysym_to_vk(sym: u32) -> Option<u16> {
    match sym {
        0xff1b => Some(vk::VK_ESCAPE.0),
        0xff0d | 0xff8d => Some(vk::VK_RETURN.0),
        0xff08 => Some(vk::VK_BACK.0),
        0xff09 | 0xfe20 | 0xff89 => Some(vk::VK_TAB.0),
        0x0020 | 0xff80 => Some(vk::VK_SPACE.0),
        0xff51 | 0xff96 => Some(vk::VK_LEFT.0),
        0xff52 | 0xff97 => Some(vk::VK_UP.0),
        0xff53 | 0xff98 => Some(vk::VK_RIGHT.0),
        0xff54 | 0xff99 => Some(vk::VK_DOWN.0),
        0xff50 | 0xff95 => Some(vk::VK_HOME.0),
        0xff57 | 0xff9c => Some(vk::VK_END.0),
        0xff55 | 0xff9a => Some(vk::VK_PRIOR.0),
        0xff56 | 0xff9b => Some(vk::VK_NEXT.0),
        0xff63 | 0xff9e => Some(vk::VK_INSERT.0),
        0xffff | 0xff9f => Some(vk::VK_DELETE.0),
        0xffc7 => Some(vk::VK_F10.0),
        0x0030..=0x0039 => Some(sym as u16),
        0xffb0..=0xffb9 => Some((b'0' as u16) + (sym - 0xffb0) as u16),
        0x0061..=0x007a => Some((sym - 32) as u16),
        0x0041..=0x005a => Some(sym as u16),
        _ => None,
    }
}

fn keysym_to_char(sym: u32) -> Option<char> {
    match sym {
        0x0020..=0x007e | 0x00a0..=0x00ff => char::from_u32(sym),
        0x0100_0000..=0x0110_ffff => char::from_u32(sym - 0x0100_0000),
        0xff80 => Some(' '),
        0xffaa => Some('*'),
        0xffab => Some('+'),
        0xffac => Some(','),
        0xffad => Some('-'),
        0xffae => Some('.'),
        0xffaf => Some('/'),
        0xffb0..=0xffb9 => char::from_u32('0' as u32 + (sym - 0xffb0)),
        0xffbd => Some('='),
        0x20ac => Some('€'),
        _ => None,
    }
}

fn dead_spacing_char(dead: u32) -> Option<char> {
    match dead {
        0xfe50 => Some('`'),
        0xfe51 => Some('\''),
        0xfe52 => Some('^'),
        0xfe53 => Some('~'),
        0xfe57 => Some('¨'),
        0xfe5b => Some('¸'),
        _ => None,
    }
}

fn compose_dead(dead: u32, ch: char) -> Option<char> {
    if ch == ' ' {
        return dead_spacing_char(dead);
    }
    match (dead, ch) {
        (0xfe50, 'a') => Some('à'), (0xfe50, 'e') => Some('è'), (0xfe50, 'i') => Some('ì'), (0xfe50, 'o') => Some('ò'), (0xfe50, 'u') => Some('ù'),
        (0xfe50, 'A') => Some('À'), (0xfe50, 'E') => Some('È'), (0xfe50, 'I') => Some('Ì'), (0xfe50, 'O') => Some('Ò'), (0xfe50, 'U') => Some('Ù'),
        (0xfe51, 'a') => Some('á'), (0xfe51, 'e') => Some('é'), (0xfe51, 'i') => Some('í'), (0xfe51, 'o') => Some('ó'), (0xfe51, 'u') => Some('ú'), (0xfe51, 'c') => Some('ç'), (0xfe51, 'y') => Some('ý'),
        (0xfe51, 'A') => Some('Á'), (0xfe51, 'E') => Some('É'), (0xfe51, 'I') => Some('Í'), (0xfe51, 'O') => Some('Ó'), (0xfe51, 'U') => Some('Ú'), (0xfe51, 'C') => Some('Ç'), (0xfe51, 'Y') => Some('Ý'),
        (0xfe52, 'a') => Some('â'), (0xfe52, 'e') => Some('ê'), (0xfe52, 'i') => Some('î'), (0xfe52, 'o') => Some('ô'), (0xfe52, 'u') => Some('û'),
        (0xfe52, 'A') => Some('Â'), (0xfe52, 'E') => Some('Ê'), (0xfe52, 'I') => Some('Î'), (0xfe52, 'O') => Some('Ô'), (0xfe52, 'U') => Some('Û'),
        (0xfe53, 'a') => Some('ã'), (0xfe53, 'n') => Some('ñ'), (0xfe53, 'o') => Some('õ'),
        (0xfe53, 'A') => Some('Ã'), (0xfe53, 'N') => Some('Ñ'), (0xfe53, 'O') => Some('Õ'),
        (0xfe57, 'a') => Some('ä'), (0xfe57, 'e') => Some('ë'), (0xfe57, 'i') => Some('ï'), (0xfe57, 'o') => Some('ö'), (0xfe57, 'u') => Some('ü'), (0xfe57, 'y') => Some('ÿ'),
        (0xfe57, 'A') => Some('Ä'), (0xfe57, 'E') => Some('Ë'), (0xfe57, 'I') => Some('Ï'), (0xfe57, 'O') => Some('Ö'), (0xfe57, 'U') => Some('Ü'),
        (0xfe5b, 'c') => Some('ç'), (0xfe5b, 'C') => Some('Ç'),
        _ => None,
    }
}

/// Poll X11 events + wakeup pipe with nanosecond precision, sleeping cleanly up to `timeout` when idle.
pub fn wait_events_dur(timeout: Duration) {
    let (rfd, _) = wake_pipe();
    let xfd = xstate().lock().ok().and_then(|g| g.as_ref().map(|xs| xs.conn.stream().as_raw_fd())).unwrap_or(-1);
    let mut fds = [
        libc::pollfd { fd: rfd, events: libc::POLLIN, revents: 0 },
        libc::pollfd { fd: xfd, events: libc::POLLIN, revents: 0 },
    ];
    let nfds = if xfd >= 0 { 2 } else { 1 };
    let clamped = timeout.min(Duration::from_secs(60));
    let ts = libc::timespec {
        tv_sec: clamped.as_secs() as libc::time_t,
        tv_nsec: clamped.subsec_nanos() as libc::c_long,
    };
    unsafe {
        libc::ppoll(fds.as_mut_ptr(), nfds, &ts, std::ptr::null());
    }
    drain_wake();
    pump_x11();
}

/// Poll X11 events + wakeup pipe, sleeping cleanly up to `timeout_ms` when idle.
pub fn wait_events(timeout_ms: i32) {
    wait_events_dur(Duration::from_millis(timeout_ms.max(0) as u64));
}

pub fn pump_x11() {
    let Ok(mut guard) = xstate().lock() else { return };
    let Some(xs) = guard.as_mut() else { return };
    while let Ok(Some(ev)) = xs.conn.poll_for_event() {
        match ev {
            x11rb::protocol::Event::MotionNotify(m) => {
                MODS.set(m.state.bits());
                push_local(Ev::Move(m.event as isize, m.root_x as i32, m.root_y as i32));
            }
            x11rb::protocol::Event::EnterNotify(e) => {
                MODS.set(e.state.bits());
                push_local(Ev::Move(e.event as isize, e.root_x as i32, e.root_y as i32));
            }
            x11rb::protocol::Event::LeaveNotify(l) => {
                push_local(Ev::Leave(l.event as isize));
            }
            x11rb::protocol::Event::ButtonPress(b) => {
                MODS.set(b.state.bits());
                let (rx, ry) = (b.root_x as i32, b.root_y as i32);
                match b.detail {
                    1 => push_local(Ev::Press(b.event as isize, Button::Left, rx, ry)),
                    2 => push_local(Ev::Press(b.event as isize, Button::Middle, rx, ry)),
                    3 => push_local(Ev::Press(b.event as isize, Button::Right, rx, ry)),
                    4 => push_local(Ev::Wheel(b.event as isize, Wheel { delta: 120, fine: false }, rx, ry)),
                    5 => push_local(Ev::Wheel(b.event as isize, Wheel { delta: -120, fine: false }, rx, ry)),
                    _ => {}
                }
            }
            x11rb::protocol::Event::ButtonRelease(b) => {
                MODS.set(b.state.bits());
                let (rx, ry) = (b.root_x as i32, b.root_y as i32);
                match b.detail {
                    1 => push_local(Ev::Release(b.event as isize, Button::Left, rx, ry)),
                    2 => push_local(Ev::Release(b.event as isize, Button::Middle, rx, ry)),
                    3 => push_local(Ev::Release(b.event as isize, Button::Right, rx, ry)),
                    _ => {}
                }
            }
            x11rb::protocol::Event::KeyPress(k) => {
                MODS.set(k.state.bits());
                let sym = resolve_keysym(&xs.keysyms, xs.min_kc, xs.kpk, k.detail, k.state.bits(), xs.numlock_mask, xs.altgr_mask);
                if sym == 0 {
                    continue;
                }
                // Modifier keys never cancel a pending dead key.
                if (0xffe1..=0xffee).contains(&sym) || sym == 0xfe03 || sym == 0xff7e || sym == 0xff7f {
                    continue;
                }
                if dead_spacing_char(sym).is_some() {
                    if xs.dead == Some(sym) {
                        xs.dead = None;
                        if let Some(ch) = dead_spacing_char(sym) {
                            push_local(Ev::Char(ch));
                        }
                    } else {
                        xs.dead = Some(sym);
                    }
                    continue;
                }
                if let Some(ch) = keysym_to_char(sym) {
                    if let Some(d) = xs.dead.take() {
                        if let Some(composed) = compose_dead(d, ch) {
                            push_local(Ev::Char(composed));
                        } else {
                            if let Some(accent) = dead_spacing_char(d) {
                                push_local(Ev::Char(accent));
                            }
                            push_local(Ev::Char(ch));
                        }
                        continue;
                    }
                    if let Some(vk) = keysym_to_vk(sym) {
                        push_local(Ev::Key(vk));
                    }
                    push_local(Ev::Char(ch));
                } else {
                    xs.dead = None;
                    if let Some(vk) = keysym_to_vk(sym) {
                        push_local(Ev::Key(vk));
                    }
                }
            }
            x11rb::protocol::Event::MappingNotify(_) => {
                let (keysyms, min_kc, kpk, numlock_mask, altgr_mask) = load_keymap(&xs.conn);
                xs.keysyms = keysyms;
                xs.min_kc = min_kc;
                xs.kpk = kpk;
                xs.numlock_mask = numlock_mask;
                xs.altgr_mask = altgr_mask;
            }
            x11rb::protocol::Event::FocusIn(f) => push_local(Ev::Active(f.event as isize, true)),
            x11rb::protocol::Event::FocusOut(f) => {
                xs.dead = None;
                push_local(Ev::Active(f.event as isize, false));
            }
            x11rb::protocol::Event::XfixesSelectionNotify(_) => push_local(Ev::Clipboard),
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

    #[test]
    fn numpad_digits_operators_and_numlock_work() {
        let num = xproto::KeyButMask::MOD2.bits();
        let shift = xproto::KeyButMask::SHIFT.bits();
        let altgr = xproto::KeyButMask::MOD5.bits();
        // Simulated X11 keymap: keycode 87 = [KP_End, KP_1], 88 = [KP_Down, KP_2], 86 = [KP_Add, KP_Add], 91 = [KP_Delete, KP_Decimal], 129 = [KP_Separator, KP_Separator]
        let keysyms = vec![
            0xff9c, 0xffb1, // kc 80: KP_End / KP_1
            0xff99, 0xffb2, // kc 81: KP_Down / KP_2
            0xffab, 0xffab, // kc 82: KP_Add
            0xff9f, 0xffae, // kc 83: KP_Delete / KP_Decimal
            0xffac, 0xffac, // kc 84: KP_Separator (ABNT2 numpad comma)
        ];
        // With NumLock ON -> digits & decimal
        let s1 = resolve_keysym(&keysyms, 80, 2, 80, num, num, altgr);
        assert_eq!(keysym_to_char(s1), Some('1'));
        assert_eq!(keysym_to_vk(s1), Some(vk::VK_1.0));
        let s2 = resolve_keysym(&keysyms, 80, 2, 81, num, num, altgr);
        assert_eq!(keysym_to_char(s2), Some('2'));
        let s_add = resolve_keysym(&keysyms, 80, 2, 82, num, num, altgr);
        assert_eq!(keysym_to_char(s_add), Some('+'));
        let s_dec = resolve_keysym(&keysyms, 80, 2, 83, num, num, altgr);
        assert_eq!(keysym_to_char(s_dec), Some('.'));
        let s_sep = resolve_keysym(&keysyms, 80, 2, 84, num, num, altgr);
        assert_eq!(keysym_to_char(s_sep), Some(','));

        // With NumLock OFF (or NumLock + Shift) -> navigation keys
        let s_end = resolve_keysym(&keysyms, 80, 2, 80, 0, num, altgr);
        assert_eq!(keysym_to_char(s_end), None);
        assert_eq!(keysym_to_vk(s_end), Some(vk::VK_END.0));
        let s_del = resolve_keysym(&keysyms, 80, 2, 83, num | shift, num, altgr);
        assert_eq!(keysym_to_vk(s_del), Some(vk::VK_DELETE.0));
    }

    #[test]
    fn latin1_and_abnt2_dead_keys_compose_cleanly() {
        assert_eq!(keysym_to_char(0x00e7), Some('ç'));
        assert_eq!(keysym_to_char(0x00c7), Some('Ç'));
        assert_eq!(compose_dead(0xfe51, 'a'), Some('á'));
        assert_eq!(compose_dead(0xfe53, 'a'), Some('ã'));
        assert_eq!(compose_dead(0xfe52, 'e'), Some('ê'));
        assert_eq!(compose_dead(0xfe50, 'a'), Some('à'));
        assert_eq!(compose_dead(0xfe51, ' '), Some('\''));
    }
}
