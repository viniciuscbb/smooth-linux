//! Removable drives (USB sticks, SD cards, external disks) via `/sys/block`, `/proc/mounts`,
//! and safe unmount / power-off via `udisksctl`.
use crate::stats::Disk;
use std::collections::HashMap;
use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Drive {
    pub number: u32,
    pub disks: Vec<Disk>,
    /// Underlying block device path (e.g. `/dev/sdb1`) for Linux unmount/eject.
    pub(crate) devices: Vec<String>,
    /// Parent whole-disk path (e.g. `/dev/sdb`) for `udisksctl power-off`.
    pub(crate) parent: String,
}

impl Drive {
    pub fn new(number: u32, disks: Vec<Disk>) -> Self {
        Self { number, disks, devices: vec![], parent: String::new() }
    }
    pub fn name(&self) -> String {
        self.disks.iter().map(Disk::name).collect::<Vec<_>>().join(", ")
    }
    pub fn free(&self) -> Option<u64> {
        self.disks.iter().any(|d| d.total > 0).then(|| self.disks.iter().map(|d| d.free).sum())
    }
}

fn block_parent(dev_name: &str) -> String {
    // sdb1 -> sdb, nvme0n1p1 -> nvme0n1, mmcblk0p1 -> mmcblk0
    if let Some((base, _)) = dev_name.rsplit_once('p') {
        if base.starts_with("nvme") || base.starts_with("mmcblk") || base.starts_with("loop") {
            return base.to_string();
        }
    }
    dev_name.trim_end_matches(|c: char| c.is_ascii_digit()).to_string()
}

fn is_external_block(parent: &str) -> bool {
    let sys = Path::new("/sys/block").join(parent);
    if !sys.exists() {
        return false;
    }
    if std::fs::read_to_string(sys.join("removable")).ok().is_some_and(|s| s.trim() == "1") {
        return true;
    }
    if let Ok(real) = std::fs::canonicalize(&sys) {
        let s = real.to_string_lossy();
        if s.contains("/usb") || s.contains("/ieee1394") || s.contains("/mmc") {
            return true;
        }
    }
    false
}

fn stat_mount(mount: &str) -> (u64, u64) {
    let Ok(c) = CString::new(mount) else { return (0, 0) };
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c.as_ptr(), &mut st) == 0 {
            let fr = st.f_frsize as u64;
            return (st.f_bavail as u64 * fr, st.f_blocks as u64 * fr);
        }
    }
    (0, 0)
}

fn label_map() -> HashMap<PathBuf, String> {
    let mut map = HashMap::new();
    let Ok(entries) = std::fs::read_dir("/dev/disk/by-label") else { return map };
    for e in entries.flatten() {
        if let Ok(target) = std::fs::canonicalize(e.path()) {
            let raw = e.file_name().to_string_lossy().into_owned();
            let decoded = raw.replace("\\x20", " ");
            map.insert(target, decoded);
        }
    }
    map
}

fn unescape_mount(s: &str) -> String {
    s.replace("\\040", " ").replace("\\011", "\t").replace("\\012", "\n").replace("\\134", "\\")
}

pub fn list() -> Vec<Drive> {
    let Ok(mounts) = std::fs::read_to_string("/proc/mounts") else { return vec![] };
    let labels = label_map();
    let mut grouped: HashMap<String, Drive> = HashMap::new();
    let mut next_letter = b'E';

    for line in mounts.lines() {
        let mut cols = line.split_whitespace();
        let (Some(dev), Some(mount_raw)) = (cols.next(), cols.next()) else { continue };
        if !dev.starts_with("/dev/") {
            continue;
        }
        let mount = unescape_mount(mount_raw);
        if mount == "/" || mount.starts_with("/boot") || mount.starts_with("/snap") || mount.starts_with("/var") {
            continue;
        }
        let dev_name = dev.trim_start_matches("/dev/");
        let parent = block_parent(dev_name);
        if !is_external_block(&parent) {
            continue;
        }
        let (free, total) = stat_mount(&mount);
        let canon = std::fs::canonicalize(dev).unwrap_or_else(|_| PathBuf::from(dev));
        let label = labels
            .get(&canon)
            .cloned()
            .or_else(|| Path::new(&mount).file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| dev_name.to_string());
        let letter = (next_letter as char).min('Z');
        if next_letter < b'Z' {
            next_letter += 1;
        }
        let entry = grouped.entry(parent.clone()).or_insert_with(|| {
            let num = parent.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
            Drive { number: num, disks: vec![], devices: vec![], parent: format!("/dev/{parent}") }
        });
        entry.disks.push(Disk { letter, label, free, total, busy: 0.0, mount: mount.clone() });
        entry.devices.push(dev.to_string());
    }
    let mut out: Vec<Drive> = grouped.into_values().collect();
    out.sort_by(|a, b| a.parent.cmp(&b.parent));
    out
}

/// Safely unmount all mounted partitions of `d` and power off the USB device.
pub fn eject(d: &Drive) -> bool {
    let mut all_ok = true;
    for dev in &d.devices {
        let ok = Command::new("udisksctl")
            .args(["unmount", "-b", dev])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            let fallback = Command::new("umount")
                .arg(dev)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !fallback {
                all_ok = false;
            }
        }
    }
    if all_ok && !d.parent.is_empty() {
        let _ = Command::new("udisksctl")
            .args(["power-off", "-b", &d.parent])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    all_ok
}
