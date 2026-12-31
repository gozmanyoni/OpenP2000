// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The owner's own pictures of the car on Home, uploaded in the web interface
//! (`kernel-boot/k612/webui/src/carplay.c`): `home-summer.img` and
//! `home-winter.img`, a PNG or a JPEG each, in place of the built-in pictures
//! of the sports car. They are kept in the NAND state (NAND_STATE_COPY). One
//! that is missing, too long or not a picture leaves the built-in one.
//!
//! The web interface does not talk to this program: the files are looked at
//! whenever Home opens ([`changed`]). OPENP2000_HOME_PICTURE_DIR moves them.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use livi_ui_model::settings::tyres::Tyres;

const DIR: &str = "/newroot/var/lib/openp2000";
const DIR_ENV: &str = "OPENP2000_HOME_PICTURE_DIR";
/// The web interface's limit too.
const MAX_BYTES: u64 = 49_152;
/// Larger than any it makes; what decodes to more is not ours.
const MAX_SIZE: (u32, u32) = (1280, 600);

/// When each was written, and its length.
type Stamp = [Option<(SystemTime, u64)>; 2];

/// The files Home's picture was last made from.
static SHOWN: Mutex<Option<Stamp>> = Mutex::new(None);

fn dir() -> PathBuf {
    std::env::var_os(DIR_ENV).filter(|v| !v.is_empty()).map_or_else(|| PathBuf::from(DIR), PathBuf::from)
}

fn file(dir: &Path, tyres: Tyres) -> PathBuf {
    dir.join(format!("home-{}.img", tyres.key()))
}

fn stamp(dir: &Path) -> Stamp {
    [Tyres::Summer, Tyres::Winter].map(|tyres| {
        let meta = std::fs::symlink_metadata(file(dir, tyres)).ok().filter(std::fs::Metadata::is_file)?;
        Some((meta.modified().ok()?, meta.len()))
    })
}

fn read(dir: &Path, tyres: Tyres) -> Option<image::RgbaImage> {
    let path = file(dir, tyres);
    // (no link and no pipe)
    std::fs::symlink_metadata(&path).ok().filter(std::fs::Metadata::is_file)?;
    let mut bytes = Vec::new();
    std::fs::File::open(&path).ok()?.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    let picture = decode(&bytes);
    if picture.is_none() {
        eprintln!("openp2000-ui: {} is not a picture for Home", path.display());
    }
    picture
}

fn decode(bytes: &[u8]) -> Option<image::RgbaImage> {
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let reader = || image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok();
    let (width, height) = reader()?.into_dimensions().ok()?;
    if width == 0 || height == 0 || width > MAX_SIZE.0 || height > MAX_SIZE.1 {
        return None;
    }
    Some(reader()?.decode().ok()?.into_rgba8())
}

/// The owner's picture for these tyres.
pub(crate) fn own(tyres: Tyres) -> Option<image::RgbaImage> {
    read(&dir(), tyres)
}

/// Whether there is a file for these tyres.
pub(crate) fn there(tyres: Tyres) -> bool {
    file(&dir(), tyres).is_file()
}

/// Home's picture is being made from the files as they are now.
pub(crate) fn seen() {
    *SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(stamp(&dir()));
}

/// The files are not those Home's picture was made from.
pub(crate) fn changed() -> bool {
    SHOWN.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|shown| shown != stamp(&dir()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn only_a_picture_of_a_sensible_size_is_taken() {
        assert_eq!(decode(&png(400, 186)).map(|i| i.dimensions()), Some((400, 186)));
        assert_eq!(decode(&png(1300, 10)), None, "too wide");
        assert_eq!(decode(b"GIF89a"), None);
        assert_eq!(decode(&png(400, 186)[..60]), None, "cut short");
        let mut long = png(400, 186);
        long.resize(MAX_BYTES as usize + 1, 0);
        assert_eq!(decode(&long), None, "too long");
    }

    /// 3x2 pixels as the page packs a cut-out car (webui/ui/picture.js): a PNG with a palette
    /// of 4 bits a pixel, whose colours have an alpha.
    #[test]
    fn a_picture_with_a_palette_keeps_its_transparency() {
        #[rustfmt::skip]
        let bytes = [
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 3, 0, 0, 0, 2, 4,
            3, 0, 0, 0, 111, 90, 123, 41, 0, 0, 0, 9, 80, 76, 84, 69, 0, 0, 0, 250, 250, 250, 200,
            10, 20, 163, 188, 150, 143, 0, 0, 0, 3, 116, 82, 78, 83, 0, 128, 255, 236, 247, 179, 24,
            0, 0, 0, 17, 73, 68, 65, 84, 120, 1, 1, 6, 0, 249, 255, 0, 32, 16, 0, 32, 16, 1, 54, 0,
            97, 228, 183, 151, 107, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ];
        let picture = decode(&bytes).unwrap();
        assert_eq!(picture.dimensions(), (3, 2));
        for row in picture.rows() {
            let row: Vec<_> = row.map(|p| p.0).collect();
            assert_eq!(row, [[200, 10, 20, 255], [0, 0, 0, 0], [250, 250, 250, 128]]);
        }
    }

    #[test]
    fn a_new_file_and_a_removed_one_are_noticed() {
        let dir = std::env::temp_dir().join(format!("openp2000-home-picture-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let none = stamp(&dir);
        assert_eq!(none, [None, None]);
        std::fs::write(file(&dir, Tyres::Winter), png(400, 186)).unwrap();
        let one = stamp(&dir);
        assert!(one[0].is_none() && one[1].is_some());
        assert!(read(&dir, Tyres::Winter).is_some() && read(&dir, Tyres::Summer).is_none());
        std::fs::remove_file(file(&dir, Tyres::Winter)).unwrap();
        assert_eq!(stamp(&dir), none);
        std::fs::remove_dir(&dir).unwrap();
    }
}
