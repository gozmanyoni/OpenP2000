// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: the facts of an H.264 sequence parameter set that decide whether a decoder may
//! hand a picture out at once or keeps it for reordering (profile, constraint flags,
//! `pic_order_cnt_type`, VUI `bitstream_restriction`), read from an avcC record (the CarPlay
//! screen's codec_data). For a log line only: nothing is decided from it.

use core::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpsFacts {
    pub profile_idc: u8,
    /// constraint_set0..5 flags and the two reserved bits, as in the SPS.
    pub constraints: u8,
    pub level_idc: u8,
    pub chroma_format_idc: u32,
    pub pic_order_cnt_type: u32,
    pub max_num_ref_frames: u32,
    pub frame_mbs_only: bool,
    pub width: u32,
    pub height: u32,
    pub vui: bool,
    /// `(max_num_reorder_frames, max_dec_frame_buffering)` when the VUI has a
    /// bitstream restriction.
    pub restriction: Option<(u32, u32)>,
}

impl fmt::Display for SpsFacts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "profile_idc={} constraints=0x{:02x} level_idc={} chroma={} {}x{}{} \
             poc_type={} num_ref_frames={} vui={}",
            self.profile_idc,
            self.constraints,
            self.level_idc,
            self.chroma_format_idc,
            self.width,
            self.height,
            if self.frame_mbs_only { "" } else { " fields" },
            self.pic_order_cnt_type,
            self.max_num_ref_frames,
            if self.vui { "yes" } else { "no" },
        )?;
        match self.restriction {
            Some((reorder, buffering)) => write!(
                f,
                " max_num_reorder_frames={reorder} max_dec_frame_buffering={buffering}"
            ),
            None => write!(f, " bitstream_restriction=no"),
        }
    }
}

/// The first SPS of an avcC record (ISO/IEC 14496-15 AVCDecoderConfigurationRecord).
pub fn from_avcc(avcc: &[u8]) -> Option<SpsFacts> {
    if avcc.len() < 8 || avcc[0] != 1 || avcc[5] & 0x1f == 0 {
        return None;
    }
    let len = usize::from(u16::from_be_bytes([avcc[6], avcc[7]]));
    parse_nal(avcc.get(8..8 + len)?)
}

/// One SPS NAL unit, header byte included, emulation prevention bytes still in.
pub fn parse_nal(nal: &[u8]) -> Option<SpsFacts> {
    if nal.first()? & 0x1f != 7 {
        return None;
    }
    let rbsp = unescape(&nal[1..]);
    parse_rbsp(&rbsp)
}

fn unescape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut zeros = 0;
    for &b in data {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<u32> {
        let byte = self.data.get(self.pos / 8)?;
        let b = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Some(u32::from(b))
    }

    fn bits(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0u32, |v, _| Some((v << 1) | self.bit()?))
    }

    fn flag(&mut self) -> Option<bool> {
        Some(self.bit()? == 1)
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some(((1u64 << zeros) - 1 + u64::from(self.bits(zeros)?)).min(u64::from(u32::MAX)) as u32)
    }

    fn se(&mut self) -> Option<i64> {
        let k = i64::from(self.ue()?);
        Some(if k % 2 == 1 { (k + 1) / 2 } else { -(k / 2) })
    }
}

fn skip_scaling_list(b: &mut Bits, size: usize) -> Option<()> {
    let (mut last, mut next) = (8i64, 8i64);
    for _ in 0..size {
        if next != 0 {
            next = (last + b.se()? + 256) % 256;
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

fn skip_hrd(b: &mut Bits) -> Option<()> {
    let cpb_cnt = b.ue()?.checked_add(1)?;
    if cpb_cnt > 32 {
        return None;
    }
    b.bits(8)?;
    for _ in 0..cpb_cnt {
        b.ue()?;
        b.ue()?;
        b.bit()?;
    }
    b.bits(20)?;
    Some(())
}

const HIGH_PROFILES: [u8; 12] = [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134];

fn parse_rbsp(rbsp: &[u8]) -> Option<SpsFacts> {
    let mut b = Bits { data: rbsp, pos: 0 };
    let profile_idc = b.bits(8)? as u8;
    let constraints = b.bits(8)? as u8;
    let level_idc = b.bits(8)? as u8;
    b.ue()?;
    let mut chroma_format_idc = 1;
    if HIGH_PROFILES.contains(&profile_idc) || profile_idc == 135 {
        chroma_format_idc = b.ue()?;
        if chroma_format_idc == 3 {
            b.bit()?;
        }
        b.ue()?;
        b.ue()?;
        b.bit()?;
        if b.flag()? {
            let lists = if chroma_format_idc == 3 { 12 } else { 8 };
            for i in 0..lists {
                if b.flag()? {
                    skip_scaling_list(&mut b, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    b.ue()?;
    let pic_order_cnt_type = b.ue()?;
    match pic_order_cnt_type {
        0 => {
            b.ue()?;
        }
        1 => {
            b.bit()?;
            b.se()?;
            b.se()?;
            let cycle = b.ue()?;
            if cycle > 255 {
                return None;
            }
            for _ in 0..cycle {
                b.se()?;
            }
        }
        _ => {}
    }
    let max_num_ref_frames = b.ue()?;
    b.bit()?;
    let width_mbs = b.ue()?.checked_add(1)?;
    let height_units = b.ue()?.checked_add(1)?;
    let frame_mbs_only = b.flag()?;
    if !frame_mbs_only {
        b.bit()?;
    }
    b.bit()?;
    let mut crop = [0u32; 4];
    if b.flag()? {
        for c in &mut crop {
            *c = b.ue()?;
        }
    }
    let vui = b.flag()?;
    let restriction = if vui { vui_restriction(&mut b)? } else { None };

    let field = if frame_mbs_only { 1 } else { 2 };
    let (unit_x, unit_y) = match chroma_format_idc {
        0 => (1, field),
        1 => (2, 2 * field),
        2 => (2, field),
        _ => (1, field),
    };
    let width = (width_mbs * 16).checked_sub(unit_x * (crop[0] + crop[1]))?;
    let height = (height_units * 16 * field).checked_sub(unit_y * (crop[2] + crop[3]))?;
    Some(SpsFacts {
        profile_idc,
        constraints,
        level_idc,
        chroma_format_idc,
        pic_order_cnt_type,
        max_num_ref_frames,
        frame_mbs_only,
        width,
        height,
        vui,
        restriction,
    })
}

fn vui_restriction(b: &mut Bits) -> Option<Option<(u32, u32)>> {
    if b.flag()? && b.bits(8)? == 255 {
        b.bits(32)?;
    }
    if b.flag()? {
        b.bit()?;
    }
    if b.flag()? {
        b.bits(4)?;
        if b.flag()? {
            b.bits(24)?;
        }
    }
    if b.flag()? {
        b.ue()?;
        b.ue()?;
    }
    if b.flag()? {
        b.bits(32)?;
        b.bits(32)?;
        b.bit()?;
    }
    let nal_hrd = b.flag()?;
    if nal_hrd {
        skip_hrd(b)?;
    }
    let vcl_hrd = b.flag()?;
    if vcl_hrd {
        skip_hrd(b)?;
    }
    if nal_hrd || vcl_hrd {
        b.bit()?;
    }
    b.bit()?;
    if !b.flag()? {
        return Some(None);
    }
    b.bit()?;
    for _ in 0..4 {
        b.ue()?;
    }
    let reorder = b.ue()?;
    let buffering = b.ue()?;
    Some(Some((reorder, buffering)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes an SPS bit by bit, the way an encoder would.
    #[derive(Default)]
    struct Writer {
        bytes: Vec<u8>,
        n: usize,
    }

    impl Writer {
        fn bits(&mut self, v: u64, n: u32) -> &mut Self {
            for i in (0..n).rev() {
                if self.n.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                let last = self.bytes.last_mut().unwrap();
                *last |= (((v >> i) & 1) as u8) << (7 - self.n % 8);
                self.n += 1;
            }
            self
        }
        fn ue(&mut self, v: u32) -> &mut Self {
            let x = u64::from(v) + 1;
            let len = 64 - x.leading_zeros();
            self.bits(0, len - 1).bits(x, len)
        }
        fn se(&mut self, v: i64) -> &mut Self {
            self.ue(if v > 0 {
                (2 * v - 1) as u32
            } else {
                (-2 * v) as u32
            })
        }
        /// rbsp_trailing_bits, then the NAL header and emulation prevention.
        fn nal(&mut self) -> Vec<u8> {
            self.bits(1, 1);
            while !self.n.is_multiple_of(8) {
                self.bits(0, 1);
            }
            let mut out = vec![0x67];
            let mut zeros = 0;
            for &b in &self.bytes {
                if zeros >= 2 && b <= 3 {
                    out.push(3);
                    zeros = 0;
                }
                zeros = if b == 0 { zeros + 1 } else { 0 };
                out.push(b);
            }
            out
        }
    }

    fn avcc(sps: &[u8]) -> Vec<u8> {
        let mut v = vec![1, sps[1], sps[2], sps[3], 0xff, 0xe1];
        v.extend_from_slice(&(sps.len() as u16).to_be_bytes());
        v.extend_from_slice(sps);
        v.extend_from_slice(&[1, 0, 2, 0x68, 0xce]);
        v
    }

    /// High profile 1920x1080 (cropped from 1088), POC type 0, a VUI with timing, an NAL HRD
    /// and a bitstream restriction.
    fn high_1080p() -> Vec<u8> {
        let mut w = Writer::default();
        w.bits(100, 8).bits(0x00, 8).bits(41, 8).ue(0);
        w.ue(1).ue(0).ue(0).bits(0, 1).bits(1, 1); // 4:2:0, 8 bit, scaling matrix present
        w.bits(1, 1).se(-8); // list 0 present: next scale 0 = use the default list
        w.bits(0, 7); // lists 1..7 absent
        w.ue(4).ue(0).ue(2); // log2_max_frame_num-4, poc type 0, log2_max_poc_lsb-4
        w.ue(3).bits(0, 1); // num_ref_frames, gaps
        w.ue(119).ue(67).bits(1, 1).bits(1, 1); // 120x68 MBs, frame_mbs_only, direct_8x8
        w.bits(1, 1).ue(0).ue(0).ue(0).ue(4); // crop bottom 4 units = 8 lines
        w.bits(1, 1); // VUI
        w.bits(1, 1).bits(255, 8).bits(1, 16).bits(1, 16); // aspect ratio, extended SAR
        w.bits(0, 1); // overscan
        w.bits(1, 1)
            .bits(5, 3)
            .bits(0, 1)
            .bits(1, 1)
            .bits(1, 8)
            .bits(1, 8)
            .bits(1, 8);
        w.bits(0, 1); // chroma loc
        w.bits(1, 1).bits(1, 32).bits(120, 32).bits(0, 1); // timing
        w.bits(1, 1)
            .ue(0)
            .bits(4, 4)
            .bits(6, 4)
            .ue(1000)
            .ue(2000)
            .bits(0, 1)
            .bits(23, 5);
        w.bits(23, 5).bits(23, 5).bits(24, 5); // NAL HRD
        w.bits(0, 1).bits(0, 1).bits(0, 1); // no VCL HRD, low_delay_hrd, pic_struct
        w.bits(1, 1)
            .bits(1, 1)
            .ue(2)
            .ue(1)
            .ue(16)
            .ue(16)
            .ue(0)
            .ue(3); // restriction
        w.nal()
    }

    #[test]
    fn a_high_profile_sps_with_its_restriction() {
        let sps = high_1080p();
        let f = from_avcc(&avcc(&sps)).expect("parses");
        assert_eq!(
            f,
            SpsFacts {
                profile_idc: 100,
                constraints: 0,
                level_idc: 41,
                chroma_format_idc: 1,
                pic_order_cnt_type: 0,
                max_num_ref_frames: 3,
                frame_mbs_only: true,
                width: 1920,
                height: 1080,
                vui: true,
                restriction: Some((0, 3)),
            }
        );
        assert_eq!(
            f.to_string(),
            "profile_idc=100 constraints=0x00 level_idc=41 chroma=1 1920x1080 poc_type=0 \
             num_ref_frames=3 vui=yes max_num_reorder_frames=0 max_dec_frame_buffering=3"
        );
    }

    #[test]
    fn emulation_prevention_bytes_are_taken_out() {
        // Main profile, POC type 2, no VUI.
        let mut w = Writer::default();
        w.bits(77, 8).bits(0x40, 8).bits(31, 8).ue(0);
        w.ue(0).ue(2); // log2_max_frame_num-4, poc type 2
        w.ue(1)
            .bits(0, 1)
            .ue(79)
            .ue(29)
            .bits(1, 1)
            .bits(1, 1)
            .bits(0, 1); // 1280x480
        w.bits(0, 1); // no VUI
        let sps = w.nal();
        let f = parse_nal(&sps).unwrap();
        assert_eq!((f.width, f.height, f.pic_order_cnt_type), (1280, 480, 2));
        assert_eq!(
            f.to_string(),
            "profile_idc=77 constraints=0x40 level_idc=31 chroma=1 1280x480 poc_type=2 \
             num_ref_frames=1 vui=no bitstream_restriction=no"
        );

        // Zero constraint flags and level, then an id coded with six leading zero bits: the
        // RBSP holds 00 00 02, which goes out as 00 00 03 02.
        let mut w = Writer::default();
        w.bits(66, 8)
            .bits(0, 8)
            .bits(0, 8)
            .ue(63)
            .ue(0)
            .ue(2)
            .ue(1)
            .bits(0, 1);
        w.ue(79).ue(29).bits(1, 1).bits(1, 1).bits(0, 1).bits(0, 1);
        let sps = w.nal();
        assert!(sps.windows(3).any(|x| x == [0, 0, 3]), "{sps:02x?}");
        let f = parse_nal(&sps).unwrap();
        assert_eq!(
            (f.profile_idc, f.level_idc, f.width, f.height),
            (66, 0, 1280, 480)
        );
    }

    #[test]
    fn an_encoders_own_sps() {
        // codec_data written by openh264enc (videotestsrc, 320x240) in this task's offline test.
        let avcc = [
            0x01, 0x42, 0xc0, 0x0d, 0xff, 0xe1, 0x00, 0x0d, 0x67, 0x42, 0xc0, 0x0d, 0x8c, 0x68,
            0x14, 0x1f, 0x20, 0x1e, 0x11, 0x08, 0xd4, 0x01, 0x00, 0x04, 0x68, 0xce, 0x3c, 0x80,
        ];
        let f = from_avcc(&avcc).unwrap();
        assert_eq!(
            (f.profile_idc, f.constraints, f.level_idc, f.width, f.height),
            (66, 0xc0, 13, 320, 240)
        );
        // Decoded by hand from the bytes: POC type 2, one reference frame, a VUI whose only
        // part is a bitstream restriction with no reordering and a one-frame buffer.
        assert_eq!(
            (
                f.pic_order_cnt_type,
                f.max_num_ref_frames,
                f.vui,
                f.restriction
            ),
            (2, 1, true, Some((0, 1)))
        );
    }

    #[test]
    fn garbage_is_none() {
        assert_eq!(from_avcc(&[]), None);
        assert_eq!(from_avcc(&[1, 100, 0, 41, 0xff, 0xe0, 0, 1, 0x67]), None);
        assert_eq!(from_avcc(&[1, 100, 0, 41, 0xff, 0xe1, 0, 9, 0x67]), None);
        assert_eq!(parse_nal(&[0x68, 1, 2]), None);
        assert_eq!(parse_nal(&[0x67, 100, 0, 41]), None);
    }
}
