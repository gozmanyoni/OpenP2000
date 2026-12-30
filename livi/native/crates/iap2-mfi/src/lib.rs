// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use std::time::Duration;

pub const CHALLENGE_MIN: usize = 1;
pub const CHALLENGE_MAX: usize = 128;

pub const REG_DEVICE_VERSION: u8 = 0x00;
pub const REG_PROTOCOL_MAJOR: u8 = 0x02;
pub const REG_ERROR_CODE: u8 = 0x05;
pub const REG_AUTH_CONTROL_STATUS: u8 = 0x10;
pub const REG_SIGNATURE_LENGTH: u8 = 0x11;
pub const REG_SIGNATURE_DATA: u8 = 0x12;
pub const REG_CHALLENGE_LENGTH: u8 = 0x20;
pub const REG_CHALLENGE_DATA: u8 = 0x21;
pub const REG_CERT_LENGTH: u8 = 0x30;
pub const REG_CERT_DATA: u8 = 0x31;

pub const AUTH_START: u8 = 0x01;
pub const AUTH_DONE: u8 = 0x10;

pub const DEV_ADDR_CANDIDATES: [u16; 2] = [0x10, 0x11];

#[derive(Debug)]
pub enum MfiError {
    Timeout(String),
    ChallengeSize(usize),
    AuthFailed { error_code: Option<u8> },
    NoChip { probed: Vec<u16> },
    Io(String),
    File(String),
}

impl core::fmt::Display for MfiError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            MfiError::Timeout(what) => write!(f, "timeout during {what}"),
            MfiError::ChallengeSize(n) => write!(f, "challenge must be 1..=128 bytes, got {n}"),
            MfiError::AuthFailed {
                error_code: Some(c),
            } => {
                write!(f, "auth failed (error code 0x{c:02X})")
            }
            MfiError::AuthFailed { error_code: None } => {
                write!(f, "auth failed (error unreadable)")
            }
            MfiError::NoChip { probed } => {
                let addrs: Vec<String> = probed.iter().map(|a| format!("0x{a:02X}")).collect();
                write!(f, "no coprocessor answered at {}", addrs.join("/"))
            }
            MfiError::Io(e) => write!(f, "i2c io: {e}"),
            MfiError::File(e) => write!(f, "mfi files: {e}"),
        }
    }
}

impl std::error::Error for MfiError {}

pub trait AuthCoprocessor {
    fn protocol_major(&mut self) -> Result<u8, MfiError>;
    fn read_certificate(&mut self) -> Result<Vec<u8>, MfiError>;
    fn generate_challenge_response(&mut self, challenge: &[u8]) -> Result<Vec<u8>, MfiError>;
}

pub struct NoCoprocessor;

impl AuthCoprocessor for NoCoprocessor {
    fn protocol_major(&mut self) -> Result<u8, MfiError> {
        Err(MfiError::Io("no MFi coprocessor".into()))
    }
    fn read_certificate(&mut self) -> Result<Vec<u8>, MfiError> {
        Err(MfiError::Io("no MFi coprocessor".into()))
    }
    fn generate_challenge_response(&mut self, _challenge: &[u8]) -> Result<Vec<u8>, MfiError> {
        Err(MfiError::Io("no MFi coprocessor".into()))
    }
}

pub fn der_fits(head: &[u8], size: usize) -> bool {
    match head {
        [0x30, 0x82, hi, lo, ..] => {
            let body = u16::from_be_bytes([*hi, *lo]) as usize;
            body > 0 && 4 + body <= size
        }
        _ => false,
    }
}

/// OpenP2000: the chip's certificate, kept in memory after its first good read. It is constant
/// for a chip, and reading it takes about 0.1 s over the 100 kHz bus at every authentication.
/// Only a read that looks like a whole DER certificate is kept, and it is never written out or
/// logged; the signature is still computed by the chip every time.
#[derive(Default)]
pub struct CertificateCache(Option<Vec<u8>>);

impl CertificateCache {
    pub fn get_or_read(
        &mut self,
        read: impl FnOnce() -> Result<Vec<u8>, MfiError>,
    ) -> Result<Vec<u8>, MfiError> {
        if let Some(kept) = &self.0 {
            return Ok(kept.clone());
        }
        let read = read()?;
        if der_fits(&read, read.len()) {
            self.0 = Some(read.clone());
        }
        Ok(read)
    }
}

pub const BUSY_RETRY: Duration = Duration::from_micros(500);
pub const IO_TIMEOUT: Duration = Duration::from_secs(2);
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(200);
pub const AUTH_POLL: Duration = Duration::from_millis(10);
pub const AUTH_TIMEOUT: Duration = Duration::from_secs(3);

#[cfg(any(target_os = "linux", target_os = "android"))]
mod linux;
#[cfg(any(target_os = "linux", target_os = "android"))]
pub use linux::I2cCoprocessor;

pub mod ncm;
pub use ncm::NcmCoprocessor;

pub mod server;

#[cfg(feature = "files")]
pub mod file;
#[cfg(feature = "files")]
pub use file::FileCoprocessor;

#[cfg(test)]
mod tests {
    use super::{CertificateCache, MfiError, der_fits};

    const CERT: &[u8] = include_bytes!("testdata/certificate.p7b");

    #[test]
    fn the_certificate_is_read_from_the_chip_once() {
        let mut cache = CertificateCache::default();
        let mut reads = 0;
        for _ in 0..3 {
            let cert = cache
                .get_or_read(|| {
                    reads += 1;
                    Ok(CERT.to_vec())
                })
                .unwrap();
            assert_eq!(cert, CERT);
        }
        assert_eq!(reads, 1);
    }

    #[test]
    fn a_failed_or_torn_read_is_not_kept() {
        let mut cache = CertificateCache::default();
        assert!(
            cache
                .get_or_read(|| Err(MfiError::Io("bus".into())))
                .is_err()
        );
        let torn = CERT[..CERT.len() / 2].to_vec();
        assert_eq!(cache.get_or_read(|| Ok(torn.clone())).unwrap(), torn);
        let mut reads = 0;
        let cert = cache
            .get_or_read(|| {
                reads += 1;
                Ok(CERT.to_vec())
            })
            .unwrap();
        assert_eq!((cert, reads), (CERT.to_vec(), 1));
    }

    #[test]
    fn a_certificate_header_fits_its_length() {
        let cert = include_bytes!("testdata/certificate.p7b");
        assert!(der_fits(&cert[..4], cert.len()));
    }

    #[test]
    fn other_chips_hold_no_certificate() {
        assert!(!der_fits(&[0x00, 0x00, 0x00, 0x00], 0));
        assert!(!der_fits(&[0xFF, 0xFF, 0xFF, 0xFF], 0xFFFF));
        assert!(!der_fits(&[0x30, 0x82, 0x01, 0x48], 100));
        assert!(!der_fits(&[0x30, 0x82, 0x00, 0x00], 4));
    }
}
