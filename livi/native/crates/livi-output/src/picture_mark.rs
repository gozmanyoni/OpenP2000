// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: the main screen's first picture, as a file beside the host's socket.
//!
//! The OpenP2000 UI covers the video layer until it learns that the picture is there. It learned
//! that from core only, and on the car (2026-12-19, run19/run20) core took the host's "screen
//! started" up 3.4 s and 6.4 s late, so the driver saw the connecting card for 6.8-7.3 s over a
//! running picture. At its first picture the host now also writes [`FILE`] in its socket's
//! directory (the runtime dir, beside `core.sock`): one line, the boot clock (`[uptime]`) in ms.
//! The UI reads it while a new session waits for its picture and shows the projection then,
//! whatever core is doing. The file goes at the host's start; the UI takes only a mark newer
//! than the session it waits for. `LIVI_PICTURE_MARK=0`: no file.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The file's name in the runtime dir.
pub const FILE: &str = "picture-main";

static DIR: OnceLock<PathBuf> = OnceLock::new();

fn enabled() -> bool {
    std::env::var("LIVI_PICTURE_MARK").map_or(true, |v| v.trim() != "0")
}

/// The host starts with its socket at `sock_path`: an old mark goes, new ones go beside it.
pub fn start(sock_path: &Path) {
    if !enabled() {
        return;
    }
    let Some(dir) = sock_path.parent().filter(|d| !d.as_os_str().is_empty()) else {
        return;
    };
    let _ = std::fs::remove_file(dir.join(FILE));
    let _ = DIR.set(dir.to_path_buf());
}

/// The main screen's first picture is out, at `at_ms` on the boot clock.
pub fn shown(at_ms: Option<u64>) {
    if let (Some(dir), Some(at)) = (DIR.get(), at_ms) {
        if let Err(e) = write(dir, at) {
            eprintln!("[output] picture mark not written: {e}");
        }
    }
}

/// Written in place by a rename, so a reader never sees half a line.
fn write(dir: &Path, at_ms: u64) -> std::io::Result<()> {
    let tmp = dir.join(format!(".{FILE}.tmp"));
    std::fs::write(&tmp, format!("{at_ms}\n"))?;
    std::fs::rename(&tmp, dir.join(FILE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_is_one_line_of_ms_written_in_place() {
        let dir = std::env::temp_dir().join(format!("picture-mark-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write(&dir, 21_560).unwrap();
        write(&dir, 21_627).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(FILE)).unwrap(), "21627\n");
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [FILE]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
