// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: the facts of an H.264 sequence parameter set that decide whether a decoder may
//! hand a picture out at once or keeps it for reordering (profile, constraint flags,
//! `pic_order_cnt_type`, VUI `bitstream_restriction`), read from an avcC record (the CarPlay
//! screen's codec_data). For a log line only: nothing is decided from it.
//!
//! OpenP2000: [`raise_dpb_avcc`] and [`raise_dpb_in_access_unit`] rewrite one VUI field,
//! `max_dec_frame_buffering`, bit exact (see there).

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
    layout(rbsp).map(|l| l.facts)
}

/// OpenP2000: the facts, plus where the fields the DPB rewrite needs sit.
struct Layout {
    facts: SpsFacts,
    /// Macroblocks per frame (both fields of a field-coded frame).
    frame_mbs: u32,
    /// Bit span of `max_dec_frame_buffering` in the RBSP.
    buffering_bits: Option<(usize, usize)>,
    /// The bit after the SPS syntax (where rbsp_trailing_bits start).
    end: usize,
}

fn layout(rbsp: &[u8]) -> Option<Layout> {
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
    let (restriction, buffering_bits) = if vui {
        match vui_restriction(&mut b)? {
            Some((reorder, buffering, span)) => (Some((reorder, buffering)), Some(span)),
            None => (None, None),
        }
    } else {
        (None, None)
    };

    let field = if frame_mbs_only { 1 } else { 2 };
    let (unit_x, unit_y) = match chroma_format_idc {
        0 => (1, field),
        1 => (2, 2 * field),
        2 => (2, field),
        _ => (1, field),
    };
    let width = (width_mbs * 16).checked_sub(unit_x * (crop[0] + crop[1]))?;
    let height = (height_units * 16 * field).checked_sub(unit_y * (crop[2] + crop[3]))?;
    Some(Layout {
        facts: SpsFacts {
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
        },
        frame_mbs: width_mbs.checked_mul(height_units)?.checked_mul(field)?,
        buffering_bits,
        end: b.pos,
    })
}

/// `(max_num_reorder_frames, max_dec_frame_buffering, bit span of the latter)`.
type Restriction = (u32, u32, (usize, usize));

/// The VUI's bitstream restriction, if it has one.
fn vui_restriction(b: &mut Bits) -> Option<Option<Restriction>> {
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
    let start = b.pos;
    let buffering = b.ue()?;
    Some(Some((reorder, buffering, (start, b.pos))))
}

// OpenP2000: raising the VUI `max_dec_frame_buffering` of a stream that declares no
// reordering. GStreamer's H.264 decoder base class (1.26, `gst_h264_decoder_process_sps`) sizes
// its DPB as MAX(max_dec_frame_buffering, max_num_ref_frames). When every picture is a reference
// and the two are equal, the DPB is full after each picture is added, and
// `gst_h264_dpb_needs_bump` then skips its low-latency rules ("no empty frame buffer: normal
// bump"), so a picture leaves only when the next one comes in. One more frame of DPB leaves a
// slot free, and the low-latency rule for max_num_reorder_frames == 0 outputs the picture at once.
// Decoding is unchanged: the VUI is not part of what the decoder hardware is given (the V4L2
// stateless SPS control has no VUI fields) and reference marking uses max_num_ref_frames.

/// What a DPB rewrite did to one SPS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DpbChange {
    pub max_num_ref_frames: u32,
    pub from: u32,
    pub to: u32,
    /// MaxDpbFrames for the level and frame size (A.3.1 h), the upper bound for `to`.
    pub level_limit: u32,
}

impl fmt::Display for DpbChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "max_dec_frame_buffering {} -> {} (num_ref_frames {}, level limit {})",
            self.from, self.to, self.max_num_ref_frames, self.level_limit
        )
    }
}

/// MaxDpbMbs (Table A-1) for a level; level 1b is `level_idc` 9, or 11 with constraint_set3
/// in the Baseline, Main and Extended profiles.
fn max_dpb_mbs(profile_idc: u8, constraints: u8, level_idc: u8) -> Option<u32> {
    let one_b = level_idc == 9
        || (level_idc == 11 && constraints & 0x10 != 0 && matches!(profile_idc, 66 | 77 | 88));
    if one_b {
        return Some(396);
    }
    Some(match level_idc {
        10 => 396,
        11 => 900,
        12 | 13 | 20 => 2376,
        21 => 4752,
        22 | 30 => 8100,
        31 => 18000,
        32 => 20480,
        40 | 41 => 32768,
        42 => 34816,
        50 => 110400,
        51 | 52 => 184320,
        60..=62 => 696320,
        _ => return None,
    })
}

fn escape(rbsp: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rbsp.len() + rbsp.len() / 64 + 1);
    let mut zeros = 0;
    for &b in rbsp {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    n: usize,
}

impl BitWriter {
    fn bit(&mut self, v: u32) {
        if self.n.is_multiple_of(8) {
            self.bytes.push(0);
        }
        if v != 0
            && let Some(last) = self.bytes.last_mut()
        {
            *last |= 1 << (7 - self.n % 8);
        }
        self.n += 1;
    }

    fn ue(&mut self, v: u32) {
        let x = u64::from(v) + 1;
        let len = 64 - x.leading_zeros();
        for _ in 1..len {
            self.bit(0);
        }
        for i in (0..len).rev() {
            self.bit(((x >> i) & 1) as u32);
        }
    }
}

/// One SPS NAL unit (header byte included, emulation prevention in) with its
/// `max_dec_frame_buffering` set to `value`, everything else bit for bit as it was.
fn set_buffering(nal: &[u8], value: u32) -> Result<(Vec<u8>, Layout), &'static str> {
    if nal.first().map(|h| h & 0x1f) != Some(7) {
        return Err("not an SPS");
    }
    let payload = &nal[1..];
    let rbsp = unescape(payload);
    if escape(&rbsp) != payload {
        return Err("emulation prevention bytes not as an encoder writes them");
    }
    let old = layout(&rbsp).ok_or("not readable")?;
    let (start, stop) = old.buffering_bits.ok_or("no VUI bitstream restriction")?;
    // What follows the SPS syntax must be exactly rbsp_trailing_bits: a one, then zeros to the
    // end of the byte, then the end of the NAL unit.
    let mut tail = Bits {
        data: &rbsp,
        pos: old.end,
    };
    if old.end / 8 + 1 != rbsp.len()
        || tail.bit() != Some(1)
        || (old.end + 1..rbsp.len() * 8).any(|_| tail.bit() != Some(0))
    {
        return Err("data after the VUI");
    }
    let mut w = BitWriter::default();
    let mut r = Bits {
        data: &rbsp,
        pos: 0,
    };
    while r.pos < start {
        w.bit(r.bit().ok_or("short")?);
    }
    w.ue(value);
    r.pos = stop;
    while r.pos < old.end {
        w.bit(r.bit().ok_or("short")?);
    }
    w.bit(1);
    while !w.n.is_multiple_of(8) {
        w.bit(0);
    }
    let mut out = Vec::with_capacity(nal.len() + 2);
    out.push(nal[0]);
    out.extend_from_slice(&escape(&w.bytes));
    // Read back: every fact the same but the one field.
    let new = layout(&unescape(&out[1..])).ok_or("rewrite not readable")?;
    let mut want = old.facts.clone();
    want.restriction = want.restriction.map(|(reorder, _)| (reorder, value));
    if new.facts != want || new.frame_mbs != old.frame_mbs {
        return Err("rewrite reads back different");
    }
    Ok((out, old))
}

/// One SPS NAL unit with `max_dec_frame_buffering` raised to MAX(it, max_num_ref_frames) +
/// `extra`, at most MaxDpbFrames for the level and frame size (and 16). Only for a
/// progressive stream whose VUI declares no reordering (`max_num_reorder_frames` 0). Err: the
/// reason it is left as it is.
pub fn raise_dpb_nal(nal: &[u8], extra: u32) -> Result<(Vec<u8>, DpbChange), &'static str> {
    if extra == 0 {
        return Err("off");
    }
    if nal.first().map(|h| h & 0x1f) != Some(7) {
        return Err("not an SPS");
    }
    let facts = parse_nal(nal).ok_or("not readable")?;
    let (reorder, from) = facts.restriction.ok_or("no VUI bitstream restriction")?;
    if reorder != 0 {
        return Err("the stream declares reordering");
    }
    if !facts.frame_mbs_only {
        return Err("field coded");
    }
    let frame_mbs = layout(&unescape(&nal[1..]))
        .ok_or("not readable")?
        .frame_mbs;
    let level_limit = max_dpb_mbs(facts.profile_idc, facts.constraints, facts.level_idc)
        .ok_or("unknown level")?
        .checked_div(frame_mbs)
        .ok_or("no frame size")?
        .min(16);
    let to = from
        .max(facts.max_num_ref_frames)
        .saturating_add(extra)
        .min(level_limit);
    if to <= from {
        return Err("the level allows no more frames");
    }
    let (out, _) = set_buffering(nal, to)?;
    Ok((
        out,
        DpbChange {
            max_num_ref_frames: facts.max_num_ref_frames,
            from,
            to,
            level_limit,
        },
    ))
}

/// An avcC record with every SPS in it rewritten by [`raise_dpb_nal`]; the rest (PPS, the
/// High profile extension) byte for byte. Err when any SPS is left as it is: then the record
/// is used unchanged.
pub fn raise_dpb_avcc(avcc: &[u8], extra: u32) -> Result<(Vec<u8>, DpbChange), &'static str> {
    if avcc.len() < 7 || avcc[0] != 1 {
        return Err("not an avcC record");
    }
    let count = avcc[5] & 0x1f;
    if count == 0 {
        return Err("no SPS");
    }
    let mut out = avcc[..6].to_vec();
    let mut pos = 6;
    let mut change = None;
    for _ in 0..count {
        let len = usize::from(u16::from_be_bytes([
            *avcc.get(pos).ok_or("short")?,
            *avcc.get(pos + 1).ok_or("short")?,
        ]));
        let sps = avcc.get(pos + 2..pos + 2 + len).ok_or("short")?;
        let (new, c) = raise_dpb_nal(sps, extra)?;
        let new_len = u16::try_from(new.len()).map_err(|_| "SPS too long")?;
        out.extend_from_slice(&new_len.to_be_bytes());
        out.extend_from_slice(&new);
        change.get_or_insert(c);
        pos += 2 + len;
    }
    out.extend_from_slice(&avcc[pos..]);
    Ok((out, change.ok_or("no SPS")?))
}

/// The NAL length field size of an avcC record (1, 2 or 4).
pub fn avcc_length_size(avcc: &[u8]) -> Option<usize> {
    match avcc.get(4)? & 3 {
        2 => None,
        n => Some(usize::from(n) + 1),
    }
}

/// An access unit in length-prefixed form (`length_size`-byte big-endian lengths) with every
/// SPS NAL unit in it rewritten by [`raise_dpb_nal`]. None: nothing to change (no SPS, or one
/// that is left as it is, or not length-prefixed data).
pub fn raise_dpb_in_access_unit(au: &[u8], length_size: usize, extra: u32) -> Option<Vec<u8>> {
    if extra == 0 || !matches!(length_size, 1 | 2 | 4) {
        return None;
    }
    let mut pos = 0;
    let mut spans = Vec::new();
    while pos < au.len() {
        let len = au
            .get(pos..pos + length_size)?
            .iter()
            .fold(0usize, |v, &b| (v << 8) | usize::from(b));
        let nal = au.get(pos + length_size..pos + length_size + len)?;
        if nal.first().is_some_and(|h| h & 0x1f == 7) {
            spans.push((pos, len));
        }
        pos += length_size + len;
    }
    if spans.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(au.len() + 4);
    let mut copied = 0;
    for (at, len) in spans {
        let nal = &au[at + length_size..at + length_size + len];
        let Ok((new, _)) = raise_dpb_nal(nal, extra) else {
            continue;
        };
        if length_size < 4 && new.len() >> (8 * length_size) != 0 {
            return None;
        }
        out.extend_from_slice(&au[copied..at]);
        out.extend_from_slice(&(new.len() as u32).to_be_bytes()[4 - length_size..]);
        out.extend_from_slice(&new);
        copied = at + length_size + len;
    }
    if copied == 0 {
        return None;
    }
    out.extend_from_slice(&au[copied..]);
    Some(out)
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

    // OpenP2000: the DPB rewrite.

    /// A CarPlay-like SPS: High 3.2, 1280x480, POC type 0, `refs` reference frames, a VUI with
    /// timing and a bitstream restriction `(reorder, buffering)`.
    fn carplay_like(refs: u32, reorder: u32, buffering: u32) -> Vec<u8> {
        let mut w = Writer::default();
        w.bits(100, 8).bits(0, 8).bits(32, 8).ue(0);
        w.ue(1).ue(0).ue(0).bits(0, 1).bits(0, 1); // 4:2:0, 8 bit, no scaling matrix
        w.ue(0).ue(0).ue(2); // log2_max_frame_num-4, poc type 0, log2_max_poc_lsb-4
        w.ue(refs).bits(0, 1);
        w.ue(79).ue(29).bits(1, 1).bits(1, 1).bits(0, 1); // 80x30 MBs, frame_mbs_only
        w.bits(1, 1); // VUI
        w.bits(0, 1).bits(0, 1).bits(0, 1).bits(0, 1); // no SAR, overscan, video signal, chroma loc
        w.bits(1, 1).bits(1, 32).bits(120, 32).bits(0, 1); // timing
        w.bits(0, 1).bits(0, 1).bits(0, 1); // no HRD, pic_struct
        w.bits(1, 1)
            .bits(1, 1)
            .ue(0)
            .ue(0)
            .ue(16)
            .ue(16)
            .ue(reorder)
            .ue(buffering);
        w.nal()
    }

    fn rewrite_keeps(nal: &[u8]) {
        let f = parse_nal(nal).expect("parses");
        let (_, buffering) = f.restriction.expect("restriction");
        let (same, _) = set_buffering(nal, buffering).expect("rewrites");
        assert_eq!(same, nal, "no change, same bytes");
        for v in [0, 1, 2, 7, 8, 15, 16, 31, 255, 1000] {
            let (out, _) = set_buffering(nal, v).expect("rewrites");
            let mut want = f.clone();
            want.restriction = Some((f.restriction.unwrap().0, v));
            assert_eq!(parse_nal(&out), Some(want));
            assert_eq!(set_buffering(&out, buffering).unwrap().0, nal, "and back");
        }
    }

    #[test]
    fn a_rewrite_with_no_change_gives_the_same_bytes() {
        rewrite_keeps(&high_1080p()); // VUI with SAR, video signal, timing, NAL HRD, scaling
        rewrite_keeps(&carplay_like(4, 0, 4));
        // the encoder's own SPS (openh264enc)
        let avcc = [
            0x01, 0x42, 0xc0, 0x0d, 0xff, 0xe1, 0x00, 0x0d, 0x67, 0x42, 0xc0, 0x0d, 0x8c, 0x68,
            0x14, 0x1f, 0x20, 0x1e, 0x11, 0x08, 0xd4, 0x01, 0x00, 0x04, 0x68, 0xce, 0x3c, 0x80,
        ];
        rewrite_keeps(&avcc[8..21]);
        // explicit 4x4 and 8x8 scaling lists with deltas, POC type 1, VCL HRD, cropping
        let mut w = Writer::default();
        w.bits(100, 8).bits(0x08, 8).bits(40, 8).ue(3);
        w.ue(1).ue(0).ue(0).bits(0, 1).bits(1, 1);
        for i in 0..8 {
            w.bits(1, 1);
            for k in 0..if i < 6 { 16 } else { 64 } {
                w.se(if k % 2 == 0 { 3 } else { -2 }); // never reaches 0
            }
        }
        w.ue(2)
            .ue(1)
            .bits(0, 1)
            .se(-3)
            .se(2)
            .ue(3)
            .se(4)
            .se(-4)
            .se(0);
        w.ue(2).bits(1, 1).ue(44).ue(35).bits(1, 1).bits(1, 1);
        w.bits(1, 1).ue(0).ue(0).ue(0).ue(4);
        w.bits(1, 1)
            .bits(1, 1)
            .bits(1, 8)
            .bits(0, 1)
            .bits(0, 1)
            .bits(0, 1);
        w.bits(0, 1).bits(1, 1).ue(1).bits(2, 4).bits(3, 4); // NAL HRD, two CPBs
        for _ in 0..2 {
            w.ue(5000).ue(9000).bits(1, 1);
        }
        w.bits(23, 5).bits(23, 5).bits(23, 5).bits(24, 5);
        w.bits(1, 1)
            .ue(0)
            .bits(2, 4)
            .bits(3, 4)
            .ue(7000)
            .ue(8000)
            .bits(0, 1); // VCL HRD
        w.bits(23, 5).bits(23, 5).bits(23, 5).bits(24, 5);
        w.bits(1, 1).bits(0, 1); // low_delay, pic_struct
        w.bits(1, 1).bits(0, 1).ue(1).ue(0).ue(10).ue(9).ue(0).ue(2);
        rewrite_keeps(&w.nal());
    }

    #[test]
    fn emulation_prevention_around_the_field_is_redone() {
        // Values coded with long runs of zero bits, at every alignment, so that the bytes
        // around the field read 00 00 0x: the rewrite has to add or drop emulation prevention
        // bytes.
        let mut found = (0, 0);
        for buffering in (0..8).chain((14..31).map(|k| (1u32 << k) - 1)) {
            for pad in 0..16u32 {
                let mut w = Writer::default();
                w.bits(66, 8).bits(0, 8).bits(0, 8).ue(0);
                w.ue(0)
                    .ue(2)
                    .ue(1)
                    .bits(0, 1)
                    .ue(79)
                    .ue(29)
                    .bits(1, 1)
                    .bits(1, 1)
                    .bits(0, 1);
                w.bits(1, 1).bits(0, 4).bits(0, 3).bits(0, 1); // VUI: nothing but the restriction
                w.bits(1, 1)
                    .bits(0, 1)
                    .ue(0)
                    .ue(0)
                    .ue(0)
                    .ue(pad)
                    .ue(0)
                    .ue(buffering);
                let nal = w.nal();
                let has = |n: &[u8]| n.windows(3).any(|x| x == [0, 0, 3]);
                if has(&nal) {
                    found.0 += 1;
                }
                rewrite_keeps(&nal);
                for v in [0, 1, 5, 64, (1 << 18) - 1] {
                    let (out, _) = set_buffering(&nal, v).unwrap();
                    if has(&out) != has(&nal) {
                        found.1 += 1;
                    }
                    assert!(
                        !out[1..]
                            .windows(3)
                            .any(|x| x[0] == 0 && x[1] == 0 && x[2] < 3)
                    );
                }
            }
        }
        assert!(found.0 > 0 && found.1 > 0, "{found:?}");
    }

    #[test]
    fn carplays_dpb_gets_one_more_frame() {
        let sps = carplay_like(4, 0, 4);
        let (out, change) = raise_dpb_nal(&sps, 1).unwrap();
        assert_eq!(
            change,
            DpbChange {
                max_num_ref_frames: 4,
                from: 4,
                to: 5,
                level_limit: 8, // 20480 MaxDpbMbs / (80 x 30) MBs
            }
        );
        assert_eq!(
            change.to_string(),
            "max_dec_frame_buffering 4 -> 5 (num_ref_frames 4, level limit 8)"
        );
        let mut want = parse_nal(&sps).unwrap();
        want.restriction = Some((0, 5));
        assert_eq!(parse_nal(&out), Some(want));
        // capped at the level's MaxDpbFrames
        assert_eq!(raise_dpb_nal(&sps, 9).unwrap().1.to, 8);
        assert_eq!(
            raise_dpb_nal(&carplay_like(4, 0, 8), 1),
            Err("the level allows no more frames")
        );
        // a buffering below the reference count counts from the reference count
        assert_eq!(raise_dpb_nal(&carplay_like(4, 0, 2), 1).unwrap().1.to, 5);
    }

    #[test]
    fn the_same_bytes_as_an_independent_writer() {
        // A CarPlay-like SPS (High 3.2, 1280x480, four reference frames, no reordering) written
        // by a separate script with max_dec_frame_buffering 4 and 5; it needs an emulation
        // prevention byte. The buffering-5 one, fed to GStreamer 1.26.2's H.264 decoder base
        // class with a decoder that decodes nothing, had every picture handed out at once.
        let four = [
            0x67, 0x64, 0x00, 0x20, 0xac, 0xd9, 0x40, 0x50, 0x0f, 0x68, 0x40, 0x00, 0x00, 0x03,
            0x00, 0x40, 0x00, 0x00, 0x1e, 0x03, 0xc2, 0x21, 0x19, 0x60,
        ];
        let mut five = four;
        five[23] = 0xa0;
        let (out, change) = raise_dpb_nal(&four, 1).unwrap();
        assert_eq!(out, five);
        assert_eq!((change.from, change.to), (4, 5));
        rewrite_keeps(&four);
    }

    #[test]
    fn what_is_left_alone() {
        assert_eq!(raise_dpb_nal(&carplay_like(4, 0, 4), 0), Err("off"));
        assert_eq!(
            raise_dpb_nal(&carplay_like(4, 2, 4), 1),
            Err("the stream declares reordering")
        );
        let mut w = Writer::default();
        w.bits(77, 8).bits(0x40, 8).bits(31, 8).ue(0);
        w.ue(0)
            .ue(2)
            .ue(1)
            .bits(0, 1)
            .ue(79)
            .ue(29)
            .bits(1, 1)
            .bits(1, 1)
            .bits(0, 1);
        w.bits(0, 1);
        assert_eq!(
            raise_dpb_nal(&w.nal(), 1),
            Err("no VUI bitstream restriction")
        );
        // field coded
        let mut w = Writer::default();
        w.bits(77, 8).bits(0, 8).bits(30, 8).ue(0);
        w.ue(0)
            .ue(2)
            .ue(1)
            .bits(0, 1)
            .ue(44)
            .ue(17)
            .bits(0, 1)
            .bits(0, 1)
            .bits(1, 1)
            .bits(0, 1);
        w.bits(1, 1).bits(0, 4).bits(0, 3).bits(0, 1);
        w.bits(1, 1)
            .bits(1, 1)
            .ue(0)
            .ue(0)
            .ue(16)
            .ue(16)
            .ue(0)
            .ue(1);
        assert_eq!(raise_dpb_nal(&w.nal(), 1), Err("field coded"));
        // data after the VUI (a stray byte before the stop bit's byte)
        let mut sps = carplay_like(4, 0, 4);
        let last = sps.pop().unwrap();
        sps.extend_from_slice(&[0x80, last]);
        assert!(set_buffering(&sps, 5).is_err());
        // an extra zero byte at the end
        let mut sps = carplay_like(4, 0, 4);
        sps.push(0);
        assert_eq!(set_buffering(&sps, 5).err(), Some("data after the VUI"));
        // an emulation prevention byte where none is needed
        let mut sps = carplay_like(4, 0, 4);
        sps.insert(4, 3);
        assert!(set_buffering(&sps, 5).is_err());
        assert_eq!(raise_dpb_nal(&[0x68, 0xce], 1), Err("not an SPS"));
        assert_eq!(raise_dpb_nal(&[0x67, 100], 1), Err("not readable"));
    }

    #[test]
    fn the_avcc_record_stays_valid() {
        let sps = carplay_like(4, 0, 4);
        let mut rec = avcc(&sps);
        rec.extend_from_slice(&[0xfd, 0xf8, 0xf8, 0x00]); // High profile extension
        let (out, change) = raise_dpb_avcc(&rec, 1).unwrap();
        assert_eq!((change.from, change.to), (4, 5));
        let (new_sps, _) = raise_dpb_nal(&sps, 1).unwrap();
        let len = usize::from(u16::from_be_bytes([out[6], out[7]]));
        assert_eq!(&out[..6], &rec[..6]);
        assert_eq!(&out[8..8 + len], &new_sps[..]);
        assert_eq!(&out[8 + len..], &rec[8 + sps.len()..], "PPS and extension");
        assert_eq!(from_avcc(&out).unwrap().restriction, Some((0, 5)));
        assert_eq!(avcc_length_size(&out), Some(4));
        // left as it is: no change at all
        assert_eq!(raise_dpb_avcc(&rec, 0), Err("off"));
        assert_eq!(raise_dpb_avcc(&rec[..20], 1), Err("short"));
        assert_eq!(
            raise_dpb_avcc(&[1, 100, 0, 32, 0xff, 0xe0, 0], 1),
            Err("no SPS")
        );
    }

    #[test]
    fn an_sps_in_the_stream_is_rewritten_too() {
        let sps = carplay_like(4, 0, 4);
        let pps = [0x68, 0xce, 0x3c, 0x80];
        let idr = [0x65, 0x88, 0x84, 0x00, 0x33];
        let mut au = Vec::new();
        for nal in [&sps[..], &pps, &idr] {
            au.extend_from_slice(&(nal.len() as u32).to_be_bytes());
            au.extend_from_slice(nal);
        }
        let out = raise_dpb_in_access_unit(&au, 4, 1).unwrap();
        let (new_sps, _) = raise_dpb_nal(&sps, 1).unwrap();
        let mut want = Vec::new();
        for nal in [&new_sps[..], &pps, &idr] {
            want.extend_from_slice(&(nal.len() as u32).to_be_bytes());
            want.extend_from_slice(nal);
        }
        assert_eq!(out, want);
        // two-byte lengths
        let mut au2 = Vec::new();
        for nal in [&idr[..], &sps] {
            au2.extend_from_slice(&(nal.len() as u16).to_be_bytes());
            au2.extend_from_slice(nal);
        }
        let out = raise_dpb_in_access_unit(&au2, 2, 1).unwrap();
        assert_eq!(&out[..2 + idr.len()], &au2[..2 + idr.len()]);
        assert_eq!(&out[2 + idr.len() + 2..], &new_sps[..]);
        // nothing to do
        let mut slice = Vec::new();
        slice.extend_from_slice(&(idr.len() as u32).to_be_bytes());
        slice.extend_from_slice(&idr);
        assert_eq!(raise_dpb_in_access_unit(&slice, 4, 1), None);
        assert_eq!(raise_dpb_in_access_unit(&au, 4, 0), None);
        assert_eq!(raise_dpb_in_access_unit(&au[..au.len() - 1], 4, 1), None);
        assert_eq!(
            raise_dpb_in_access_unit(&[0, 0, 0, 1, 0x67, 100], 4, 1),
            None
        );
    }

    #[test]
    fn random_vui_values_round_trip() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % u64::from(n)) as u32
        };
        let mut cases = 0;
        for _ in 0..2000 {
            let mut w = Writer::default();
            let high = next(2) == 1;
            w.bits(if high { 100 } else { 77 }, 8)
                .bits((next(2) << 6).into(), 8)
                .bits([30u64, 31, 32, 40, 41][next(5) as usize], 8)
                .ue(next(32));
            if high {
                w.ue(1).ue(next(3)).ue(next(3)).bits(0, 1).bits(0, 1);
            }
            w.ue(next(13))
                .ue(0)
                .ue(next(13))
                .ue(next(17))
                .bits(next(2).into(), 1);
            w.ue(next(200))
                .ue(next(120))
                .bits(1, 1)
                .bits(next(2).into(), 1);
            if next(2) == 1 {
                w.bits(1, 1).ue(next(5)).ue(next(5)).ue(next(5)).ue(next(5));
            } else {
                w.bits(0, 1);
            }
            w.bits(1, 1);
            if next(2) == 1 {
                let idc = next(256);
                w.bits(1, 1).bits(idc.into(), 8);
                if idc == 255 {
                    w.bits(next(u32::MAX).into(), 32);
                }
            } else {
                w.bits(0, 1);
            }
            if next(2) == 1 {
                w.bits(1, 1).bits(next(2).into(), 1); // overscan
            } else {
                w.bits(0, 1);
            }
            w.bits(0, 1).bits(0, 1); // video signal, chroma loc
            if next(2) == 1 {
                w.bits(1, 1)
                    .bits(next(u32::MAX).into(), 32)
                    .bits(next(u32::MAX).into(), 32);
                w.bits(next(2).into(), 1);
            } else {
                w.bits(0, 1);
            }
            let hrd = next(2) == 1;
            if hrd {
                w.bits(1, 1)
                    .ue(0)
                    .bits(next(16).into(), 4)
                    .bits(next(16).into(), 4);
                w.ue(next(100_000))
                    .ue(next(100_000))
                    .bits(next(2).into(), 1);
                w.bits(next(32).into(), 5)
                    .bits(next(32).into(), 5)
                    .bits(next(32).into(), 5);
                w.bits(next(32).into(), 5);
            } else {
                w.bits(0, 1);
            }
            w.bits(0, 1);
            if hrd {
                w.bits(next(2).into(), 1);
            }
            w.bits(next(2).into(), 1).bits(1, 1).bits(next(2).into(), 1);
            w.ue(next(3))
                .ue(next(17))
                .ue(next(17))
                .ue(next(17))
                .ue(next(3))
                .ue(next(17));
            let nal = w.nal();
            let Some(f) = parse_nal(&nal) else { continue };
            let Some(l) = layout(&unescape(&nal[1..])) else {
                continue;
            };
            assert_eq!(l.end / 8 + 1, unescape(&nal[1..]).len());
            rewrite_keeps(&nal);
            let v = next(17);
            let (out, _) = set_buffering(&nal, v).unwrap();
            assert_eq!(parse_nal(&out).unwrap().restriction.unwrap().1, v);
            assert!(f.restriction.is_some());
            cases += 1;
        }
        assert!(cases > 1500, "{cases}");
    }
}
