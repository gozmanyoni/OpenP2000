// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use livi_core_proto::message::Action;
use livi_core_proto::state::{Update, UpdatePhase};
use serde_json::Value;

use super::{DASH, info, mono};
use crate::i18n::Strings;
use crate::settings::sysinfo;
use crate::settings::value::patch;
use crate::settings::view::{Change, Facts, Row, RowKind};

pub fn about(t: &Strings, f: &Facts) -> Vec<Row> {
    let or_dash = |s: &str| {
        if s.trim().is_empty() {
            DASH.to_string()
        } else {
            s.to_string()
        }
    };
    let opt = |s: &Option<String>| {
        s.as_deref()
            .map_or_else(|| DASH.to_string(), str::to_string)
    };
    let mut sys = f.info.clone().unwrap_or_else(|| sysinfo::cached().clone());
    if f.info.is_none() {
        // The one value that moves on: read again, a few bytes.
        sys.uptime_secs = sysinfo::read_uptime(&sysinfo::root());
    }
    let pair = |a: &Option<String>, b: &Option<String>| match (a, b) {
        (Some(a), Some(b)) => format!("{a} · {b}"),
        (Some(x), None) | (None, Some(x)) => x.clone(),
        (None, None) => DASH.to_string(),
    };
    // OpenP2000 has its own version; LIVI's stays visible on its own row.
    let own = !f.openp2000_version.trim().is_empty();
    let shown = if own { &f.openp2000_version } else { &f.version };
    let build = match (f.sha.trim(), f.run.trim()) {
        ("", _) => or_dash(shown),
        (sha, "") => format!("{} ({sha})", or_dash(shown)),
        (sha, run) => format!("{} (#{run} · {sha})", or_dash(shown)),
    };
    let short = |id: &Option<String>| id.as_deref().map(|i| sysinfo::short(i, 8).to_string());
    let mut rows = vec![
        mono(t.t("settings.openp2000", "OpenP2000"), build),
        mono(
            t.t("settings.builtOn", "Commit date"),
            or_dash(&f.build_date),
        ),
        mono(t.t("settings.kernel", "Kernel"), opt(&sys.kernel_release)),
        mono(
            t.t("settings.kernelId", "Kernel image"),
            opt(&short(&sys.kernel_id)),
        ),
        mono(
            t.t("settings.rootImage", "Root image"),
            pair(&sys.root_variant, &short(&sys.root_id)),
        ),
        mono(
            t.t("settings.mcuFirmware", "MCU firmware"),
            opt(&sys.mcu_version),
        ),
        mono(t.t("settings.btChip", "Bluetooth chip"), opt(&sys.bt_chip)),
        mono(
            t.t("settings.btFirmware", "Bluetooth firmware"),
            opt(&sys.bt_firmware),
        ),
        mono(t.t("settings.bluez", "BlueZ"), opt(&sys.bluez)),
        mono(
            t.t("settings.wifiDriver", "Wi-Fi driver"),
            opt(&sys.wifi_driver),
        ),
        mono(
            t.t("settings.wifiFirmware", "Wi-Fi firmware"),
            opt(&sys.wifi_firmware),
        ),
        info(
            t.t("settings.wifiNetwork", "Wi-Fi network"),
            None,
            opt(&sys.ssid),
        ),
        info(
            t.t("settings.uptime", "Uptime"),
            None,
            sys.uptime_secs
                .map_or_else(|| DASH.to_string(), sysinfo::format_uptime),
        ),
    ];
    if own {
        rows.push(mono(t.t("settings.liviVersion", "LIVI"), or_dash(&f.version)));
    }
    rows.extend([
        info(t.t("settings.name", "Name"), None, or_dash(&f.name)),
        info(t.t("settings.url", "URL"), None, or_dash(&f.homepage)),
        info(
            t.t("settings.sourceCode", "Source code"),
            None,
            or_dash(&f.source),
        ),
    ]);
    if own {
        rows.push(info(
            t.t("settings.copyright", "Copyright"),
            None,
            or_dash(&f.openp2000_copyright),
        ));
        rows.push(info(
            t.t("settings.liviCopyright", "LIVI copyright"),
            None,
            or_dash(&f.copyright),
        ));
    } else {
        rows.push(info(
            t.t("settings.copyright", "Copyright"),
            None,
            or_dash(&f.copyright),
        ));
    }
    rows.extend([
        info(
            "Based on".into(),
            None,
            "LIVI by Lasse Heitgres (https://github.com/f-io/LIVI)".into(),
        ),
        info(
            t.t("settings.license", "License"),
            None,
            or_dash(&f.license),
        ),
        info(
            t.t("settings.warranty", "Warranty"),
            None,
            t.t(
                "settings.noWarranty",
                "None, to the extent permitted by law",
            ),
        ),
    ]);
    rows
}

pub fn link_speed(state: &Value, t: &Strings) -> Vec<Row> {
    let speed = &state["system"]["linkSpeed"];
    let leg = |mbps: &str, phy: &str| match speed[mbps].as_f64() {
        Some(m) => {
            let rate = format!("{m:.1} Mbps");
            match speed[phy].as_f64().filter(|p| *p > 0.0) {
                Some(p) => format!("{rate} · {p} PHY"),
                None => rate,
            }
        }
        None => DASH.to_string(),
    };
    vec![
        mono(
            t.t("settings.wifiLinkDown", "Link ↓"),
            leg("downMbps", "downRate"),
        ),
        mono(
            t.t("settings.wifiLinkUp", "Link ↑"),
            leg("upMbps", "upRate"),
        ),
    ]
}

pub fn audio(state: &Value, t: &Strings) -> Vec<Row> {
    let stream = &state["audio"];
    let number = |key: &str, unit: &str| match stream[key].as_u64() {
        Some(n) => format!("{n}{unit}"),
        None => DASH.to_string(),
    };
    let rate = match stream["rate"].as_f64() {
        Some(hz) => format!("{} kHz", hz / 1000.0),
        None => DASH.to_string(),
    };
    let codec = stream["codec"].as_str();
    let kind = match stream["buffered"].as_bool() {
        Some(true) => t.t("settings.audioBuffered", "Buffered"),
        Some(false) => t.t("settings.audioRealtime", "Realtime"),
        None => DASH.to_string(),
    };
    let bits = if stream["bits"].as_u64() == Some(0) {
        t.t("settings.audioBitDepthVariable", "Variable")
    } else {
        number("bits", " bit")
    };
    let (buffer_key, buffer_text) = if stream["buffered"].as_bool() == Some(false) {
        ("settings.audioLatency", "Output Latency")
    } else {
        ("settings.audioBuffer", "Buffer")
    };
    let target = stream["targetMs"].as_u64().filter(|ms| *ms > 0);
    let ahead = match (stream["bufferMs"].as_u64(), target) {
        (Some(ms), Some(target)) => {
            let off = (ms as f64 / target as f64 - 1.0) * 100.0;
            format!("{ms} ms ({off:+.0} %)")
        }
        (Some(ms), None) if ms > 0 => format!("{ms} ms"),
        _ => DASH.to_string(),
    };
    let target = target.map_or(DASH.to_string(), |ms| format!("{ms} ms"));
    let row = |key: &str, text: &str, icon: &'static str, value: String| Row {
        mono: true,
        ..info(t.t(key, text), Some(icon), value)
    };
    vec![
        row(
            "settings.audioCodec",
            "Codec",
            "audioCodec",
            codec.unwrap_or(DASH).to_string(),
        ),
        row(
            "settings.audioSampleRate",
            "Sample Rate",
            "audioSampleRate",
            rate,
        ),
        row("settings.audioBitDepth", "Bit Depth", "audioBitDepth", bits),
        row(
            "settings.audioChannels",
            "Channels",
            "audioChannels",
            number("channels", ""),
        ),
        row("settings.audioStream", "Stream", "audioStream", kind),
        row(buffer_key, buffer_text, "audioBuffer", ahead),
        row("settings.audioTarget", "Target", "audioTarget", target),
    ]
}

fn semver(v: &str) -> Option<[u64; 3]> {
    let mut it = v.trim().split('.').map(|p| p.parse::<u64>().ok());
    let out = [it.next()??, it.next()??, it.next()??];
    it.next().is_none().then_some(out)
}

fn same_build(installed: &str, release: &str) -> bool {
    let a = installed.trim().to_lowercase();
    let b = release.trim().to_lowercase();
    if a.is_empty() || b.is_empty() || a == "dev" {
        return false;
    }
    let n = a.len().min(b.len());
    a[..n] == b[..n]
}

fn build_tag(run: &str, sha: &str) -> String {
    let parts: Vec<String> = [
        (!run.is_empty()).then(|| format!("#{run}")),
        (!sha.trim().is_empty()).then(|| sha.trim().to_string()),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!(" ({})", parts.join(" · "))
    }
}

struct Plan {
    update: Update,
    nightly: bool,
    order: Option<std::cmp::Ordering>,
    in_flight: bool,
    error: String,
}

fn plan(state: &Value, t: &Strings, f: &Facts) -> Plan {
    let update: Update = serde_json::from_value(state["update"].clone()).unwrap_or_default();
    let nightly = state["config"]["updateNightly"].as_bool() == Some(true);
    let latest = update.latest.clone().unwrap_or_default();
    let has_url = latest.url.is_some();
    let order = if nightly {
        has_url.then(|| {
            if same_build(&f.sha, &latest.commit) {
                std::cmp::Ordering::Equal
            } else {
                std::cmp::Ordering::Less
            }
        })
    } else {
        match (semver(&f.version), semver(&latest.version)) {
            (Some(a), Some(b)) if has_url => Some(a.cmp(&b)),
            _ => None,
        }
    };
    let error = if update.phase == UpdatePhase::Error {
        update
            .error
            .clone()
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| t.t("softwareUpdate.updateFailed", "Update failed"))
    } else {
        String::new()
    };
    let in_flight = !matches!(update.phase, UpdatePhase::Idle | UpdatePhase::Error);
    Plan {
        update,
        nightly,
        order,
        in_flight,
        error,
    }
}

pub fn update(state: &Value, t: &Strings, f: &Facts) -> Vec<Row> {
    let p = plan(state, t, f);
    let latest = p.update.latest.clone().unwrap_or_default();
    let available = if latest.version.is_empty() {
        DASH.to_string()
    } else if p.nightly {
        let short: String = latest.commit.chars().take(7).collect();
        format!("{}{}", latest.version, build_tag(&latest.run, &short))
    } else {
        latest.version.clone()
    };
    let downgrade = p.order == Some(std::cmp::Ordering::Greater);
    let can_update = p.order.is_some_and(|o| o.is_ne()) && !p.in_flight;
    let mut out = vec![
        info(
            t.t("softwareUpdate.installedVersion", "Installed"),
            None,
            format!("{}{}", f.version, build_tag(&f.run, &f.sha)),
        ),
        info(
            t.t("softwareUpdate.availableVersion", "Available"),
            None,
            available,
        ),
        Row {
            kind: RowKind::Switch,
            label: t.t("softwareUpdate.channelNightly", "Nightly"),
            checked: p.nightly,
            enabled: !p.in_flight,
            change: Some(Change::Config(patch(
                "updateNightly",
                Value::from(!p.nightly),
            ))),
            action: Some(Action::CheckUpdate),
            ..Row::default()
        },
        Row {
            kind: RowKind::Button,
            label: t.t("softwareUpdate.check", "Check for Updates"),
            button: t.t("softwareUpdate.refresh", "Refresh"),
            outlined: true,
            enabled: !p.in_flight,
            action: Some(Action::CheckUpdate),
            ..Row::default()
        },
        Row {
            kind: RowKind::Button,
            label: t.t("softwareUpdate.install", "Install"),
            button: if p.order == Some(std::cmp::Ordering::Equal) {
                t.t("softwareUpdate.upToDate", "Up to date")
            } else if downgrade {
                t.t("softwareUpdate.downgrade", "Downgrade")
            } else {
                t.t("softwareUpdate.update", "Update")
            },
            enabled: can_update,
            action: Some(Action::DownloadUpdate),
            ..Row::default()
        },
    ];
    let could_not_check = p.update.checked && !p.update.checking && latest.url.is_none();
    let message = if !p.error.is_empty() {
        p.error.clone()
    } else if could_not_check {
        t.t(
            "softwareUpdate.couldNotCheckLatestRelease",
            "Could not check latest release.",
        )
    } else {
        String::new()
    };
    if !message.is_empty() {
        out.push(Row {
            alert: !p.error.is_empty(),
            ..info(message, None, String::new())
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn facts() -> Facts {
        Facts {
            version: "9.5.0".into(),
            sha: "0f404b2".into(),
            run: "41".into(),
            ..Facts::default()
        }
    }

    fn state(update: Value, nightly: bool) -> Value {
        json!({ "config": { "updateNightly": nightly }, "update": update })
    }

    fn known_nothing() -> Facts {
        Facts {
            info: Some(sysinfo::SystemInfo::default()),
            ..facts()
        }
    }

    #[test]
    fn about_shows_our_versions_beside_the_credits() {
        let f = Facts {
            build_date: "2026-12-07".into(),
            openp2000_version: "0.1.0".into(),
            openp2000_copyright: "© 2026 Yoni Gozman (OpenP2000)".into(),
            copyright: "© 2025–2026 Lasse Heitgres".into(),
            info: Some(sysinfo::SystemInfo {
                kernel_release: Some("6.12.118-p2000".into()),
                kernel_id: Some("eb99c8a1e4f992db".into()),
                root_variant: Some("nand".into()),
                root_id: Some("896c25c4037999390826".into()),
                mcu_version: Some("bmwCIC_250707B000".into()),
                bt_chip: Some("RTL8761B".into()),
                bt_firmware: Some("0xdfc6d922".into()),
                wifi_driver: Some("rtw_8821cu".into()),
                wifi_firmware: Some("24.11.0".into()),
                ssid: Some("OpenP2000-CIC".into()),
                uptime_secs: Some(7500),
                ..Default::default()
            }),
            ..facts()
        };
        let rows = about(&Strings::new("en"), &f);
        let get = |l: &str| rows.iter().find(|r| r.label == l).map(|r| r.value.as_str());
        assert_eq!(get("OpenP2000"), Some("0.1.0 (#41 · 0f404b2)"));
        assert_eq!(get("LIVI"), Some("9.5.0"), "the base stays visible");
        assert_eq!(get("Copyright"), Some("© 2026 Yoni Gozman (OpenP2000)"));
        assert_eq!(get("LIVI copyright"), Some("© 2025–2026 Lasse Heitgres"));
        assert_eq!(get("Commit date"), Some("2026-12-07"));
        assert_eq!(get("Kernel"), Some("6.12.118-p2000"));
        assert_eq!(get("Kernel image"), Some("eb99c8a1"));
        assert_eq!(get("Root image"), Some("nand · 896c25c4"));
        assert_eq!(get("MCU firmware"), Some("bmwCIC_250707B000"));
        assert_eq!(get("Bluetooth chip"), Some("RTL8761B"));
        assert_eq!(get("Bluetooth firmware"), Some("0xdfc6d922"));
        assert_eq!(get("BlueZ"), Some(DASH), "unknown, not hidden");
        assert_eq!(get("Wi-Fi driver"), Some("rtw_8821cu"));
        assert_eq!(get("Wi-Fi firmware"), Some("24.11.0"));
        assert_eq!(get("Wi-Fi network"), Some("OpenP2000-CIC"));
        assert_eq!(get("Uptime"), Some("2 h 5 min"));
        assert!(
            rows.iter().any(|r| r.value.contains("Lasse Heitgres")),
            "the credit stays"
        );
    }

    #[test]
    fn about_without_an_openp2000_version_is_livis() {
        let rows = about(&Strings::new("en"), &known_nothing());
        let get = |l: &str| rows.iter().find(|r| r.label == l).map(|r| r.value.as_str());
        assert_eq!(get("OpenP2000"), Some("9.5.0 (#41 · 0f404b2)"));
        assert_eq!(get("LIVI"), None);
        assert_eq!(get("LIVI copyright"), None);
    }

    #[test]
    fn the_buffer_shows_how_far_it_is_off_its_target() {
        let value = |audio: Value, label: &str| {
            let rows = super::audio(&json!({ "audio": audio }), &Strings::new("en"));
            rows.into_iter().find(|r| r.label == label).unwrap().value
        };
        let held = json!({ "buffered": true, "bufferMs": 250, "targetMs": 200 });
        assert_eq!(value(held.clone(), "Buffer"), "250 ms (+25 %)");
        assert_eq!(value(held, "Target"), "200 ms");
        let free = json!({ "buffered": true, "bufferMs": 250 });
        assert_eq!(value(free.clone(), "Buffer"), "250 ms");
        assert_eq!(value(free, "Target"), DASH);
        let unheld = json!({ "buffered": true, "bufferMs": 0 });
        assert_eq!(value(unheld, "Buffer"), DASH);
        let empty = json!({ "buffered": true, "bufferMs": 0, "targetMs": 200 });
        assert_eq!(value(empty, "Buffer"), "0 ms (-100 %)");
    }

    #[test]
    fn about_shows_the_legal_notices() {
        let rows = about(&Strings::new("en"), &known_nothing());
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        for label in [
            "Source code",
            "Copyright",
            "Based on",
            "License",
            "Warranty",
        ] {
            assert!(labels.contains(&label), "{label} missing");
        }
        assert!(
            rows.iter()
                .any(|row| row.value == "LIVI by Lasse Heitgres (https://github.com/f-io/LIVI)")
        );
    }

    #[test]
    fn a_newer_release_offers_an_update() {
        let s = state(
            json!({ "latest": { "version": "9.6.0", "commit": "abc", "run": "50", "url": "u" },
                "checking": false, "checked": true, "phase": "idle", "received": 0, "total": 0 }),
            false,
        );
        let rows = update(&s, &Strings::new("en"), &facts());
        assert_eq!(rows[0].value, "9.5.0 (#41 · 0f404b2)");
        assert_eq!(rows[4].button, "Update");
        assert!(rows[4].enabled);
    }

    #[test]
    fn the_same_nightly_is_up_to_date() {
        let s = state(
            json!({ "latest": { "version": "9.5.0", "commit": "0f404b2ffff", "run": "41", "url": "u" },
                "checking": false, "checked": true, "phase": "idle", "received": 0, "total": 0 }),
            true,
        );
        let rows = update(&s, &Strings::new("en"), &facts());
        assert_eq!(rows[4].button, "Up to date");
        assert!(!rows[4].enabled);
    }

    #[test]
    fn link_speed_names_the_phy_rate_when_known() {
        let s = json!({ "system": { "linkSpeed": { "downMbps": 42.24, "downRate": 866, "upMbps": 3.0, "upRate": 0 } } });
        let rows = link_speed(&s, &Strings::new("en"));
        assert_eq!(rows[0].value, "42.2 Mbps · 866 PHY");
        assert_eq!(rows[1].value, "3.0 Mbps");
    }
}
