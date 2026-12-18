// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: the media host's start, in its log (output.log): when the process is up, how long
//! GStreamer's start took and whether it reused the plugin registry or scanned plugins and wrote
//! it, when it reached core, and its first answers. With uptime stamps, to line up with
//! livi-core.log (the phone's screen SETUP waits for the first answer).

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Seconds since boot, as `12.345` (`?` where there is no /proc/uptime).
pub fn uptime() -> String {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|t| t.split_whitespace().next().map(str::to_owned))
        .and_then(|s| s.parse::<f64>().ok())
        .map_or_else(|| "?".into(), |s| format!("{s:.3}"))
}

/// OpenP2000: seconds since boot to the millisecond, on the clock of `[uptime N]` in
/// livi-core.log (`/proc/uptime` has centiseconds).
pub fn uptime_precise() -> String {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let clock = libc::CLOCK_BOOTTIME;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let clock = libc::CLOCK_MONOTONIC;
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime only writes the timespec it is given.
    if unsafe { libc::clock_gettime(clock, &mut ts) } != 0 {
        return "?".into();
    }
    format!("{}.{:03}", ts.tv_sec, ts.tv_nsec / 1_000_000)
}

/// The registry files GStreamer reads and writes: `GST_REGISTRY`, else every
/// `registry.*.bin` in `<cache>/gstreamer-1.0` (the name carries the CPU GStreamer was built
/// for), with what identifies one version of each (inode, size, mtime).
pub type Snapshot = BTreeMap<PathBuf, (u64, u64, i64, i64)>;

pub fn registry_paths(env: Option<&str>, cache: &Path) -> Vec<PathBuf> {
    if let Some(file) = env.filter(|f| !f.is_empty()) {
        return vec![PathBuf::from(file)];
    }
    let dir = cache.join("gstreamer-1.0");
    let mut found: Vec<PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("registry.") && n.ends_with(".bin"))
        })
        .collect();
    found.sort();
    found
}

pub fn snapshot(paths: &[PathBuf]) -> Snapshot {
    paths
        .iter()
        .filter_map(|p| {
            let m = std::fs::metadata(p).ok()?;
            Some((p.clone(), (m.ino(), m.size(), m.mtime(), m.mtime_nsec())))
        })
        .collect()
}

/// What GStreamer's start did to its registry, from the files before and after it.
pub fn registry_change(before: &Snapshot, after: &Snapshot) -> String {
    let size = |s: &Snapshot| s.values().next().map_or(0, |v| v.1);
    match (before.is_empty(), after.is_empty()) {
        (true, true) => "none written (plugins scanned, nothing kept)".into(),
        (true, false) => format!(
            "rebuilt: there was none, all plugins scanned ({} B written)",
            size(after)
        ),
        (false, true) => "gone after the start (plugins scanned, nothing kept)".into(),
        (false, false) if before == after => format!("reused ({} B, unchanged)", size(after)),
        (false, false) => format!(
            "updated: plugins new or changed since it was written were scanned ({} -> {} B)",
            size(before),
            size(after)
        ),
    }
}

/// The registry files of this process's environment (HOME and XDG_CACHE_HOME as GLib reads them).
pub fn registry_files() -> Vec<PathBuf> {
    registry_paths(
        std::env::var("GST_REGISTRY").ok().as_deref(),
        &glib::user_cache_dir(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Dir {
        fn new(tag: &str) -> Self {
            let d =
                std::env::temp_dir().join(format!("livi-startlog-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(d.join("gstreamer-1.0")).unwrap();
            Self(d)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_the_registry_by_its_cpu_name_or_the_variable() {
        let d = Dir::new("paths");
        std::fs::write(d.0.join("gstreamer-1.0/registry.armv8l.bin"), b"x").unwrap();
        std::fs::write(d.0.join("gstreamer-1.0/other.bin"), b"x").unwrap();
        assert_eq!(
            registry_paths(None, &d.0),
            vec![d.0.join("gstreamer-1.0/registry.armv8l.bin")]
        );
        assert_eq!(
            registry_paths(Some("/tmp/r.bin"), &d.0),
            vec![PathBuf::from("/tmp/r.bin")]
        );
        assert_eq!(
            registry_paths(Some(""), &d.0).len(),
            1,
            "an empty GST_REGISTRY is not a path"
        );
        assert!(registry_paths(None, &d.0.join("nowhere")).is_empty());
    }

    #[test]
    fn tells_reused_rebuilt_and_updated_apart() {
        let d = Dir::new("change");
        let reg = d.0.join("gstreamer-1.0/registry.armv8l.bin");
        let paths = || registry_paths(None, &d.0);
        let none = snapshot(&paths());
        assert!(registry_change(&none, &none).starts_with("none written"));

        std::fs::write(&reg, vec![1u8; 100]).unwrap();
        let first = snapshot(&paths());
        assert!(registry_change(&none, &first).starts_with("rebuilt"));
        assert!(registry_change(&first, &snapshot(&paths())).starts_with("reused (100 B"));

        // GStreamer writes a new file and renames it over the old one
        let tmp = d.0.join("gstreamer-1.0/registry.armv8l.bin.new");
        std::fs::write(&tmp, vec![2u8; 120]).unwrap();
        std::fs::rename(&tmp, &reg).unwrap();
        let after = snapshot(&paths());
        assert!(registry_change(&first, &after).starts_with("updated"));
        assert!(registry_change(&first, &after).contains("100 -> 120 B"));

        std::fs::remove_file(&reg).unwrap();
        assert!(registry_change(&after, &snapshot(&paths())).starts_with("gone"));
    }

    #[test]
    fn uptime_is_seconds_or_unknown() {
        let u = uptime();
        assert!(u == "?" || u.parse::<f64>().is_ok(), "{u}");
    }

    #[test]
    fn the_precise_uptime_has_milliseconds() {
        let u = uptime_precise();
        let (_, ms) = u.split_once('.').unwrap();
        assert_eq!(ms.len(), 3, "{u}");
        assert!(u.parse::<f64>().is_ok(), "{u}");
    }
}
