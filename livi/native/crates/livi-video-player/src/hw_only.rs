// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! P2000 (`LIVI_GST_SINK=arkfb`): a file is decoded in hardware or not at all. The one
//! Cortex-A5 cannot decode video, and the layer shows only what the decoder writes. Another
//! codec, or H.264 the Hantro G1 does not take, ends the player with its reason.

use gstreamer as gst;
use gstreamer::prelude::*;
use livi_output_proto::Refused;

/// The decoder's limits (`hantro` driver, G1: 48..1920 x 48..1088, 8 bit 4:2:0).
const WIDTH: std::ops::RangeInclusive<i32> = 48..=1920;
const HEIGHT: std::ops::RangeInclusive<i32> = 48..=1088;
const PROFILES: [&str; 6] = [
    "constrained-baseline",
    "baseline",
    "main",
    "high",
    "constrained-high",
    "progressive-high",
];

/// Takes every software video decoder out of the choice playbin3 has. The process makes its
/// other decoders by name, their rank does not matter.
pub fn no_software_decoders() {
    for factory in gst::ElementFactory::factories_with_type(
        gst::ElementFactoryType::DECODER | gst::ElementFactoryType::MEDIA_VIDEO,
        gst::Rank::MARGINAL,
    ) {
        if !factory.has_type(gst::ElementFactoryType::HARDWARE) {
            factory.set_rank(gst::Rank::NONE);
        }
    }
}

/// The file's streams: the reason when it has video and none of it can be decoded.
pub fn refused_streams<'a>(
    streams: impl IntoIterator<Item = (gst::StreamType, Option<&'a gst::CapsRef>)>,
) -> Option<Refused> {
    let mut first = None;
    for (kind, caps) in streams {
        if !kind.contains(gst::StreamType::VIDEO) {
            continue;
        }
        // Without caps yet: the decoder's own refusal is heard later.
        let refused = refused(caps?)?;
        first.get_or_insert(refused);
    }
    first
}

/// The reason one video stream cannot be decoded; None for one that can.
pub fn refused(caps: &gst::CapsRef) -> Option<Refused> {
    let s = caps.structure(0)?;
    if s.name() != "video/x-h264" {
        return Some(Refused::codec(&codec_name(s)));
    }
    let text = |field: &str| s.get::<&str>(field).ok();
    if let Some(profile) = text("profile").filter(|p| !PROFILES.contains(p)) {
        return Some(Refused::profile(profile));
    }
    if let Some(chroma) = text("chroma-format").filter(|c| *c != "4:2:0") {
        return Some(Refused::profile(chroma));
    }
    if let Some(depth) = s
        .get::<u32>("bit-depth-luma")
        .ok()
        .filter(|depth| *depth != 8)
    {
        return Some(Refused::profile(&format!("{depth}-bit")));
    }
    let (w, h) = (s.get::<i32>("width").ok()?, s.get::<i32>("height").ok()?);
    (!WIDTH.contains(&w) || !HEIGHT.contains(&h)).then(|| Refused::Size {
        width: w.try_into().unwrap_or(u16::MAX),
        height: h.try_into().unwrap_or(u16::MAX),
    })
}

/// decodebin3's word that it has no decoder for a video stream it found.
pub fn no_decoder(message: &gst::StructureRef) -> Option<Refused> {
    if message.name() != "missing-plugin" || message.get::<&str>("type") != Ok("decoder") {
        return None;
    }
    let caps = message.get::<gst::Caps>("detail").ok()?;
    let name = caps.structure(0)?.name();
    if !name.starts_with("video/") && !name.starts_with("image/") {
        return None;
    }
    Some(refused(&caps).unwrap_or_else(|| Refused::profile("H.264")))
}

fn codec_name(s: &gst::StructureRef) -> String {
    let version = |field: &str| s.get::<i32>(field).unwrap_or(0);
    match s.name().as_str() {
        "video/x-h265" => "HEVC".into(),
        "video/x-h266" => "VVC".into(),
        "video/x-av1" => "AV1".into(),
        "video/x-vp8" => "VP8".into(),
        "video/x-vp9" => "VP9".into(),
        "video/x-divx" | "video/x-xvid" => "DivX".into(),
        "video/x-msmpeg" => "MS-MPEG-4".into(),
        "video/x-wmv" => "WMV".into(),
        "video/mpeg" => match version("mpegversion") {
            4 => "MPEG-4".into(),
            v => format!("MPEG-{v}"),
        },
        "image/jpeg" => "MJPEG".into(),
        "video/x-raw" => "raw".into(),
        other => other
            .trim_start_matches("video/")
            .trim_start_matches("image/")
            .trim_start_matches("x-")
            .to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(s: &str) -> gst::Caps {
        gst::init().unwrap();
        s.parse().unwrap()
    }

    fn why(s: &str) -> Option<String> {
        refused(&caps(s)).map(|r| r.detail())
    }

    #[test]
    fn h264_the_decoder_takes_is_not_refused() {
        for ok in [
            "video/x-h264,width=1920,height=1080,profile=high,bit-depth-luma=(uint)8,chroma-format=4:2:0",
            "video/x-h264,width=1280,height=480,profile=main",
            "video/x-h264,profile=constrained-baseline",
            "video/x-h264",
        ] {
            assert_eq!(why(ok), None, "{ok}");
        }
    }

    #[test]
    fn other_codecs_are_named() {
        for (s, name) in [
            ("video/x-h265,width=1280,height=720", "HEVC"),
            ("video/x-vp9", "VP9"),
            ("video/mpeg,mpegversion=4,systemstream=false", "MPEG-4"),
            ("video/mpeg,mpegversion=2", "MPEG-2"),
            ("image/jpeg", "MJPEG"),
            ("video/x-flash-video", "flash-video"),
        ] {
            assert_eq!(refused(&caps(s)), Some(Refused::codec(name)), "{s}");
        }
    }

    #[test]
    fn profiles_and_sizes_past_the_decoder_are_refused() {
        assert_eq!(why("video/x-h264,profile=high-10"), Some("high-10".into()));
        assert_eq!(
            why("video/x-h264,profile=high,chroma-format=4:2:2"),
            Some("4:2:2".into())
        );
        assert_eq!(
            why("video/x-h264,bit-depth-luma=(uint)10"),
            Some("10-bit".into())
        );
        assert_eq!(
            why("video/x-h264,width=3840,height=2160"),
            Some("3840x2160".into())
        );
        assert_eq!(
            why("video/x-h264,width=1080,height=1920"),
            Some("1080x1920".into())
        );
    }

    #[test]
    fn a_file_is_refused_only_when_none_of_its_video_can_be_shown() {
        let (h264, jpeg, aac) = (
            caps("video/x-h264"),
            caps("image/jpeg"),
            caps("audio/mpeg,mpegversion=4"),
        );
        let (v, a) = (gst::StreamType::VIDEO, gst::StreamType::AUDIO);
        assert_eq!(refused_streams([(a, Some(aac.as_ref()))]), None);
        assert_eq!(
            refused_streams([(v, Some(jpeg.as_ref())), (v, Some(h264.as_ref()))]),
            None
        );
        assert_eq!(
            refused_streams([(a, Some(aac.as_ref())), (v, Some(jpeg.as_ref()))]),
            Some(Refused::codec("MJPEG"))
        );
        assert_eq!(refused_streams([(v, None)]), None);
    }

    #[test]
    fn a_missing_video_decoder_is_a_reason_and_a_missing_audio_one_is_not() {
        gst::init().unwrap();
        let message = |detail: &str| {
            gst::Structure::builder("missing-plugin")
                .field("type", "decoder")
                .field("detail", caps(detail))
                .build()
        };
        assert_eq!(
            no_decoder(&message("video/x-vp8")),
            Some(Refused::codec("VP8"))
        );
        assert_eq!(
            no_decoder(&message("video/x-h264,profile=high")),
            Some(Refused::profile("H.264"))
        );
        assert_eq!(no_decoder(&message("audio/x-ac3")), None);
        assert_eq!(no_decoder(&gst::Structure::new_empty("redirect")), None);
    }
}
