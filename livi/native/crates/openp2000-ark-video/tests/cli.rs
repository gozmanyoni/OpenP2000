// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SERIAL: AtomicU64 = AtomicU64::new(0);

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("openp2000-video-{}-{serial}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn both_cli_ingresses_emit_the_same_encoded_annex_b_and_never_claim_hardware() {
    let temp = Temp::new();
    let config = [
        1, 66, 0, 30, 0xff, 0xe1, 0, 2, 0x67, 0x42, 1, 0, 2, 0x68, 0xce,
    ];
    let cp = [0, 0, 0, 2, 0x65, 0x88];
    let expected = [
        0, 0, 0, 1, 0x67, 0x42, 0, 0, 0, 1, 0x68, 0xce, 0, 0, 0, 1, 0x65, 0x88,
    ];
    std::fs::write(temp.0.join("avcc"), config).unwrap();
    std::fs::write(temp.0.join("cp"), cp).unwrap();
    std::fs::write(temp.0.join("aa"), expected).unwrap();
    for source in ["cp", "aa"] {
        let output = temp.0.join(format!("{source}.h264"));
        let mut command = Command::new(env!("CARGO_BIN_EXE_openp2000-h264"));
        command
            .args(["prepare", "--source", source, "--input"])
            .arg(temp.0.join(source))
            .arg("--output")
            .arg(&output);
        if source == "cp" {
            command.arg("--config").arg(temp.0.join("avcc"));
        }
        let result = command.output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(std::fs::read(output).unwrap(), expected);
        assert!(String::from_utf8_lossy(&result.stdout).contains("\"hardware_executed\":false"));
    }
}

#[test]
fn malformed_packets_never_publish_an_output_file() {
    let temp = Temp::new();
    std::fs::write(temp.0.join("bad"), [0, 0, 1]).unwrap();
    let output = temp.0.join("bad.h264");
    let result = Command::new(env!("CARGO_BIN_EXE_openp2000-h264"))
        .args(["prepare", "--source", "aa", "--input"])
        .arg(temp.0.join("bad"))
        .arg("--output")
        .arg(&output)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(!output.exists());
}

#[test]
fn replay_refuses_to_overwrite_an_existing_output() {
    let temp = Temp::new();
    std::fs::write(temp.0.join("aa"), [0, 0, 1, 0x65]).unwrap();
    let output = temp.0.join("existing");
    std::fs::write(&output, b"keep").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_openp2000-h264"))
        .args(["prepare", "--source", "aa", "--input"])
        .arg(temp.0.join("aa"))
        .arg("--output")
        .arg(&output)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(std::fs::read(output).unwrap(), b"keep");
}
