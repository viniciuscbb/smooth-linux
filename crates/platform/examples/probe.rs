//! Prints what the Linux platform layer sees on this machine.
fn main() {
    let what = std::env::args().nth(1).unwrap_or_else(|| "all".into());
    if what == "all" || what == "util" {
        println!("look: {:?}", smooth_platform::util::system_look());
        println!("user: {}", smooth_platform::util::user_name());
        println!("data_dir: {}", smooth_platform::util::data_dir().display());
        println!("monitors: {:?}", smooth_platform::util::monitors());
    }
    if what == "all" || what == "wallpaper" {
        println!("wallpaper: {:?}", smooth_platform::wallpaper::current(0, 0));
        println!("choices: {} wallpapers", smooth_platform::wallpaper::choices(20).len());
    }
    if what == "all" || what == "stats" {
        let mut s = smooth_platform::stats::Sampler::default();
        let st = s.sample(&smooth_platform::stats::Ask {
            disks: true,
            disk_activity: true,
            gpu: true,
            celsius: true,
            ..Default::default()
        });
        println!("stats: cpu={:.1}% mem={:.1}/{:.1} GB disks={} gpus={}", st.cpu * 100.0, st.mem_used as f64 / 1e9, st.mem_total as f64 / 1e9, st.disks.len(), st.gpus.len());
        for d in &st.disks {
            println!("  disk '{}' ({}): {:.1}/{:.1} GB free", d.letter, d.label, d.free as f64 / 1e9, d.total as f64 / 1e9);
        }
        for g in &st.gpus {
            println!("  gpu '{}': {:.0}% mem={:.1}/{:.1} GB temp={:?}", g.name, g.load * 100.0, g.used as f64 / 1e9, g.total as f64 / 1e9, g.celsius);
        }
    }
    if what == "all" || what == "apps" {
        let apps = smooth_platform::apps::installed();
        println!("apps: {} installed, {} steam, {} pins", apps.len(), smooth_platform::apps::steam().len(), smooth_platform::apps::taskbar_pins().len());
        for a in apps.iter().take(5) {
            println!("  - {} ({})", a.name, a.id);
        }
    }
    if what == "all" || what == "power" {
        println!("battery: {:?}", smooth_platform::power::battery());
        println!("mode: {:?}", smooth_platform::power::mode());
    }
}
