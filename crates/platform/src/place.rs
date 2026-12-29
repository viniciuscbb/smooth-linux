//! Approximate location via GeoClue2 D-Bus (when enabled by the user in system privacy settings).
use crate::Result;
use std::process::{Command, Stdio};

/// Latitude and longitude rounded to ~1 km for local weather.
pub fn here() -> Result<(f64, f64)> {
    // Only query GeoClue2 if GNOME Location Services are enabled.
    let enabled = Command::new("gsettings")
        .args(["get", "org.gnome.system.location", "enabled"])
        .stderr(Stdio::null())
        .output()
        .ok()
        .is_some_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true");
    if !enabled {
        return Err("Location services are disabled".into());
    }
    // Check GeoClue2 via `where-am-i` if installed (standard geoclue-2.0 helper).
    for bin in ["/usr/libexec/geoclue-2.0/demos/where-am-i", "/usr/lib/geoclue-2.0/demos/where-am-i"] {
        if std::path::Path::new(bin).is_file() {
            let out = Command::new(bin).args(["-t", "5"]).stderr(Stdio::null()).output().map_err(|e| e.to_string())?;
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                let (mut lat, mut lon) = (None, None);
                for line in text.lines() {
                    if let Some(v) = line.trim().strip_prefix("Latitude:") {
                        lat = v.trim().trim_end_matches('°').parse::<f64>().ok();
                    } else if let Some(v) = line.trim().strip_prefix("Longitude:") {
                        lon = v.trim().trim_end_matches('°').parse::<f64>().ok();
                    }
                }
                if let (Some(la), Some(lo)) = (lat, lon) {
                    return Ok((coarse(la), coarse(lo)));
                }
            }
        }
    }
    Err("Could not determine location".into())
}

fn coarse(degrees: f64) -> f64 {
    (degrees * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_place_is_only_told_roughly() {
        assert_eq!([52.123456, -0.004, -33.8688].map(super::coarse), [52.12, 0.0, -33.87]);
    }
}
