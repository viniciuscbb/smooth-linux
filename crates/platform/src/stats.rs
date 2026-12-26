//! System load, memory, disks, network traffic, and top processes read directly from `/proc`.
use std::collections::HashMap;
use std::ffi::CString;
use std::time::Instant;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disk {
    pub letter: char,
    pub label: String,
    pub free: u64,
    pub total: u64,
    pub busy: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disks: Vec<Disk>,
    pub down: f64,
    pub up: f64,
}

#[derive(Clone, Debug)]
pub struct Process {
    pub exe: String,
    pub cpu: f32,
    pub memory: u64,
}

pub struct Sampler {
    cpu: (u64, u64),
    net: Option<(u64, u64, Instant)>,
    drives: HashMap<String, (u64, Instant)>,
    per_process: HashMap<u32, u64>,
    process_total: u64,
}

impl Default for Sampler {
    fn default() -> Self {
        Self { cpu: (0, 0), net: None, drives: HashMap::new(), per_process: HashMap::new(), process_total: 0 }
    }
}

fn cpu_times() -> (u64, u64) {
    let Ok(s) = std::fs::read_to_string("/proc/stat") else { return (0, 0) };
    let Some(line) = s.lines().next() else { return (0, 0) };
    let nums: Vec<u64> = line.split_whitespace().skip(1).filter_map(|v| v.parse().ok()).collect();
    if nums.len() < 4 {
        return (0, 0);
    }
    let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
    let total: u64 = nums.iter().sum();
    (idle, total)
}

fn mem_info() -> (u64, u64) {
    let Ok(s) = std::fs::read_to_string("/proc/meminfo") else { return (0, 0) };
    let mut total = 0u64;
    let mut avail = 0u64;
    for line in s.lines() {
        let mut it = line.split_whitespace();
        match it.next() {
            Some("MemTotal:") => total = it.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) * 1024,
            Some("MemAvailable:") => avail = it.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) * 1024,
            _ => {}
        }
    }
    (total.saturating_sub(avail), total)
}

fn traffic() -> (u64, u64) {
    let Ok(s) = std::fs::read_to_string("/proc/net/dev") else { return (0, 0) };
    let (mut rx, mut tx) = (0u64, 0u64);
    for line in s.lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else { continue };
        let name = iface.trim();
        if name == "lo" || name.starts_with("docker") || name.starts_with("veth") || name.starts_with("br-") {
            continue;
        }
        let cols: Vec<u64> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
        if cols.len() >= 9 {
            rx += cols[0];
            tx += cols[8];
        }
    }
    (rx, tx)
}

fn disk_io_ms() -> HashMap<String, u64> {
    let mut map = HashMap::new();
    let Ok(s) = std::fs::read_to_string("/proc/diskstats") else { return map };
    for line in s.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 13 {
            let name = cols[2].to_string();
            if let Ok(io_ms) = cols[12].parse::<u64>() {
                map.insert(name, io_ms);
            }
        }
    }
    map
}

impl Sampler {
    pub fn sample(&mut self, disks: bool, disk_activity: bool) -> Stats {
        let (idle, total) = cpu_times();
        let (di, dt) = (idle.saturating_sub(self.cpu.0), total.saturating_sub(self.cpu.1));
        let first = self.cpu.1 == 0;
        self.cpu = (idle, total);
        let (mem_used, mem_total) = mem_info();
        let (rx, tx) = traffic();
        let now = Instant::now();
        let (mut down, mut up) = (0.0, 0.0);
        if let Some((r0, t0, at)) = self.net {
            let s = (now - at).as_secs_f64().max(0.001);
            down = rx.saturating_sub(r0) as f64 / s;
            up = tx.saturating_sub(t0) as f64 / s;
        }
        self.net = Some((rx, tx, now));
        let disks = if disks {
            let mut list = disks_with_dev();
            if disk_activity {
                let io = disk_io_ms();
                for (d, dev) in &mut list {
                    if let Some(&io_ms) = io.get(dev.as_str()) {
                        if let Some(&(prev_ms, prev_at)) = self.drives.get(dev.as_str()) {
                            let elapsed_ms = (now - prev_at).as_secs_f32() * 1000.0;
                            if elapsed_ms > 10.0 {
                                d.busy = (io_ms.saturating_sub(prev_ms) as f32 / elapsed_ms).clamp(0.0, 1.0);
                            }
                        }
                        self.drives.insert(dev.clone(), (io_ms, now));
                    }
                }
            } else {
                self.drives.clear();
            }
            list.into_iter().map(|(d, _)| d).collect()
        } else {
            self.drives.clear();
            vec![]
        };
        Stats {
            cpu: if first || dt == 0 { 0.0 } else { (1.0 - di as f32 / dt as f32).clamp(0.0, 1.0) },
            mem_used,
            mem_total,
            disks,
            down,
            up,
        }
    }
    pub fn clear_top(&mut self) {
        self.per_process.clear();
        self.process_total = 0;
    }
    pub fn top(&mut self, n: usize, by_memory: bool) -> Vec<Process> {
        let mut out: Vec<Process> = vec![];
        let mut seen = HashMap::new();
        let (_, total) = cpu_times();
        let dt = total.saturating_sub(self.process_total).max(1);
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as u64;
        if let Ok(entries) = std::fs::read_dir("/proc") {
            for e in entries.flatten() {
                let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
                let Some(exe) = crate::util::process_path(pid) else { continue };
                let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else { continue };
                let Some(rparen) = stat.rfind(')') else { continue };
                let fields: Vec<&str> = stat[rparen + 2..].split_whitespace().collect();
                if fields.len() < 22 {
                    continue;
                }
                let utime: u64 = fields[11].parse().unwrap_or(0);
                let stime: u64 = fields[12].parse().unwrap_or(0);
                let used = utime + stime;
                let rss_pages: u64 = fields[21].parse().unwrap_or(0);
                let memory = rss_pages * page_size;
                let cpu = self.per_process.get(&pid).map_or(0.0, |old| (used.saturating_sub(*old) as f32 / dt as f32).clamp(0.0, 1.0));
                seen.insert(pid, used);
                match out.iter_mut().find(|o| o.exe == exe) {
                    Some(o) => {
                        o.cpu += cpu;
                        o.memory += memory;
                    }
                    None => out.push(Process { exe, cpu, memory }),
                }
            }
        }
        self.per_process = seen;
        self.process_total = total;
        if by_memory {
            out.sort_by_key(|p| std::cmp::Reverse(p.memory));
        } else {
            out.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)));
        }
        out.truncate(n);
        out
    }
}

fn statvfs(path: &str) -> Option<(u64, u64)> {
    let c = CString::new(path).ok()?;
    let mut v: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut v) } != 0 {
        return None;
    }
    let frsize = v.f_frsize as u64;
    Some((v.f_bavail as u64 * frsize, v.f_blocks as u64 * frsize))
}

fn disks_with_dev() -> Vec<(Disk, String)> {
    let mut out = vec![];
    let mut seen_devs = std::collections::HashSet::new();
    let Ok(mounts) = std::fs::read_to_string("/proc/mounts") else { return out };
    for line in mounts.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 3 {
            continue;
        }
        let (dev, mount, fstype) = (cols[0], cols[1], cols[2]);
        if !dev.starts_with("/dev/") || dev.starts_with("/dev/loop") {
            continue;
        }
        if matches!(fstype, "squashfs" | "tmpfs" | "devtmpfs" | "overlay" | "iso9660") {
            continue;
        }
        if mount.starts_with("/snap") || mount.starts_with("/boot/efi") || mount == "/etc" {
            continue;
        }
        if !seen_devs.insert(dev.to_string()) {
            continue;
        }
        let Some((free, total)) = statvfs(mount) else { continue };
        if total < 100 * 1024 * 1024 {
            continue;
        }
        let letter = if mount == "/" { '/' } else { mount.rsplit('/').next().and_then(|s| s.chars().next()).unwrap_or('D').to_ascii_uppercase() };
        let label = if mount == "/" { "System".into() } else { mount.rsplit('/').next().unwrap_or(mount).to_string() };
        let short_dev = dev.strip_prefix("/dev/").unwrap_or(dev).to_string();
        out.push((Disk { letter, label, free, total, busy: 0.0 }, short_dev));
    }
    if out.is_empty() {
        if let Some((free, total)) = statvfs("/") {
            out.push((Disk { letter: '/', label: "System".into(), free, total, busy: 0.0 }, String::new()));
        }
    }
    out.truncate(6);
    out
}

pub fn disks() -> Vec<Disk> {
    disks_with_dev().into_iter().map(|(d, _)| d).collect()
}
