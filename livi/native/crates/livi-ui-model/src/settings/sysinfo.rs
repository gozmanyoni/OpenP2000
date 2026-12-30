// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Versions of the parts of the P2000 system, for Settings > System > About.
//!
//! Read once, the first time the page is built, from files the system already
//! has: nothing is started, written or polled, and every value is optional.
//! Paths are those of the UI's own mount namespace (the initramfs, with the
//! root image at `/newroot`); `OPENP2000_INFO_ROOT` puts a directory in front
//! of all of them (the simulator's `--check` points it at a mock tree).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SystemInfo {
    /// `uname -r`.
    pub kernel_release: Option<String>,
    /// Our kernel id (hex), from the device tree or the initramfs.
    pub kernel_id: Option<String>,
    /// `variant=` of the root image's `etc/p2000-root-nand` (or "stick").
    pub root_variant: Option<String>,
    /// `source_sha256=` of that file.
    pub root_id: Option<String>,
    /// MCU version string announced as 13/32, from the listener's log.
    pub mcu_version: Option<String>,
    pub bt_chip: Option<String>,
    pub bt_firmware: Option<String>,
    pub bluez: Option<String>,
    pub wifi_driver: Option<String>,
    pub wifi_firmware: Option<String>,
    pub ssid: Option<String>,
    pub uptime_secs: Option<u64>,
}

/// Where the root image is mounted, seen from the UI.
const NEWROOT: &str = "/newroot";

pub fn root() -> PathBuf {
    std::env::var_os("OPENP2000_INFO_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Read once per process (the first time About is built).
pub fn cached() -> &'static SystemInfo {
    static INFO: OnceLock<SystemInfo> = OnceLock::new();
    INFO.get_or_init(|| SystemInfo::read(&root()))
}

fn at(root: &Path, path: &str) -> PathBuf {
    root.join(path.trim_start_matches('/'))
}

fn text(root: &Path, path: &str, cap: u64) -> Option<String> {
    let mut b = Vec::new();
    std::fs::File::open(at(root, path))
        .ok()?
        .take(cap)
        .read_to_end(&mut b)
        .ok()?;
    Some(String::from_utf8_lossy(&b).into_owned())
}

impl SystemInfo {
    pub fn read(root: &Path) -> Self {
        let mut i = SystemInfo {
            kernel_release: text(root, "/proc/sys/kernel/osrelease", 256)
                .map(|s| s.trim().to_string()),
            kernel_id: text(root, "/proc/device-tree/p2000,kernel-id", 256)
                .or_else(|| text(root, "/etc/p2000-kernel-id", 256))
                .and_then(|s| parse_id(&s)),
            ..Self::default()
        };
        let root_file = [
            format!("{NEWROOT}/etc/p2000-root-nand"),
            "/etc/p2000-root-nand".into(),
        ]
        .iter()
        .find_map(|p| text(root, p, 4096));
        match root_file {
            Some(t) => (i.root_variant, i.root_id) = parse_root_nand(&t),
            None => {
                let stick = [
                    format!("{NEWROOT}/etc/p2000-root"),
                    "/etc/p2000-root".into(),
                ]
                .iter()
                .find_map(|p| text(root, p, 512));
                i.root_variant = stick.map(|_| "stick".to_string());
            }
        }
        i.mcu_version = text(root, "/var/log/mcu.log", 512 * 1024).and_then(|t| parse_mcu_log(&t));
        let log = kernel_log(root);
        i.bt_chip = parse_bt_chip(&log);
        i.bt_firmware = parse_bt_firmware(&log);
        i.wifi_firmware = parse_wifi_firmware(&log);
        i.bluez = [
            format!("{NEWROOT}/var/lib/dpkg/status"),
            "/var/lib/dpkg/status".into(),
        ]
        .iter()
        .find_map(|p| text(root, p, 4 << 20))
        .and_then(|t| parse_dpkg_version(&t, "bluez"));
        i.wifi_driver = std::fs::read_link(at(root, "/sys/class/net/wlan0/device/driver"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        i.ssid = hostapd_conf(root).and_then(|c| parse_ssid(&c));
        i.uptime_secs = read_uptime(root);
        i
    }
}

pub fn read_uptime(root: &Path) -> Option<u64> {
    parse_uptime(&text(root, "/proc/uptime", 128)?)
}

/// The kernel log as lines: `/dev/kmsg` read until it would block (one record
/// per read), or a plain file standing for it.
fn kernel_log(root: &Path) -> Vec<String> {
    use std::os::unix::fs::OpenOptionsExt;
    #[cfg(target_os = "linux")]
    const O_NONBLOCK: i32 = 0o4000;
    #[cfg(not(target_os = "linux"))]
    const O_NONBLOCK: i32 = 4;
    let Ok(mut f) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(at(root, "/dev/kmsg"))
    else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    let mut buf = vec![0u8; 16384];
    for _ in 0..8192 {
        match f.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                for l in String::from_utf8_lossy(&buf[..n]).lines() {
                    lines.push(kmsg_text(l).to_string());
                }
            }
        }
    }
    lines
}

/// "6,123,456789,-;Bluetooth: hci0: ..." -> the message; other lines as they are.
fn kmsg_text(line: &str) -> &str {
    match line.split_once(';') {
        Some((head, msg))
            if !head.is_empty()
                && head.bytes().all(|b| {
                    b.is_ascii_digit() || b == b',' || b == b'-' || b.is_ascii_alphabetic()
                })
                && head.contains(',') =>
        {
            msg
        }
        _ => line,
    }
}

/// The hostapd configuration of the running access point (its pid file names
/// the process, whose command line names the file); only the `ssid=` line is
/// ever kept. The passphrase in the same file is not read into the page.
fn hostapd_conf(root: &Path) -> Option<String> {
    hostapd_conf_text(root).map(|t| {
        t.lines()
            .filter(|l| l.starts_with("ssid="))
            .collect::<Vec<_>>()
            .join("\n")
    })
}

/// The whole hostapd configuration (passphrase included): only for
/// Settings > System > Web interface's "Show Wi-Fi password"
/// (`web_setting::wifi_credentials`), never for About.
pub(crate) fn hostapd_conf_text(root: &Path) -> Option<String> {
    let from_process = text(root, "/var/run/hostapd.pid", 32)
        .and_then(|p| p.trim().parse::<u32>().ok())
        .and_then(|pid| std::fs::read(at(root, &format!("/proc/{pid}/cmdline"))).ok())
        .and_then(|raw| {
            raw.split(|b| *b == 0)
                .rev()
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .find(|a| a.ends_with(".conf"))
        });
    from_process
        .into_iter()
        .chain([
            "/carry/hostapd.conf".to_string(),
            "/tmp/hostapd-essential.conf".into(),
        ])
        .find_map(|p| text(root, &p, 16384).filter(|t| parse_ssid(t).is_some()))
}

// ---- parsers (pure) ----------------------------------------------------------

/// A hex id (device-tree strings end in NUL).
pub fn parse_id(s: &str) -> Option<String> {
    let id = s.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_ascii_lowercase())
}

/// `variant=nand` and `source_sha256=...` of `etc/p2000-root-nand`.
pub fn parse_root_nand(t: &str) -> (Option<String>, Option<String>) {
    let get = |key: &str| {
        t.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    (get("variant"), get("source_sha256"))
}

/// The newest `version "bmwCIC_250707B000...."` the listener logged for the MCU's
/// 13/32 frame. The text after the name is the frame's strap bytes shown as
/// dots or characters; the name is the leading word.
pub fn parse_mcu_log(t: &str) -> Option<String> {
    t.lines()
        .filter(|l| l.contains(" rx 13/32 "))
        .filter_map(|l| {
            let rest = &l[l.find("version \"")? + 9..];
            let quoted = &rest[..rest.rfind('"')?];
            let name = quoted.trim_start_matches('.');
            let own = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
            // "PCM3.0PDK241024B" has a dot of its own; behind a name with "_" it is a strap byte.
            let end = name
                .char_indices()
                .find(|&(i, c)| {
                    let digit = name[i + c.len_utf8()..].starts_with(|n: char| n.is_ascii_digit());
                    !(own(c) || (c == '.' && digit && !name[..i].contains('_')))
                })
                .map_or(name.len(), |(i, _)| i);
            (end >= 4).then(|| name[..end].to_string())
        })
        .next_back()
}

fn token_after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = &line[line.find(key)? + key.len()..];
    let end = rest
        .find(|c: char| c.is_whitespace() || c == ',')
        .unwrap_or(rest.len());
    Some(&rest[..end]).filter(|t| !t.is_empty())
}

/// "RTL: loading rtl_bt/rtl8761b_fw.bin" -> "RTL8761B"; else `lmp_subver=8761` -> "RTL8761".
pub fn parse_bt_chip(log: &[String]) -> Option<String> {
    let loaded = log.iter().rev().find_map(|l| {
        let name = token_after(l, "RTL: loading rtl_bt/")?;
        let stem = name
            .strip_suffix("_fw.bin")
            .or_else(|| name.strip_suffix("_fw"))?;
        stem.starts_with("rtl").then(|| stem.to_ascii_uppercase())
    });
    loaded.or_else(|| {
        log.iter()
            .rev()
            .find_map(|l| token_after(l, "RTL: examining ").and(token_after(l, "lmp_subver=")))
            .map(|v| format!("RTL{v}"))
    })
}

/// "Bluetooth: hci0: RTL: fw version 0x7f4e9b4a" -> "0x7f4e9b4a".
pub fn parse_bt_firmware(log: &[String]) -> Option<String> {
    log.iter()
        .rev()
        .find_map(|l| token_after(l, "RTL: fw version "))
        .map(str::to_string)
}

/// "rtw_8821cu 1-1:1.0: Firmware version 24.11.0, H2C version 12" -> "24.11.0".
pub fn parse_wifi_firmware(log: &[String]) -> Option<String> {
    log.iter()
        .rev()
        .filter(|l| l.contains("rtw_"))
        .find_map(|l| token_after(l, "Firmware version "))
        .map(str::to_string)
}

/// The `ssid=` line of a hostapd configuration (not `ssid2=`, not
/// `ignore_broadcast_ssid=`).
pub fn parse_ssid(conf: &str) -> Option<String> {
    conf.lines()
        .find_map(|l| l.strip_prefix("ssid="))
        .map(|s| s.trim_end_matches('\r').to_string())
        .filter(|s| !s.is_empty())
}

/// Upstream version of a package in a dpkg `status` file ("2:5.82-1" -> "5.82").
pub fn parse_dpkg_version(status: &str, package: &str) -> Option<String> {
    let want = format!("Package: {package}");
    status
        .split("\n\n")
        .find(|s| s.lines().next() == Some(want.as_str()))
        .and_then(|s| {
            let v = s.lines().find_map(|l| l.strip_prefix("Version: "))?;
            let v = v.split_once(':').map_or(v, |(_, r)| r);
            Some(v.split(['-', '+', '~']).next().unwrap_or(v).to_string()).filter(|v| !v.is_empty())
        })
}

pub fn parse_uptime(s: &str) -> Option<u64> {
    let secs: f64 = s.split_whitespace().next()?.parse().ok()?;
    (secs.is_finite() && secs >= 0.0).then_some(secs as u64)
}

pub fn format_uptime(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    match (d, h) {
        (0, 0) if m == 0 => format!("{secs} s"),
        (0, 0) => format!("{m} min"),
        (0, _) => format!("{h} h {m} min"),
        _ => format!("{d} d {h} h"),
    }
}

/// First `n` characters of an id.
pub fn short(id: &str, n: usize) -> &str {
    id.get(..n).unwrap_or(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(|l| kmsg_text(l).to_string()).collect()
    }

    #[test]
    fn the_mcu_version_is_the_last_13_32_frame() {
        let log = "listening on /dev/ttyS2 (receive only), GPIO 5 reverse input off\n\
   1.234 rx 13/21 seq 00: fa 00 13 21 01 00 af  key 00 pressed\n\
   2.047 rx 13/32 seq 00: fa 00 13 32 10 62 6d 77 43 49 43 5f 32 35 30 37 30 37 42 30 30 30 00 01 af  version \"bmwCIC_250707B000..\"\n\
   2.100 rx 13/30 seq 01: fa 01 13 30 00 af  end of announcements\n\
  60.001 rx 13/32 seq 00: fa 00 13 32 10 62 af  version \".bmwCIC_250707B000.A\"\n";
        assert_eq!(parse_mcu_log(log).as_deref(), Some("bmwCIC_250707B000"));
        let pcm = "   2.357 rx 13/32 seq 07: fa 07 af  version \"PCM3.0PDK241025B \"\n";
        assert_eq!(parse_mcu_log(pcm).as_deref(), Some("PCM3.0PDK241025B"));
        assert_eq!(parse_mcu_log("   1.0 rx 13/21 seq 00: fa\n"), None);
        assert_eq!(parse_mcu_log(""), None);
    }

    #[test]
    fn the_root_image_file_gives_the_variant_and_the_source_hash() {
        let t = "variant=nand\nsource_sha256=896c25c4037999390826ca361bd2c739576ef5b53611d3981985ca53d91fc161\n\
modules_sha256=8f1c\nkmod_tar_sha256=becb\nkernel_ids=ae9ee292 eb99c8a1 \nmcu_ready=1\nstate_flash=1\n";
        let (v, id) = parse_root_nand(t);
        assert_eq!(v.as_deref(), Some("nand"));
        assert_eq!(id.as_deref().map(|i| short(i, 8)), Some("896c25c4"));
        assert_eq!(parse_root_nand(""), (None, None));
    }

    #[test]
    fn the_kernel_id_comes_from_a_device_tree_string() {
        let id = "eb99c8a1e4f992db7a3e6540bec54a2b97f8f3b7b58b5e003957c2a0028acde9";
        assert_eq!(parse_id(&format!("{id}\0")).as_deref(), Some(id));
        assert_eq!(parse_id("not an id\0"), None);
        assert_eq!(parse_id("\0"), None);
    }

    #[test]
    fn the_radios_are_read_from_the_kernel_log() {
        let log = lines(
            "6,120,5000000,-;Bluetooth: hci0: RTL: examining hci_ver=0a hci_rev=000b lmp_ver=0a lmp_subver=8761\n\
6,121,5100000,-;Bluetooth: hci0: RTL: rom_version status=0 version=1\n\
6,122,5200000,-;Bluetooth: hci0: RTL: loading rtl_bt/rtl8761b_fw.bin\n\
6,123,5300000,-;Bluetooth: hci0: RTL: loading rtl_bt/rtl8761b_config.bin\n\
6,124,5400000,-;Bluetooth: hci0: RTL: fw version 0xdfc6d922\n\
6,200,9000000,-;rtw_8821cu 2-1:1.0: Firmware version 24.11.0, H2C version 12\n\
 SUBSYSTEM=bluetooth\n",
        );
        assert_eq!(parse_bt_chip(&log).as_deref(), Some("RTL8761B"));
        assert_eq!(parse_bt_firmware(&log).as_deref(), Some("0xdfc6d922"));
        assert_eq!(parse_wifi_firmware(&log).as_deref(), Some("24.11.0"));
        let only_examined = lines(
            "Bluetooth: hci0: RTL: examining hci_ver=0a hci_rev=000b lmp_ver=0a lmp_subver=8761\n",
        );
        assert_eq!(parse_bt_chip(&only_examined).as_deref(), Some("RTL8761"));
        assert_eq!(parse_bt_firmware(&only_examined), None);
        assert_eq!(parse_wifi_firmware(&[]), None);
    }

    #[test]
    fn the_ssid_is_only_the_ssid_line() {
        let conf =
            "interface=wlan0\nssid=OpenP2000-CIC\nignore_broadcast_ssid=0\nwpa_passphrase=secret\n";
        assert_eq!(parse_ssid(conf).as_deref(), Some("OpenP2000-CIC"));
        assert_eq!(parse_ssid("ssid2=6162\nignore_broadcast_ssid=0\n"), None);
    }

    #[test]
    fn bluez_is_the_upstream_version_in_the_dpkg_status() {
        let status = "Package: bluez-obexd\nStatus: install ok installed\nVersion: 5.99-1\n\n\
Package: bluez\nStatus: install ok installed\nVersion: 1:5.82-1+b1\nDepends: x\n\nPackage: zlib\nVersion: 1\n";
        assert_eq!(parse_dpkg_version(status, "bluez").as_deref(), Some("5.82"));
        assert_eq!(parse_dpkg_version(status, "nothing"), None);
    }

    #[test]
    fn uptime_is_short() {
        assert_eq!(parse_uptime("12345.67 23456.78\n"), Some(12345));
        assert_eq!(parse_uptime("x"), None);
        assert_eq!(format_uptime(45), "45 s");
        assert_eq!(format_uptime(7500), "2 h 5 min");
        assert_eq!(format_uptime(200_000), "2 d 7 h");
    }

    #[test]
    fn a_missing_tree_gives_unknowns() {
        let i = SystemInfo::read(Path::new("/nonexistent-openp2000-info-root"));
        assert_eq!(i, SystemInfo::default());
    }
}
