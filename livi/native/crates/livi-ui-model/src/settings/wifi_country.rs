// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
//
// OpenP2000 (fork only): the owner's Wi-Fi country on the P2000 (the P2000
// research tree: research/wifi-country-20261212.md).
//
// One source of truth, shared with the unit's own scripts and its web page:
//
//   /lib/p2000/wifi-country.tab   the in-car table of the NAND kernel's
//                                 initramfs (install/wifi-country.tab): per
//                                 country the band, channel and power cap the
//                                 access point uses inside a car, `|` fields
//   /var/lib/openp2000/wifi-country.conf   the owner's choice in the root, one
//                                 line `country=XX` (00 = not set), kept in the
//                                 NAND state by `p2000-state flash-sync`
//   /run/p2000-ap.info            what the access point runs now (country,
//                                 band, channel), written by the flash carry
//
// The rows are checked exactly as the flash carry (`flash-carry.sh fc_row`)
// and the web interface (`webui/src/wifi.c`) check them, so that no screen
// offers a country the unit would refuse: band 2.4 with channel 1, 6 or 11,
// or band 5 with channel 36, and no power cap ("-"); the first row of a code
// counts. The choice is written like the web interface writes it (a new
// file in the same directory, flushed, renamed over the old one).
//
// The UI runs outside the root (mounted at /newroot), so the default paths
// are seen from there. Tests move them: OPENP2000_WIFI_COUNTRY_TAB,
// OPENP2000_WIFI_COUNTRY_FILE, OPENP2000_AP_INFO.

use std::io::Write;
use std::path::{Path, PathBuf};

pub const TABLE: &str = "/lib/p2000/wifi-country.tab";
pub const FILE: &str = "/newroot/var/lib/openp2000/wifi-country.conf";
pub const AP_INFO: &str = "/run/p2000-ap.info";
/// The code of "no country chosen" (the regulatory database's worldwide domain).
pub const NOT_SET: &str = "00";
/// The largest setting file the flash carry reads (`fc_country`).
const FILE_MAX: u64 = 256;
/// The largest table the web interface reads (`TAB_MAX`).
const TABLE_MAX: u64 = 32768;

fn env_path(var: &str, default: &str) -> PathBuf {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(default), PathBuf::from)
}

pub fn table_path() -> PathBuf {
    env_path("OPENP2000_WIFI_COUNTRY_TAB", TABLE)
}

pub fn file_path() -> PathBuf {
    env_path("OPENP2000_WIFI_COUNTRY_FILE", FILE)
}

fn info_path() -> PathBuf {
    env_path("OPENP2000_AP_INFO", AP_INFO)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Band {
    Ghz24,
    Ghz5,
}

impl Band {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "2.4" => Some(Self::Ghz24),
            "5" => Some(Self::Ghz5),
            _ => None,
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::Ghz24 => "2.4 GHz",
            Self::Ghz5 => "5 GHz",
        }
    }
}

/// One usable row of the in-car table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Country {
    pub code: String,
    pub name: String,
    pub band: Band,
    pub channel: u8,
    /// One sentence for the screen (the table's note).
    pub note: String,
}

/// A code as the unit takes it: `00`, or two capital letters.
pub fn code_ok(code: &str) -> bool {
    let b = code.as_bytes();
    b.len() == 2 && (b == b"00" || b.iter().all(u8::is_ascii_uppercase))
}

fn row_ok(band: Band, channel: u8, cap: &str) -> bool {
    cap == "-"
        && match band {
            Band::Ghz24 => matches!(channel, 1 | 6 | 11),
            Band::Ghz5 => channel == 36,
        }
}

/// The usable rows of a table, in file order, each code once (its first row).
pub fn parse_table(text: &str) -> Vec<Country> {
    let mut out: Vec<Country> = Vec::new();
    for line in text.lines() {
        let line = line.trim_start_matches([' ', '\t']);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.splitn(7, '|').collect();
        if f.len() < 7 {
            continue;
        }
        let (Some(band), Ok(channel)) = (Band::parse(f[2]), f[3].parse::<u8>()) else {
            continue;
        };
        if !code_ok(f[0]) || !row_ok(band, channel, f[4]) || out.iter().any(|c| c.code == f[0]) {
            continue;
        }
        out.push(Country {
            code: f[0].to_string(),
            name: f[1].to_string(),
            band,
            channel,
            note: f[5].to_string(),
        });
    }
    out
}

/// The table of this system; empty without one.
pub fn load_table() -> Vec<Country> {
    let path = table_path();
    let fits = std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= TABLE_MAX);
    if !fits {
        return Vec::new();
    }
    std::fs::read_to_string(path).map_or_else(|_| Vec::new(), |t| parse_table(&t))
}

/// Whether this system has the table (the P2000's NAND kernel).
pub fn available() -> bool {
    table_path().is_file()
}

/// The code a setting file holds as the flash carry reads it: the first
/// `country=` line's value without a CR, if it is a code; `00` otherwise.
pub fn parse_saved(text: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix("country="))
        .map(|v| v.trim_end_matches('\r'))
        .filter(|v| code_ok(v))
        .unwrap_or(NOT_SET)
        .to_string()
}

/// The saved choice (`00` when there is none, or the file is not a plain
/// file of at most 256 bytes).
pub fn saved() -> String {
    let path = file_path();
    match std::fs::symlink_metadata(&path) {
        Ok(m) if m.file_type().is_file() && m.len() <= FILE_MAX => {
            std::fs::read_to_string(path).map_or_else(|_| NOT_SET.into(), |t| parse_saved(&t))
        }
        _ => NOT_SET.into(),
    }
}

/// Writes `country=CODE` as the web interface does. The code must be a row of
/// `table` (the caller's copy of the table of this system).
pub fn write(code: &str, table: &[Country]) -> std::io::Result<()> {
    if !code_ok(code) || !table.iter().any(|c| c.code == code) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a country of the in-car table",
        ));
    }
    write_to(&file_path(), code)
}

fn write_to(path: &Path, code: &str) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        // the root's /var/lib exists in every image; only the last directory is made here
        match std::fs::create_dir(dir) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".new");
    let tmp = PathBuf::from(tmp);
    let _ = std::fs::remove_file(&tmp);
    let result = (|| {
        // create_new: O_CREAT|O_EXCL, which never follows a link left at the name
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&tmp)?;
        f.write_all(format!("country={code}\n").as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// What the access point runs now (`/run/p2000-ap.info`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub code: String,
    pub band: Band,
    pub channel: u8,
}

pub fn parse_running(text: &str) -> Option<Running> {
    let val = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix('=')))
            .map(str::trim)
    };
    let code = val("country").filter(|c| code_ok(c))?;
    let band = Band::parse(val("band")?)?;
    let channel = val("channel")?.parse().ok().filter(|&c| c > 0)?;
    Some(Running {
        code: code.to_string(),
        band,
        channel,
    })
}

pub fn running() -> Option<Running> {
    std::fs::read_to_string(info_path())
        .ok()
        .and_then(|t| parse_running(&t))
}

/// The row of a code; `00` when the code has none (as the flash carry falls back).
pub fn row<'a>(table: &'a [Country], code: &str) -> Option<&'a Country> {
    table
        .iter()
        .find(|c| c.code == code)
        .or_else(|| table.iter().find(|c| c.code == NOT_SET))
}

/// "Australia: Wi-Fi 5 GHz", or "Not chosen: Wi-Fi 2.4 GHz".
pub fn describe(table: &[Country], code: &str) -> String {
    match (code == NOT_SET, row(table, code)) {
        (false, Some(c)) if c.code == code => format!("{}: Wi-Fi {}", c.name, c.band.text()),
        (_, Some(c)) => format!("Not chosen: Wi-Fi {}", c.band.text()),
        (_, None) => "Not chosen".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAB: &str = "# a comment\n\
        \n\
        00|Not set (worldwide)|2.4|6|-|No country chosen: 2.4 GHz.|src\n\
        AU|Australia|5|36|-|5 GHz channel 36 is allowed in a car.|src\n\
        \t# indented comment\n\
        DE|Germany|2.4|6|-|In a car 5 GHz is allowed only up to 40 mW.|src|extra|fields\n\
        AU|Australia again|2.4|6|-|second row of a code|src\n\
        US|United States|5|36|17|capped|src\n\
        NZ|New Zealand|5|52|-|DFS|src\n\
        CA|Canada|2.4|13|-|channel 13|src\n\
        JP|Japan|5 |36|-|bad band|src\n\
        de|lower|2.4|6|-|lower case|src\n\
        GB|United Kingdom|2.4|6|-\n\
        FR|France|2.4|6|-|In a car 5 GHz is allowed only up to 40 mW.|src\n";

    #[test]
    fn the_table_is_read_as_the_flash_carry_and_the_web_page_read_it() {
        let t = parse_table(TAB);
        let codes: Vec<&str> = t.iter().map(|c| c.code.as_str()).collect();
        assert_eq!(
            codes,
            ["00", "AU", "DE", "FR"],
            "capped, DFS, channel 13, bad band, lower case and short rows are refused"
        );
        assert_eq!(t[1].name, "Australia", "the first row of a code counts");
        assert_eq!((t[1].band, t[1].channel), (Band::Ghz5, 36));
        assert_eq!(t[2].note, "In a car 5 GHz is allowed only up to 40 mW.");
    }

    #[test]
    fn a_saved_choice_is_read_as_the_flash_carry_reads_it() {
        assert_eq!(parse_saved("country=AU\n"), "AU");
        assert_eq!(parse_saved("x=1\ncountry=US\r\ncountry=DE\n"), "US");
        for bad in [
            "",
            "country=de",
            "country=DEU",
            "country=A",
            "country=`id`",
            "country=AU;reboot",
            "country= AU",
        ] {
            assert_eq!(parse_saved(bad), "00", "{bad:?}");
        }
        assert_eq!(parse_saved("country=00"), "00");
    }

    #[test]
    fn the_running_access_point_is_read() {
        assert_eq!(
            parse_running("country=AU\nband=5\nchannel=36\n"),
            Some(Running {
                code: "AU".into(),
                band: Band::Ghz5,
                channel: 36
            })
        );
        assert_eq!(
            parse_running("country=00\nband=2.4\nchannel=6\n").map(|r| r.band),
            Some(Band::Ghz24)
        );
        assert_eq!(parse_running("country=00\nband=3\nchannel=6\n"), None);
        assert_eq!(parse_running("band=5\nchannel=36\n"), None);
    }

    #[test]
    fn the_choice_is_written_as_the_web_page_writes_it() {
        let dir = std::env::temp_dir().join(format!("wifi-country-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("openp2000/wifi-country.conf");
        write_to(&path, "AU").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "country=AU\n");
        write_to(&path, "DE").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "country=DE\n");
        assert!(!dir.join("openp2000/wifi-country.conf.new").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_row_of_the_table_can_be_saved() {
        let t = parse_table(TAB);
        assert!(write("US", &t).is_err(), "a refused row");
        assert!(write("ZZ", &t).is_err());
        assert!(write("au", &t).is_err());
    }

    #[test]
    fn a_choice_is_described_with_its_band() {
        let t = parse_table(TAB);
        assert_eq!(describe(&t, "AU"), "Australia: Wi-Fi 5 GHz");
        assert_eq!(describe(&t, "00"), "Not chosen: Wi-Fi 2.4 GHz");
        assert_eq!(
            describe(&t, "ZZ"),
            "Not chosen: Wi-Fi 2.4 GHz",
            "a code without a row runs as 00"
        );
        assert_eq!(describe(&[], "AU"), "Not chosen");
    }
}
