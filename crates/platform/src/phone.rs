//! Native Android phone integration over Linux session D-Bus via **KDE Connect**
//! (`org.kde.kdeconnect`) and **GSConnect** (`org.gnome.Shell.Extensions.GSConnect`).
//!
//! Runs on a single low-overhead worker thread using `zbus::blocking`, auto-detecting whichever
//! daemon is running on the user's desktop (GNOME/Zorin GSConnect or KDE Connect).
use crate::Post;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    KdeConnect,
    GsConnect,
}

impl Backend {
    pub fn name(self) -> &'static str {
        match self {
            Backend::KdeConnect => "KDE Connect",
            Backend::GsConnect => "GSConnect",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhoneDevice {
    pub id: String,
    pub name: String,
    pub reachable: bool,
    pub paired: bool,
    pub battery: Option<u8>,
    pub charging: bool,
    pub backend: Backend,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhoneNote {
    pub id: String,
    pub device_id: String,
    pub app: String,
    pub title: String,
    pub text: String,
    pub reply_id: Option<String>,
    pub clearable: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PhoneState {
    pub backend: Option<Backend>,
    pub devices: Vec<PhoneDevice>,
    pub notes: Vec<PhoneNote>,
}

impl PhoneState {
    /// Best active device: explicit `selected` if present, otherwise first reachable paired device,
    /// otherwise first paired device, otherwise first device.
    pub fn active(&self, selected: Option<&str>) -> Option<&PhoneDevice> {
        if let Some(id) = selected {
            if let Some(d) = self.devices.iter().find(|d| d.id == id) {
                return Some(d);
            }
        }
        self.devices
            .iter()
            .find(|d| d.reachable && d.paired)
            .or_else(|| self.devices.iter().find(|d| d.paired))
            .or_else(|| self.devices.first())
    }
}

pub enum Cmd {
    Refresh,
    Watch(bool),
    Ring(String),
    Ping(String),
    SendClipboard(String),
    SendFile(String, String),
    DismissNote(String, String),
    ReplyNote(String, String, String),
}

const KDE_DEST: &str = "org.kde.kdeconnect";
const GS_DEST: &str = "org.gnome.Shell.Extensions.GSConnect";
const GS_ROOT: &str = "/org/gnome/Shell/Extensions/GSConnect";

fn name_has_owner(conn: &Connection, name: &str) -> bool {
    Proxy::new(conn, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus")
        .ok()
        .and_then(|p| p.call::<_, _, bool>("NameHasOwner", &(name,)).ok())
        .unwrap_or(false)
}

fn prop_str(p: &Proxy<'_>, prop: &str) -> Option<String> {
    p.get_property::<String>(prop).ok()
}

fn prop_bool(p: &Proxy<'_>, prop: &str) -> Option<bool> {
    p.get_property::<bool>(prop).ok()
}

fn prop_i32(p: &Proxy<'_>, prop: &str) -> Option<i32> {
    p.get_property::<i32>(prop).ok()
}

fn poll_kdeconnect(conn: &Connection) -> PhoneState {
    let mut state = PhoneState { backend: Some(Backend::KdeConnect), devices: vec![], notes: vec![] };
    let Ok(daemon) = Proxy::new(conn, KDE_DEST, "/modules/kdeconnect", "org.kde.kdeconnect.daemon") else {
        return state;
    };
    // devices(onlyReachable=false, onlyPaired=true)
    let ids: Vec<String> = daemon
        .call("devices", &(false, true))
        .or_else(|_| daemon.call("devices", &(true, true)))
        .unwrap_or_default();

    for id in ids {
        let dev_path = format!("/modules/kdeconnect/devices/{id}");
        let Ok(dev) = Proxy::new(conn, KDE_DEST, dev_path.as_str(), "org.kde.kdeconnect.device") else {
            continue;
        };
        let name = prop_str(&dev, "name").unwrap_or_else(|| id.clone());
        let reachable = prop_bool(&dev, "isReachable").unwrap_or(false);
        let paired = prop_bool(&dev, "isPaired")
            .or_else(|| prop_bool(&dev, "isTrusted"))
            .unwrap_or(true);

        let mut battery = None;
        let mut charging = false;
        if reachable {
            let bat_path = format!("{dev_path}/battery");
            if let Ok(bat) = Proxy::new(conn, KDE_DEST, bat_path.as_str(), "org.kde.kdeconnect.device.battery") {
                if let Some(ch) = prop_i32(&bat, "charge").filter(|&c| (0..=100).contains(&c)) {
                    battery = Some(ch as u8);
                }
                charging = prop_bool(&bat, "isCharging").unwrap_or(false);
            }
            let notif_path = format!("{dev_path}/notifications");
            if let Ok(notifs) = Proxy::new(conn, KDE_DEST, notif_path.as_str(), "org.kde.kdeconnect.device.notifications") {
                let nids: Vec<String> = notifs.call("activeNotifications", &()).unwrap_or_default();
                for nid in nids.into_iter().take(20) {
                    let n_path = format!("{notif_path}/{nid}");
                    let Ok(np) = Proxy::new(
                        conn,
                        KDE_DEST,
                        n_path.as_str(),
                        "org.kde.kdeconnect.device.notifications.notification",
                    ) else {
                        continue;
                    };
                    let app = prop_str(&np, "appName").unwrap_or_default();
                    let title = prop_str(&np, "title").unwrap_or_default();
                    let text = prop_str(&np, "text").unwrap_or_default();
                    if app.is_empty() && title.is_empty() && text.is_empty() {
                        continue;
                    }
                    let reply_id = prop_str(&np, "replyId").filter(|s| !s.is_empty());
                    let clearable = prop_bool(&np, "dismissable").unwrap_or(true);
                    state.notes.push(PhoneNote {
                        id: nid,
                        device_id: id.clone(),
                        app,
                        title,
                        text,
                        reply_id,
                        clearable,
                    });
                }
            };
        }
        state.devices.push(PhoneDevice {
            id,
            name,
            reachable,
            paired,
            battery,
            charging,
            backend: Backend::KdeConnect,
        });
    }
    state
}

fn val_str(v: &OwnedValue) -> Option<String> {
    match &**v {
        Value::Str(s) => Some(s.as_str().to_string()),
        _ => None,
    }
}

fn val_bool(v: &OwnedValue) -> Option<bool> {
    v.downcast_ref::<bool>().ok()
}

fn val_u8(v: &OwnedValue) -> Option<u8> {
    if let Ok(x) = v.downcast_ref::<i32>() {
        return (0..=100).contains(&x).then_some(x as u8);
    }
    if let Ok(x) = v.downcast_ref::<u32>() {
        return (x <= 100).then_some(x as u8);
    }
    if let Ok(x) = v.downcast_ref::<i64>() {
        return (0..=100).contains(&x).then_some(x as u8);
    }
    if let Ok(x) = v.downcast_ref::<f64>() {
        let r = x.round() as i64;
        return (0..=100).contains(&r).then_some(r as u8);
    }
    None
}

fn poll_gsconnect(conn: &Connection) -> PhoneState {
    let mut state = PhoneState { backend: Some(Backend::GsConnect), devices: vec![], notes: vec![] };
    let Ok(om) = Proxy::new(conn, GS_DEST, GS_ROOT, "org.freedesktop.DBus.ObjectManager") else {
        return state;
    };
    type ManagedObjects = HashMap<zbus::zvariant::OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;
    let Ok(objects) = om.call::<_, _, ManagedObjects>("GetManagedObjects", &()) else {
        return state;
    };

    for (path, ifaces) in objects {
        let Some(dev) = ifaces.get("org.gnome.Shell.Extensions.GSConnect.Device") else {
            continue;
        };
        let path_str = path.as_str();
        let id = dev
            .get("Id")
            .and_then(val_str)
            .unwrap_or_else(|| path_str.rsplit('/').next().unwrap_or("").to_string());
        if id.is_empty() {
            continue;
        }
        let name = dev.get("Name").and_then(val_str).unwrap_or_else(|| id.clone());
        let reachable = dev.get("Connected").and_then(val_bool).unwrap_or(false);
        let paired = dev.get("Paired").and_then(val_bool).unwrap_or(true);
        if !paired {
            continue;
        }

        // GSConnect exposes battery via `org.gtk.Actions` state ("battery" -> (charging, level, ...))
        // or on the device/battery interface depending on version.
        let mut battery = dev.get("BatteryLevel").and_then(val_u8);
        let mut charging = dev.get("BatteryCharging").and_then(val_bool).unwrap_or(false);
        if battery.is_none() && reachable {
            if let Ok(actions) = Proxy::new(conn, GS_DEST, path_str, "org.gtk.Actions") {
                if let Ok((_, _, _, _, states)) = actions.call::<_, _, (bool, String, Vec<OwnedValue>, Vec<OwnedValue>, Vec<OwnedValue>)>(
                    "Describe",
                    &("battery",),
                ) {
                    if let Some(first) = states.first() {
                        if let Value::Structure(s) = &**first {
                            let fields = s.fields();
                            if let Some(c) = fields.first().and_then(|f| f.downcast_ref::<bool>().ok()) {
                                charging = c;
                            }
                            if let Some(lvl) = fields.get(1).and_then(|f| f.downcast_ref::<i32>().ok()).filter(|&x| (0..=100).contains(&x)) {
                                battery = Some(lvl as u8);
                            }
                        } else if let Some(b) = val_u8(first) {
                            battery = Some(b);
                        }
                    }
                }
            }
        }
        state.devices.push(PhoneDevice {
            id,
            name,
            reachable,
            paired,
            battery,
            charging,
            backend: Backend::GsConnect,
        });
    }
    state.devices.sort_by(|a, b| b.reachable.cmp(&a.reachable).then_with(|| a.name.cmp(&b.name)));
    state
}

fn gs_device_path(id: &str) -> String {
    let clean: String = id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    format!("{GS_ROOT}/Device/{clean}")
}

fn gs_activate(conn: &Connection, device_id: &str, action: &str, param: Vec<Value<'_>>) {
    let path = gs_device_path(device_id);
    if let Ok(p) = Proxy::new(conn, GS_DEST, path.as_str(), "org.gtk.Actions") {
        let platform_data: HashMap<&str, Value<'_>> = HashMap::new();
        let _ = p.call::<_, _, ()>("Activate", &(action, param, platform_data));
    };
}

fn to_file_uri(path: &str) -> String {
    if path.starts_with("file://") || path.starts_with("http://") || path.starts_with("https://") {
        return path.to_string();
    }
    let mut out = String::from("file://");
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            other => {
                out.push('%');
                out.push_str(&format!("{other:02X}"));
            }
        }
    }
    out
}

fn run_cmd(conn: &Connection, backend: Option<Backend>, c: Cmd) -> bool {
    match (backend, c) {
        (_, Cmd::Refresh | Cmd::Watch(_)) => true,
        (Some(Backend::KdeConnect), Cmd::Ring(id)) => {
            let p = format!("/modules/kdeconnect/devices/{id}/findmyphone");
            if let Ok(pr) = Proxy::new(conn, KDE_DEST, p.as_str(), "org.kde.kdeconnect.device.findmyphone") {
                let _ = pr.call::<_, _, ()>("ring", &());
            }
            false
        }
        (Some(Backend::GsConnect), Cmd::Ring(id)) => {
            gs_activate(conn, &id, "ring", vec![]);
            false
        }
        (Some(Backend::KdeConnect), Cmd::Ping(id)) => {
            let p = format!("/modules/kdeconnect/devices/{id}/ping");
            if let Ok(pr) = Proxy::new(conn, KDE_DEST, p.as_str(), "org.kde.kdeconnect.device.ping") {
                let _ = pr.call::<_, _, ()>("sendPing", &("Smooth",));
            }
            false
        }
        (Some(Backend::GsConnect), Cmd::Ping(id)) => {
            gs_activate(conn, &id, "ping", vec![]);
            false
        }
        (Some(Backend::KdeConnect), Cmd::SendClipboard(id)) => {
            let p = format!("/modules/kdeconnect/devices/{id}/clipboard");
            if let Ok(pr) = Proxy::new(conn, KDE_DEST, p.as_str(), "org.kde.kdeconnect.device.clipboard") {
                let _ = pr.call::<_, _, ()>("sendClipboard", &());
            }
            false
        }
        (Some(Backend::GsConnect), Cmd::SendClipboard(id)) => {
            gs_activate(conn, &id, "clipboardPush", vec![]);
            false
        }
        (Some(Backend::KdeConnect), Cmd::SendFile(id, path)) => {
            let uri = to_file_uri(&path);
            let p = format!("/modules/kdeconnect/devices/{id}/share");
            if let Ok(pr) = Proxy::new(conn, KDE_DEST, p.as_str(), "org.kde.kdeconnect.device.share") {
                let _ = pr.call::<_, _, ()>("shareUrl", &(uri.as_str(),));
            }
            false
        }
        (Some(Backend::GsConnect), Cmd::SendFile(id, path)) => {
            let uri = to_file_uri(&path);
            gs_activate(conn, &id, "shareUri", vec![Value::from(uri.as_str())]);
            false
        }
        (Some(Backend::KdeConnect), Cmd::DismissNote(dev_id, note_id)) => {
            let p = format!("/modules/kdeconnect/devices/{dev_id}/notifications/{note_id}");
            if let Ok(pr) = Proxy::new(
                conn,
                KDE_DEST,
                p.as_str(),
                "org.kde.kdeconnect.device.notifications.notification",
            ) {
                let _ = pr.call::<_, _, ()>("dismiss", &());
            }
            true
        }
        (Some(Backend::GsConnect), Cmd::DismissNote(dev_id, note_id)) => {
            gs_activate(conn, &dev_id, "closeNotification", vec![Value::from(note_id.as_str())]);
            true
        }
        (Some(Backend::KdeConnect), Cmd::ReplyNote(dev_id, reply_id, msg)) => {
            let p = format!("/modules/kdeconnect/devices/{dev_id}/notifications");
            if let Ok(pr) = Proxy::new(conn, KDE_DEST, p.as_str(), "org.kde.kdeconnect.device.notifications") {
                let _ = pr.call::<_, _, ()>("sendReply", &(reply_id.as_str(), msg.as_str()));
            }
            true
        }
        (Some(Backend::GsConnect), Cmd::ReplyNote(dev_id, reply_id, msg)) => {
            let payload: HashMap<&str, Value<'_>> =
                HashMap::from([("id", Value::from(reply_id.as_str())), ("message", Value::from(msg.as_str()))]);
            gs_activate(conn, &dev_id, "replyNotification", vec![Value::from(payload)]);
            true
        }
        (None, _) => false,
    }
}

/// Launch the desktop's KDE Connect or GSConnect pairing settings app if installed.
pub fn open_settings(backend: Option<Backend>) -> bool {
    let candidates: &[(&str, &[&str])] = match backend {
        Some(Backend::GsConnect) => &[
            ("gnome-extensions", &["prefs", "gsconnect@andyholmes.github.io"]),
            ("kdeconnect-app", &[]),
            ("kdeconnect-settings", &[]),
        ],
        _ => &[
            ("kdeconnect-app", &[]),
            ("kdeconnect-settings", &[]),
            ("gnome-extensions", &["prefs", "gsconnect@andyholmes.github.io"]),
        ],
    };
    for (bin, args) in candidates {
        if Command::new(bin)
            .args(*args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
        {
            return true;
        }
    }
    false
}

/// Start the background D-Bus phone watcher thread.
pub fn start(post: Post<PhoneState>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("phone", move || {
        let mut last = PhoneState::default();
        let mut watch = false;
        let conn = Connection::session().ok();
        let mut cmd = Some(Cmd::Refresh);
        loop {
            let mut should_poll = false;
            if let Some(c) = cmd.take() {
                if let Cmd::Watch(w) = c {
                    watch = w;
                    should_poll = w;
                } else if let Some(conn) = &conn {
                    should_poll = run_cmd(conn, last.backend, c);
                }
            } else {
                should_poll = true;
            }
            if should_poll {
                if let Some(conn) = &conn {
                    let now = if name_has_owner(conn, KDE_DEST) {
                        poll_kdeconnect(conn)
                    } else if name_has_owner(conn, GS_DEST) {
                        poll_gsconnect(conn)
                    } else {
                        PhoneState::default()
                    };
                    if now != last {
                        last = now.clone();
                        post(now);
                    }
                }
            }
            let has_live = last.devices.iter().any(|d| d.reachable);
            let wait = if watch {
                Duration::from_secs(3)
            } else if has_live {
                Duration::from_secs(8)
            } else {
                Duration::from_secs(18)
            };
            match rx.recv_timeout(wait) {
                Ok(c) => cmd = Some(c),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_local_paths_to_file_uris() {
        assert_eq!(to_file_uri("/home/vini/My File #1.png"), "file:///home/vini/My%20File%20%231.png");
        assert_eq!(to_file_uri("file:///tmp/a.txt"), "file:///tmp/a.txt");
    }

    #[test]
    fn selects_reachable_paired_device_first() {
        let d = |id: &str, reachable, paired| PhoneDevice {
            id: id.into(),
            name: id.into(),
            reachable,
            paired,
            battery: Some(82),
            charging: false,
            backend: Backend::KdeConnect,
        };
        let st = PhoneState {
            backend: Some(Backend::KdeConnect),
            devices: vec![d("old", false, true), d("pixel", true, true)],
            notes: vec![],
        };
        assert_eq!(st.active(None).map(|x| x.id.as_str()), Some("pixel"));
        assert_eq!(st.active(Some("old")).map(|x| x.id.as_str()), Some("old"));
        assert_eq!(st.active(Some("missing")).map(|x| x.id.as_str()), Some("pixel"));
    }

    #[test]
    fn sanitizes_gsconnect_object_paths() {
        assert_eq!(
            gs_device_path("ab12-cd34:ef"),
            "/org/gnome/Shell/Extensions/GSConnect/Device/ab12_cd34_ef"
        );
    }
}
