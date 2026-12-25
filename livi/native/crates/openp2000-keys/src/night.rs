// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Day or night for core, from the car's headlights.
//!
//! Shared source: `openp2000-keys` uses it as a module, and the framebuffer UI
//! (`livi-ui/examples/openp2000_simulator.rs`, `--core`) includes this same
//! file, because it reads the listener's FIFO in place of `openp2000-keys`.

use livi_core_proto::config::NIGHT_MODE_KEYS;
use livi_core_proto::message::Action;
use serde_json::{Map, Value};

/// Tells core day or night over its own socket: the change of the settings that core itself
/// makes when the car's API says so (`night_modes_from`). Up to LIVI 10 this was a request to
/// core's telemetry port, which LIVI 11 no longer has.
pub fn night_action(night: bool) -> Action {
    let modes: Map<String, Value> = NIGHT_MODE_KEYS
        .iter()
        .map(|key| (key.to_string(), night.into()))
        .collect();
    Action::SetConfig {
        patch: Value::Object(modes),
    }
}

#[cfg(test)]
mod tests {
    use livi_core_proto::config::{AppearanceMode, Config};

    use super::*;

    #[test]
    fn night_sets_every_night_mode_and_leaves_the_rest() {
        for night in [true, false] {
            let Action::SetConfig { patch } = night_action(night) else {
                panic!("a change of the settings");
            };
            // What core does with it (config_file.rs, `apply_patch`).
            let mut all = serde_json::to_value(Config::default()).unwrap();
            for (key, value) in patch.as_object().unwrap() {
                assert!(all.get(key).is_some(), "core has a setting {key}");
                all[key] = value.clone();
            }
            let mut cfg: Config = serde_json::from_value(all).unwrap();
            cfg.settle_night_modes(|key| patch.get(key).is_some());
            assert_eq!(cfg.night_modes(), [night; 4]);
            assert_eq!(cfg.appearance_mode, AppearanceMode::Auto);
        }
    }
}
