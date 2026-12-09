// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Prepare actual encoded CP/AA bytes for the common ARK decoder boundary.
//! `prepare` writes Annex-B for software replay, never claiming ASIC execution.

use openp2000_ark_video::legacy::{LIBMFC_SHA256, LegacyDecoder, verify_original_library};
use openp2000_ark_video::{H264Ingress, Source};
use std::io::Write;
use std::path::{Path, PathBuf};

const MAX_PACKET: usize = 16 * 1024 * 1024;

fn usage() -> &'static str {
    "openp2000-h264 prepare --source cp|aa --input FILE --output FILE [--config AVCC]\n\
     openp2000-h264 verify-library LIBMFC\n\
     openp2000-h264 hardware --source cp|aa --input FILE [--config AVCC] --library LIBMFC --allow-exclusive-hardware\n\
     CP input uses the length width from avcC; AA input is Annex-B.\n\
     Hardware mode requires ARM32 Linux and exclusive ownership of real ARK devices.\n\
     It decodes but does not configure or qualify a framebuffer/display."
}

fn read_bounded(path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if std::fs::metadata(path)?.len() > MAX_PACKET as u64 {
        return Err("encoded input exceeds 16 MiB".into());
    }
    let data = std::fs::read(path)?;
    if data.len() > MAX_PACKET {
        return Err("encoded input changed beyond size limit".into());
    }
    Ok(data)
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(mode) = args.first().map(String::as_str) else {
        return Err(usage().into());
    };
    if mode == "--help" || mode == "help" {
        println!("{}", usage());
        return Ok(());
    }
    if mode == "verify-library" {
        if args.len() != 2 {
            return Err(usage().into());
        }
        verify_original_library(Path::new(&args[1]), LIBMFC_SHA256)?;
        println!("{{\"library_hash_verified\":true,\"hardware_executed\":false}}");
        return Ok(());
    }
    if !matches!(mode, "prepare" | "hardware") {
        return Err(usage().into());
    }
    let mut source = None;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut config: Option<PathBuf> = None;
    let mut library: Option<PathBuf> = None;
    let mut allow_hardware = false;
    let mut at = 1;
    while at < args.len() {
        if args[at] == "--allow-exclusive-hardware" {
            allow_hardware = true;
            at += 1;
            continue;
        }
        let value = args.get(at + 1).ok_or_else(|| usage().to_owned())?;
        match args[at].as_str() {
            "--source" => {
                source = Some(match value.as_str() {
                    "cp" => Source::CarPlay,
                    "aa" => Source::AndroidAuto,
                    _ => return Err("source must be cp or aa".into()),
                })
            }
            "--input" => input = Some(value.into()),
            "--output" => output = Some(value.into()),
            "--config" => config = Some(value.into()),
            "--library" => library = Some(value.into()),
            _ => return Err(usage().into()),
        }
        at += 2;
    }
    let source = source.ok_or("missing --source")?;
    let data = read_bounded(&input.ok_or("missing --input")?)?;
    let mut ingress = H264Ingress::new(1, MAX_PACKET)?;
    if source == Source::CarPlay {
        ingress.configure_carplay(&read_bounded(&config.ok_or("CP requires --config")?)?)?;
    } else if config.is_some() {
        return Err("AA already carries Annex-B configuration; --config is CP-only".into());
    }
    let token = ingress.prepare(source, &data, 0)?;
    let summary = ingress.pool().metadata(token)?.nals;
    let bytes = ingress.pool().bytes(token)?.len();
    if mode == "prepare" {
        if allow_hardware || library.is_some() {
            return Err("hardware arguments are not accepted in prepare mode".into());
        }
        let output = output.ok_or("prepare requires --output")?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output)?;
        file.write_all(ingress.pool().bytes(token)?)?;
        file.sync_all()?;
        ingress.pool_mut().submit(token)?;
        ingress.pool_mut().consumed(token)?;
        println!(
            "{{\"source\":\"{}\",\"annex_b_bytes\":{bytes},\"nal_count\":{},\"has_idr\":{},\"hardware_executed\":false,\"mode\":\"encoded_prepare\"}}",
            if source == Source::CarPlay {
                "carplay"
            } else {
                "android-auto"
            },
            summary.count,
            summary.has_idr
        );
    } else {
        if !allow_hardware || output.is_some() {
            return Err(
                "hardware mode requires --allow-exclusive-hardware and accepts no --output".into(),
            );
        }
        // The explicit flag is an operator assertion that native projection is
        // stopped. Constructors still gate architecture, devices and exact hash.
        let mut decoder = unsafe {
            LegacyDecoder::open_exclusive(
                &library.ok_or("hardware requires --library")?,
                MAX_PACKET,
            )?
        };
        ingress.pool_mut().submit(token)?;
        let surfaces = decoder.decode(ingress.pool().bytes(token)?)?;
        ingress.pool_mut().consumed(token)?;
        println!(
            "{{\"mode\":\"legacy_hardware_decode\",\"vendor_decoder_called\":true,\"decoded_surfaces\":{},\"display_configured\":false,\"hardware_qualified\":false}}",
            surfaces.len()
        );
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("openp2000-h264: {error}");
        std::process::exit(1);
    }
}
