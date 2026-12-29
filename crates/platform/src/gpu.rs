//! Graphics card telemetry on Linux: NVIDIA (`nvidia-smi`), AMD (`/sys/class/drm` + `hwmon`),
//! and Intel (`/sys/class/drm` + `hwmon`), plus per-PID GPU utilization when available.
use smooth_core::gpu::Choice;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Instant;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Gpu {
    /// Stable identifier for this GPU until reboot.
    pub id: u64,
    pub name: String,
    /// 0–1.
    pub load: f32,
    pub used: u64,
    pub total: u64,
    /// Temperature in Celsius, if reported.
    pub celsius: Option<f32>,
}

fn has_nvidia_smi() -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| {
        Path::new("/dev/nvidiactl").exists()
            || Command::new("which")
                .arg("nvidia-smi")
                .stderr(Stdio::null())
                .output()
                .is_ok_and(|o| o.status.success())
    })
}

fn read_u64(p: &Path) -> Option<u64> {
    std::fs::read_to_string(p).ok()?.trim().parse().ok()
}

fn read_hwmon_temp(dev: &Path) -> Option<f32> {
    let hwmon = dev.join("hwmon");
    for entry in std::fs::read_dir(hwmon).ok()?.flatten() {
        let p = entry.path().join("temp1_input");
        if let Some(milli) = read_u64(&p) {
            let c = milli as f32 / 1000.0;
            if (1.0..150.0).contains(&c) {
                return Some(c);
            }
        }
    }
    None
}

fn drm_card_name(dev: &Path, vendor: &str, idx: u64) -> String {
    if let Ok(product) = std::fs::read_to_string(dev.join("product_name")) {
        let s = product.trim();
        if !s.is_empty() {
            return s.to_string();
        }
    }
    match vendor {
        "0x1002" => format!("AMD Radeon GPU {}", idx),
        "0x8086" => format!("Intel Graphics {}", idx),
        "0x10de" => format!("NVIDIA GPU {}", idx),
        _ => format!("GPU {}", idx),
    }
}

fn sample_nvidia(want_temp: bool) -> Vec<Gpu> {
    if !has_nvidia_smi() {
        return vec![];
    }
    let query = if want_temp {
        "index,name,utilization.gpu,memory.used,memory.total,temperature.gpu"
    } else {
        "index,name,utilization.gpu,memory.used,memory.total"
    };
    let Ok(out) = Command::new("nvidia-smi")
        .args([&format!("--query-gpu={query}"), "--format=csv,noheader,nounits"])
        .stderr(Stdio::null())
        .output()
    else {
        return vec![];
    };
    if !out.status.success() {
        return vec![];
    }
    let mut gpus = vec![];
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let cols: Vec<&str> = line.split(',').map(str::trim).collect();
        if cols.len() < 5 {
            continue;
        }
        let idx = cols[0].parse::<u64>().unwrap_or(gpus.len() as u64);
        let name = cols[1].replace("(R)", "").replace("(TM)", "").trim().to_string();
        let load = (cols[2].parse::<f32>().unwrap_or(0.0) / 100.0).clamp(0.0, 1.0);
        let used = cols[3].parse::<u64>().unwrap_or(0).saturating_mul(1024 * 1024);
        let total = cols[4].parse::<u64>().unwrap_or(0).saturating_mul(1024 * 1024);
        let celsius = cols.get(5).and_then(|s| s.parse::<f32>().ok()).filter(|t| (1.0..150.0).contains(t));
        gpus.push(Gpu { id: 0x10de_0000 + idx, name, load, used, total, celsius });
    }
    gpus
}

fn sample_drm(want_temp: bool, skip_nvidia: bool) -> Vec<Gpu> {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else { return vec![] };
    let mut cards: Vec<(u64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let rest = name.strip_prefix("card")?;
            if rest.contains('-') {
                return None;
            }
            let idx = rest.parse::<u64>().ok()?;
            Some((idx, e.path().join("device")))
        })
        .collect();
    cards.sort_by_key(|(idx, _)| *idx);

    let mut out = vec![];
    for (idx, dev) in cards {
        let vendor = std::fs::read_to_string(dev.join("vendor")).unwrap_or_default().trim().to_ascii_lowercase();
        if skip_nvidia && vendor == "0x10de" {
            continue;
        }
        // Only include real GPUs (with gpu_busy_percent, VRAM info, or known vendor)
        let busy = read_u64(&dev.join("gpu_busy_percent"));
        let vram_used = read_u64(&dev.join("mem_info_vram_used")).unwrap_or(0);
        let vram_total = read_u64(&dev.join("mem_info_vram_total")).unwrap_or(0);
        if busy.is_none() && vram_total == 0 && !matches!(vendor.as_str(), "0x1002" | "0x8086") {
            continue;
        }
        let load = busy.map_or(0.0, |b| (b as f32 / 100.0).clamp(0.0, 1.0));
        let celsius = if want_temp { read_hwmon_temp(&dev) } else { None };
        let name = drm_card_name(&dev, &vendor, idx);
        out.push(Gpu { id: 0x4452_4D00u64.wrapping_add(idx), name, load, used: vram_used, total: vram_total, celsius });
    }
    out
}

#[derive(Default)]
pub struct Cards {
    choice: Choice,
    shown: Option<u64>,
    pid_gpu: HashMap<u32, f32>,
    last_pid_poll: Option<Instant>,
}

impl Cards {
    pub fn rest(&mut self) {
        self.pid_gpu.clear();
        self.last_pid_poll = None;
    }

    pub fn sample(&mut self, celsius: bool, wanted: &str) -> Vec<Gpu> {
        let mut all = sample_nvidia(celsius);
        let has_nv = !all.is_empty();
        all.extend(sample_drm(celsius, has_nv));
        if all.is_empty() {
            self.shown = None;
            return all;
        }
        let loads: Vec<(u64, f32)> = all.iter().map(|g| (g.id, g.load)).collect();
        let chosen = if !wanted.is_empty() {
            all.iter().find(|g| g.name == wanted).map(|g| g.id)
        } else {
            None
        }
        .or_else(|| self.choice.next(&loads))
        .unwrap_or(all[0].id);
        self.shown = Some(chosen);
        if let Some(pos) = all.iter().position(|g| g.id == chosen) {
            if pos > 0 {
                let first = all.remove(pos);
                all.insert(0, first);
            }
        }
        all
    }

    pub fn program(&self, pids: &[u32]) -> f32 {
        if pids.is_empty() || self.pid_gpu.is_empty() {
            return 0.0;
        }
        pids.iter().filter_map(|p| self.pid_gpu.get(p)).copied().sum::<f32>().clamp(0.0, 1.0)
    }

    pub(crate) fn refresh_procs(&mut self) {
        if self.last_pid_poll.is_some_and(|t| t.elapsed().as_millis() < 1500) {
            return;
        }
        self.last_pid_poll = Some(Instant::now());
        self.pid_gpu.clear();
        if !has_nvidia_smi() {
            return;
        }
        if let Ok(out) = Command::new("nvidia-smi")
            .args(["pmon", "-c", "1", "-s", "u"])
            .stderr(Stdio::null())
            .output()
        {
            if out.status.success() {
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    let line = line.trim();
                    if line.is_empty() || line.starts_with('#') {
                        continue;
                    }
                    let cols: Vec<&str> = line.split_whitespace().collect();
                    if cols.len() >= 4 {
                        if let (Ok(pid), Ok(sm)) = (cols[1].parse::<u32>(), cols[3].parse::<f32>()) {
                            *self.pid_gpu.entry(pid).or_insert(0.0) += (sm / 100.0).clamp(0.0, 1.0);
                        }
                    }
                }
            }
        }
    }
}
