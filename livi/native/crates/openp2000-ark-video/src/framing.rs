// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidConfiguration,
    UnsupportedLengthSize,
    TruncatedNal,
    InvalidNal,
    EmptyPacket,
    PacketTooLarge,
    MissingConfiguration,
    WaitingForIdr,
    Backpressure,
    InvalidToken,
    InvalidTransition,
    UnverifiedLegacyAbi,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NalSummary {
    pub count: usize,
    pub has_sps: bool,
    pub has_pps: bool,
    pub has_slice: bool,
    pub has_idr: bool,
}

fn record(summary: &mut NalSummary, nal: &[u8]) -> Result<(), Error> {
    let header = *nal.first().ok_or(Error::InvalidNal)?;
    let kind = header & 0x1f;
    if header & 0x80 != 0 || kind == 0 || kind >= 24 {
        return Err(Error::InvalidNal);
    }
    if start_code(nal, 1).is_some() {
        return Err(Error::InvalidNal);
    }
    summary.count += 1;
    summary.has_sps |= kind == 7;
    summary.has_pps |= kind == 8;
    summary.has_slice |= (1..=5).contains(&kind);
    summary.has_idr |= kind == 5;
    Ok(())
}

fn start_code(data: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut i = from;
    while i + 3 <= data.len() {
        if data[i..].starts_with(&[0, 0, 0, 1]) {
            return Some((i, 4));
        }
        if data[i..].starts_with(&[0, 0, 1]) {
            return Some((i, 3));
        }
        i += 1;
    }
    None
}

/// Validate an Annex-B access unit without modifying or copying its payload.
pub fn inspect_annex_b(data: &[u8]) -> Result<NalSummary, Error> {
    let (mut at, mut prefix) = start_code(data, 0).ok_or(Error::EmptyPacket)?;
    if data[..at].iter().any(|b| *b != 0) {
        return Err(Error::InvalidNal);
    }
    let mut summary = NalSummary::default();
    loop {
        let begin = at + prefix;
        let next = start_code(data, begin);
        let end = next.map_or(data.len(), |(index, _)| index);
        record(&mut summary, &data[begin..end])?;
        match next {
            Some((index, size)) => {
                at = index;
                prefix = size;
            }
            None => return Ok(summary),
        }
    }
}

#[derive(Clone, Debug)]
pub struct AvcConfig {
    length_size: usize,
    parameter_sets: Vec<Vec<u8>>,
    maximum_packet: usize,
}

fn take<'a>(data: &'a [u8], offset: &mut usize, length: usize) -> Result<&'a [u8], Error> {
    let end = offset.checked_add(length).ok_or(Error::PacketTooLarge)?;
    let out = data.get(*offset..end).ok_or(Error::InvalidConfiguration)?;
    *offset = end;
    Ok(out)
}

fn parameter_set(data: &[u8], offset: &mut usize, expected_type: u8) -> Result<Vec<u8>, Error> {
    let length = take(data, offset, 2)?;
    let length = u16::from_be_bytes([length[0], length[1]]) as usize;
    let nal = take(data, offset, length)?;
    if nal.is_empty() || nal[0] & 0x80 != 0 || nal[0] & 0x1f != expected_type {
        return Err(Error::InvalidConfiguration);
    }
    Ok(nal.to_vec())
}

impl AvcConfig {
    /// Parse AVCDecoderConfigurationRecord including optional high-profile fields.
    pub fn parse(data: &[u8], maximum_packet: usize) -> Result<Self, Error> {
        if data.len() < 7 || data.len() > maximum_packet || data[0] != 1 {
            return Err(Error::InvalidConfiguration);
        }
        if data[4] & 0xfc != 0xfc || data[5] & 0xe0 != 0xe0 {
            return Err(Error::InvalidConfiguration);
        }
        let length_size = ((data[4] & 3) + 1) as usize;
        if length_size == 3 {
            return Err(Error::UnsupportedLengthSize);
        }
        let sps_count = data[5] & 0x1f;
        if sps_count == 0 {
            return Err(Error::InvalidConfiguration);
        }
        let mut offset = 6;
        let mut parameter_sets = Vec::new();
        for _ in 0..sps_count {
            parameter_sets.push(parameter_set(data, &mut offset, 7)?);
        }
        let pps_count = take(data, &mut offset, 1)?[0];
        if pps_count == 0 {
            return Err(Error::InvalidConfiguration);
        }
        for _ in 0..pps_count {
            parameter_sets.push(parameter_set(data, &mut offset, 8)?);
        }
        if offset < data.len() {
            if !matches!(
                data[1],
                100 | 110 | 122 | 144 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
            ) {
                return Err(Error::InvalidConfiguration);
            }
            let ext = take(data, &mut offset, 4)?;
            if ext[0] & 0xfc != 0xfc || ext[1] & 0xf8 != 0xf8 || ext[2] & 0xf8 != 0xf8 {
                return Err(Error::InvalidConfiguration);
            }
            for _ in 0..ext[3] {
                parameter_sets.push(parameter_set(data, &mut offset, 13)?);
            }
        }
        if offset != data.len() {
            return Err(Error::InvalidConfiguration);
        }
        let mut total = 0usize;
        for nal in &parameter_sets {
            total = total
                .checked_add(4 + nal.len())
                .ok_or(Error::PacketTooLarge)?;
        }
        if total > maximum_packet {
            return Err(Error::PacketTooLarge);
        }
        Ok(Self {
            length_size,
            parameter_sets,
            maximum_packet,
        })
    }

    pub fn length_size(&self) -> usize {
        self.length_size
    }

    /// Convert into caller-owned output. No output is changed on validation error.
    pub fn write_annex_b(
        &self,
        data: &[u8],
        prepend_parameter_sets: bool,
        output: &mut Vec<u8>,
    ) -> Result<NalSummary, Error> {
        if data.is_empty() {
            return Err(Error::EmptyPacket);
        }
        if data.len() > self.maximum_packet {
            return Err(Error::PacketTooLarge);
        }
        let mut offset = 0usize;
        let mut summary = NalSummary::default();
        let mut total = 0usize;
        while offset < data.len() {
            let prefix_end = offset
                .checked_add(self.length_size)
                .ok_or(Error::PacketTooLarge)?;
            let prefix = data.get(offset..prefix_end).ok_or(Error::TruncatedNal)?;
            offset = prefix_end;
            let length = prefix
                .iter()
                .fold(0usize, |n, byte| (n << 8) | *byte as usize);
            let end = offset.checked_add(length).ok_or(Error::PacketTooLarge)?;
            let nal = data.get(offset..end).ok_or(Error::TruncatedNal)?;
            record(&mut summary, nal)?;
            total = total
                .checked_add(4 + nal.len())
                .ok_or(Error::PacketTooLarge)?;
            offset = end;
        }
        let inject = prepend_parameter_sets && summary.has_idr;
        if inject {
            for nal in &self.parameter_sets {
                let kind = nal[0] & 0x1f;
                if (kind == 7 && summary.has_sps) || (kind == 8 && summary.has_pps) {
                    continue;
                }
                total = total
                    .checked_add(4 + nal.len())
                    .ok_or(Error::PacketTooLarge)?;
            }
        }
        if total > self.maximum_packet {
            return Err(Error::PacketTooLarge);
        }
        output.clear();
        output.reserve(total);
        if inject {
            for nal in &self.parameter_sets {
                let kind = nal[0] & 0x1f;
                if (kind == 7 && summary.has_sps) || (kind == 8 && summary.has_pps) {
                    continue;
                }
                output.extend_from_slice(&[0, 0, 0, 1]);
                output.extend_from_slice(nal);
            }
        }
        // Walk again after validating the entire packet. This avoids a temporary
        // per-frame list allocation and never publishes partial malformed input.
        offset = 0;
        while offset < data.len() {
            let prefix = &data[offset..offset + self.length_size];
            let length = prefix
                .iter()
                .fold(0usize, |n, byte| (n << 8) | *byte as usize);
            offset += self.length_size;
            let nal = &data[offset..offset + length];
            output.extend_from_slice(&[0, 0, 0, 1]);
            output.extend_from_slice(nal);
            offset += length;
        }
        inspect_annex_b(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(length_size: usize) -> Vec<u8> {
        vec![
            1,
            66,
            0,
            30,
            0xfc | (length_size as u8 - 1),
            0xe1,
            0,
            2,
            0x67,
            0x42,
            1,
            0,
            2,
            0x68,
            0xce,
        ]
    }

    #[test]
    fn all_defined_avcc_prefix_widths_and_parameter_injection() {
        for width in [1, 2, 4] {
            let cfg = AvcConfig::parse(&config(width), 1024).unwrap();
            let mut frame = vec![0; width];
            frame[width - 1] = 2;
            frame.extend_from_slice(&[0x65, 0x88]);
            let mut out = Vec::new();
            let info = cfg.write_annex_b(&frame, true, &mut out).unwrap();
            assert_eq!(cfg.length_size(), width);
            assert!(info.has_sps && info.has_pps && info.has_idr);
            assert_eq!(info.count, 3);
        }
    }

    #[test]
    fn malformed_avcc_does_not_publish_partial_output() {
        let cfg = AvcConfig::parse(&config(4), 1024).unwrap();
        for frame in [
            &[0, 0, 0][..],
            &[0, 0, 0, 0],
            &[0, 0, 0, 7, 0x65],
            &[0, 0, 0, 5, 0x65, 0, 0, 1, 0],
        ] {
            let mut out = vec![9];
            assert!(cfg.write_annex_b(frame, true, &mut out).is_err());
            assert_eq!(out, [9]);
        }
    }

    #[test]
    fn config_rejects_reserved_width_bad_sets_and_trailing_data() {
        assert!(matches!(
            AvcConfig::parse(&config(3), 1024),
            Err(Error::UnsupportedLengthSize)
        ));
        let mut bad = config(4);
        bad[8] = 0x65;
        assert!(AvcConfig::parse(&bad, 1024).is_err());
        let mut trailing = config(4);
        trailing.push(0);
        assert!(AvcConfig::parse(&trailing, 1024).is_err());
        assert!(AvcConfig::parse(&config(4)[..10], 1024).is_err());
    }

    #[test]
    fn accepts_valid_high_profile_extension() {
        let mut avcc = config(4);
        avcc[1] = 100;
        avcc.extend_from_slice(&[0xfd, 0xf8, 0xf8, 1, 0, 1, 0x6d]);
        assert!(AvcConfig::parse(&avcc, 1024).is_ok());
    }

    #[test]
    fn annex_b_accepts_mixed_start_codes_and_rejects_empty_nals() {
        let info = inspect_annex_b(&[0, 0, 0, 1, 0x67, 0x42, 0, 0, 1, 0x65, 0x88]).unwrap();
        assert_eq!(info.count, 2);
        assert!(info.has_sps && info.has_idr);
        for bad in [
            &[1, 0, 0, 1, 0x65][..],
            &[0, 0, 1],
            &[0, 0, 1, 0x80],
            &[0, 0, 1, 0x65, 0, 0, 1],
        ] {
            assert!(inspect_annex_b(bad).is_err());
        }
    }

    #[test]
    fn expanded_packet_obeys_capacity() {
        let cfg = AvcConfig::parse(&config(1), 30).unwrap();
        let mut out = Vec::new();
        // Input fits; expansion and injected SPS/PPS do not.
        assert_eq!(
            cfg.write_annex_b(
                &[15, 0x65, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
                true,
                &mut out
            ),
            Err(Error::PacketTooLarge)
        );
    }
}
