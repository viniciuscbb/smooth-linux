//! System load, memory, disks, GPU, network traffic, adapters, and grouped top processes on Linux.
pub use crate::gpu::Gpu;
pub use smooth_core::stats::{By, Instance, Process};
use smooth_core::stats::{self as core_stats, Sample};
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::time::Instant;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disk {
    pub letter: char,
    pub label: String,
    pub free: u64,
    pub total: u64,
    pub busy: f32,
    pub mount: String,
}

impl Disk {
    pub fn name(&self) -> String {
        if !self.label.is_empty() {
            self.label.clone()
        } else if !self.mount.is_empty() {
            self.mount.clone()
        } else {
            format!("{}:", self.letter)
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub cpu: f32,
    pub uptime: i64,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disks: Vec<Disk>,
    pub down: f64,
    pub up: f64,
    pub adapter: String,
    pub gpus: Vec<Gpu>,
}

#[derive(Clone, Debug, Default)]
pub struct Ask {
    pub disks: bool,
    pub disk_activity: bool,
    pub adapter: String,
    pub gpu: bool,
    pub card: String,
    pub celsius: bool,
    pub top: Option<(By, HashSet<u32>)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub id: String,
    pub name: String,
}

pub fn adapters() -> Vec<Adapter> {
    let Ok(entries) = std::fs::read_dir("/sys/class/net") else { return vec![] };
    let mut out: Vec<Adapter> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name == "lo" || name.starts_with("docker") || name.starts_with("veth") || name.starts_with("br-") {
                return None;
            }
            Some(Adapter { id: name.clone(), name })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub struct Sampler {
    cpu: (u64, u64),
    net: Option<(u64, u64, String, Instant)>,
    drives: HashMap<String, (u64, Instant)>,
    per_process: HashMap<u32, u64>,
    process_total: u64,
    cards: crate::gpu::Cards,
}

impl Default for Sampler {
    fn default() -> Self {
        Self {
            cpu: (0, 0),
            net: None,
            drives: HashMap::new(),
            per_process: HashMap::new(),
            process_total: 0,
            cards: crate::gpu::Cards::default(),
        }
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

fn uptime_secs() -> i64 {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map(|v| v as i64)
        .unwrap_or(0)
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

fn traffic(wanted: &str) -> (u64, u64, String) {
    let Ok(s) = std::fs::read_to_string("/proc/net/dev") else { return (0, 0, String::new()) };
    let (mut rx, mut tx) = (0u64, 0u64);
    let mut chosen = String::new();
    for line in s.lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else { continue };
        let name = iface.trim();
        if !wanted.is_empty() {
            if name != wanted {
                continue;
            }
        } else if name == "lo" || name.starts_with("docker") || name.starts_with("veth") || name.starts_with("br-") {
            continue;
        }
        let cols: Vec<u64> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
        if cols.len() >= 9 {
            rx += cols[0];
            tx += cols[8];
            if chosen.is_empty() && (cols[0] > 0 || cols[8] > 0) {
                chosen = name.to_string();
            }
        }
    }
    if !wanted.is_empty() {
        chosen = wanted.to_string();
    }
    (rx, tx, chosen)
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
    pub fn rest(&mut self) {
        self.cards.rest();
    }

    pub fn sample(&mut self, ask: &Ask) -> Stats {
        let (idle, total) = cpu_times();
        let (di, dt) = (idle.saturating_sub(self.cpu.0), total.saturating_sub(self.cpu.1));
        let first = self.cpu.1 == 0;
        self.cpu = (idle, total);
        let (mem_used, mem_total) = mem_info();
        let (rx, tx, adapter) = traffic(&ask.adapter);
        let now = Instant::now();
        let (mut down, mut up) = (0.0, 0.0);
        if let Some((r0, t0, ref prev_adapter, at)) = self.net {
            if prev_adapter == &adapter {
                let s = (now - at).as_secs_f64().max(0.001);
                down = rx.saturating_sub(r0) as f64 / s;
                up = tx.saturating_sub(t0) as f64 / s;
            }
        }
        self.net = Some((rx, tx, adapter.clone(), now));
        let disks = if ask.disks {
            let mut list = disks_with_dev();
            if ask.disk_activity {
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
        let gpus = if ask.gpu {
            self.cards.sample(ask.celsius, &ask.card)
        } else {
            self.cards.rest();
            vec![]
        };
        Stats {
            cpu: if first || dt == 0 { 0.0 } else { (1.0 - di as f32 / dt as f32).clamp(0.0, 1.0) },
            uptime: uptime_secs(),
            mem_used,
            mem_total,
            disks,
            down,
            up,
            adapter,
            gpus,
        }
    }

    pub fn clear_top(&mut self) {
        self.per_process.clear();
        self.process_total = 0;
    }

    pub fn top(&mut self, n: usize, by: By, windows: &HashSet<u32>) -> Vec<Process> {
        if by == By::Gpu {
            self.cards.refresh_procs();
        }
        let mut samples: Vec<Sample> = vec![];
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
                let parent: u32 = fields[1].parse().unwrap_or(0);
                let utime: u64 = fields[11].parse().unwrap_or(0);
                let stime: u64 = fields[12].parse().unwrap_or(0);
                let starttime: u64 = fields[19].parse().unwrap_or(0);
                let rss_pages: u64 = fields[21].parse().unwrap_or(0);
                let used = utime + stime;
                let memory = rss_pages * page_size;
                let cpu = self.per_process.get(&pid).map_or(0.0, |old| (used.saturating_sub(*old) as f32 / dt as f32).clamp(0.0, 1.0));
                seen.insert(pid, used);
                samples.push(Sample {
                    id: Instance { pid, started: starttime },
                    parent,
                    exe,
                    cpu,
                    memory,
                });
            }
        }
        self.per_process = seen;
        self.process_total = total;
        core_stats::top(&samples, windows, n, by, |all| {
            let pids: Vec<u32> = all.iter().map(|i| i.pid).collect();
            self.cards.program(&pids)
        })
    }
}

pub fn may_end(p: &Process) -> bool {
    let me = std::process::id();
    !p.all.is_empty() && p.all.iter().all(|i| i.pid > 1 && i.pid != me && !crate::wins::is_shell(i.pid))
}

pub fn end(p: &Process) -> bool {
    if !may_end(p) {
        return false;
    }
    let mut ok = false;
    for inst in &p.all {
        if crate::wins::end(inst.pid) {
            ok = true;
        }
    }
    ok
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
    let mut seen_devs = HashSet::new();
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
        out.push((Disk { letter, label, free, total, busy: 0.0, mount: mount.to_string() }, short_dev));
    }
    if out.is_empty() {
        if let Some((free, total)) = statvfs("/") {
            out.push((Disk { letter: '/', label: "System".into(), free, total, busy: 0.0, mount: "/".into() }, String::new()));
        }
    }
    out.truncate(6);
    out
}

pub fn disks() -> Vec<Disk> {
    disks_with_dev().into_iter().map(|(d, _)| d).collect()
}
