// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use std::path::{Path, PathBuf};

use crate::system::privileged;

const BT_ROLES: &str = "monitor.bluez.properties = {
  bluez5.roles = [ a2dp_sink a2dp_source hfp_ag ]
}
";

fn bt_roles_file(home: &Path) -> PathBuf {
    home.join(".config/wireplumber/wireplumber.conf.d/99-livi-hfp.conf")
}

fn write_bt_roles(file: &Path) -> std::io::Result<bool> {
    if std::fs::read_to_string(file).is_ok_and(|current| current == BT_ROLES) {
        return Ok(false);
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, BT_ROLES)?;
    Ok(true)
}

/// `LIVI_WIREPLUMBER_ROLES_SHIPPED=1`: the image already gives WirePlumber these Bluetooth
/// roles (a system wireplumber.conf.d file read at its start), so core neither writes the
/// per-user file nor restarts WirePlumber through systemd.
fn roles_shipped(var: Option<String>) -> bool {
    var.is_some_and(|v| v.trim() == "1")
}

pub fn prepare() {
    if !cfg!(target_os = "linux") {
        return;
    }
    if roles_shipped(std::env::var("LIVI_WIREPLUMBER_ROLES_SHIPPED").ok()) {
        return;
    }
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return;
    };
    let file = bt_roles_file(&home);
    match write_bt_roles(&file) {
        Ok(false) => {}
        Ok(true) => {
            println!("[setup] {} written, restarting wireplumber", file.display());
            tokio::spawn(async {
                let restart = privileged::quietly(
                    &privileged::systemctl(),
                    &["--user", "restart", "wireplumber"],
                )
                .await;
                if !restart {
                    eprintln!("[setup] wireplumber did not restart");
                }
            });
        }
        Err(e) => eprintln!("[setup] {} not written: {e}", file.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::config_file::tests::TempDir;

    #[test]
    fn shipped_roles_are_named_by_one() {
        assert!(!roles_shipped(None));
        assert!(!roles_shipped(Some("0".into())));
        assert!(roles_shipped(Some("1".into())));
    }

    #[test]
    fn the_roles_are_written_once() {
        let dir = TempDir::new();
        let file = bt_roles_file(&dir.0);
        assert!(write_bt_roles(&file).unwrap());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), BT_ROLES);
        assert!(!write_bt_roles(&file).unwrap());
        std::fs::write(&file, "old").unwrap();
        assert!(write_bt_roles(&file).unwrap());
    }
}
