#!/usr/bin/env python3
"""Exercise CP and AA H.264 ingress with real software decoding, without an ASIC."""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import subprocess


def run(command: list[str]) -> bytes:
    result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=False)
    if result.returncode:
        raise RuntimeError(f"{command[0]} exited {result.returncode}: {result.stderr.decode(errors='replace')[-4000:]}")
    return result.stdout


def nals(data: bytes) -> list[bytes]:
    starts = []
    at = 0
    while at + 3 <= len(data):
        if data[at:at + 4] == b"\0\0\0\1":
            starts.append((at, at + 4))
            at += 4
        elif data[at:at + 3] == b"\0\0\1":
            starts.append((at, at + 3))
            at += 3
        else:
            at += 1
    if not starts or any(data[:starts[0][0]]):
        raise ValueError("Expected an Annex-B test stream")
    units = []
    for index, (_, begin) in enumerate(starts):
        end = starts[index + 1][0] if index + 1 < len(starts) else len(data)
        unit = data[begin:end].rstrip(b"\0")
        if not unit:
            raise ValueError("Empty test NAL")
        units.append(unit)
    return units


def verify(binary: Path, output: Path) -> dict:
    output.mkdir(parents=True, exist_ok=False)
    original = output / "source.h264"
    font = "/src/native/crates/livi-ui/ui/fonts/Roboto-500.ttf"
    filters = ("testsrc2=size=1280x480:rate=30,"
               f"drawtext=fontfile={font}:text='OpenP2000 H.264 simulator replay':fontcolor=white:fontsize=36:"
               "box=1:boxcolor=black@0.8:x=32:y=32")
    run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", filters,
         "-frames:v", "12", "-c:v", "libx264", "-preset", "ultrafast",
         "-tune", "zerolatency", "-profile:v", "baseline", "-pix_fmt", "yuv420p",
         "-x264-params", "bframes=0:keyint=12:scenecut=0", "-f", "h264", str(original)])
    units = nals(original.read_bytes())
    sps = next(unit for unit in units if unit[0] & 31 == 7)
    pps = next(unit for unit in units if unit[0] & 31 == 8)
    if len(sps) < 4 or len(sps) > 65535 or len(pps) > 65535:
        raise ValueError("Invalid test parameter sets")
    avcc = bytes([1, sps[1], sps[2], sps[3], 255, 225])
    avcc += len(sps).to_bytes(2, "big") + sps + bytes([1]) + len(pps).to_bytes(2, "big") + pps
    config, payload = output / "config.avcc", output / "carplay.avcc"
    config.write_bytes(avcc)
    payload.write_bytes(b"".join(len(unit).to_bytes(4, "big") + unit for unit in units))
    baseline = run(["ffmpeg", "-v", "error", "-i", str(original), "-f", "rawvideo", "-pix_fmt", "yuv420p", "-"])
    expected = 1280 * 480 * 3 // 2 * 12
    if len(baseline) != expected:
        raise AssertionError(f"Unexpected decoded fixture length: {len(baseline)}")
    rows = []
    for source, input_path in (("cp", payload), ("aa", original)):
        normalized = output / f"{source}.h264"
        command = [str(binary), "prepare", "--source", source, "--input", str(input_path), "--output", str(normalized)]
        if source == "cp":
            command.extend(["--config", str(config)])
        status = json.loads(run(command))
        if status.get("hardware_executed") is not False:
            raise AssertionError("Replay must not claim hardware execution")
        decoded = run(["ffmpeg", "-v", "error", "-i", str(normalized), "-f", "rawvideo", "-pix_fmt", "yuv420p", "-"])
        if decoded != baseline:
            raise AssertionError(f"{source} framing changed decoded pixels")
        preview = output / f"{source}-replay.png"
        run(["ffmpeg", "-v", "error", "-i", str(normalized), "-vf", "select=eq(n\\,6)",
             "-frames:v", "1", str(preview)])
        rows.append({"source": source, "frames": 12, "width": 1280, "height": 480,
                     "pixel_sha256": hashlib.sha256(decoded).hexdigest(),
                     "matches_baseline": True, "ingress": status, "preview": str(preview)})
    report = {"passed": True, "mode": "actual_h264_software_replay", "hardware_executed": False,
              "phone_connected": False, "sources": rows,
              "limitations": ["Synthetic H.264 fixture, not a phone session", "FFmpeg software decoding does not emulate ARK ASIC"]}
    (output / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    return report


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    print(json.dumps(verify(args.binary, args.output), indent=2))


if __name__ == "__main__":
    main()
