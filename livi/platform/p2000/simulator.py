#!/usr/bin/env python3
"""Run the real OpenP2000 Slint executable in a disposable P2000 rootfs VM."""

from __future__ import annotations

import argparse
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import select
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

PORT_ROOT = Path(__file__).resolve().parent
FORK_ROOT = PORT_ROOT.parent.parent
REPO = Path(os.environ.get("OPENP2000_P2000_REPO", str(FORK_ROOT.parent.parent))).resolve()
sys.path.insert(0, str(REPO / "scripts"))

KEYS = {"Left", "Right", "Up", "Down", "Return", "Escape", "Home"}


def executable_identity(path: Path) -> dict:
    data = path.read_bytes()
    if len(data) < 52 or data[:6] != b"\x7fELF\x01\x01":
        raise ValueError("OpenP2000 must be a little-endian ELF32 executable")
    kind, machine = struct.unpack_from("<HH", data, 16)
    flags = struct.unpack_from("<I", data, 36)[0]
    if kind not in (2, 3) or machine != 40 or not flags & 0x400:
        raise ValueError("OpenP2000 must target ARM32 hard-float")
    return {"binary_sha256": hashlib.sha256(data).hexdigest(), "binary_bytes": len(data),
            "elf_class": 32, "machine": "ARM", "hard_float": True}


def read_reply(stream, timeout: float) -> dict:
    if not select.select([stream], [], [], timeout)[0]:
        raise RuntimeError("Timed out waiting for VM control")
    line = stream.readline(65537)
    if not line or len(line) > 65536:
        raise RuntimeError("Invalid VM control response")
    reply = json.loads(line)
    if not isinstance(reply, dict):
        raise RuntimeError("Invalid VM control object")
    return reply

PAGE = """<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<title>OpenP2000 · BMW CIC simulator</title><style>
*{box-sizing:border-box}body{margin:0;background:#101114;color:#e6e7ea;font:15px system-ui}
main{max-width:1400px;margin:35px auto;padding:24px}header{display:flex;justify-content:space-between;align-items:center}
h1{font-weight:500;margin:0 0 8px}p,small{color:#a5a8ad}#screen{width:100%;aspect-ratio:8/3;object-fit:contain;background:#000;border:1px solid #42444a}
nav{display:flex;gap:8px;margin:20px 0;flex-wrap:wrap}button{background:#25272c;color:white;border:1px solid #52555e;padding:12px 22px;border-radius:5px;cursor:pointer}
button:focus{outline:2px solid #c83232}#status{margin:18px 0}kbd{color:#eee}</style>
<main><header><div><h1>OpenP2000</h1><p>Native Rust / Slint · BMW CIC · 1280 × 480</p></div><small>Disposable P2000 simulator</small></header>
<div id="status">Starting…</div><img id="screen" alt="Actual OpenP2000 framebuffer" tabindex="0">
<nav><button data-key="Left">←</button><button data-key="Up">↑</button><button data-key="Return">Select</button><button data-key="Down">↓</button><button data-key="Right">→</button><button data-key="Escape">Back</button><button data-key="Home">Home</button><button data-replay="cp">CarPlay replay</button><button data-replay="aa">Android Auto replay</button></nav>
<p>Use the arrow keys, Enter, Escape and Home. The screen comes from the running Slint application in QEMU.</p>
<small>No phone or vehicle is connected. QEMU does not emulate the ARK Hantro accelerator. Hardware decoding is qualified separately.</small></main>
<script>let pending=Promise.resolve();function send(key,pressed){pending=pending.catch(()=>{}).then(()=>fetch('/key',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({key,pressed})}));}
const keys={ArrowLeft:'Left',ArrowRight:'Right',ArrowUp:'Up',ArrowDown:'Down',Enter:'Return',Escape:'Escape',Home:'Home'};
for(const type of ['keydown','keyup'])document.addEventListener(type,e=>{if(keys[e.key]){e.preventDefault();send(keys[e.key],type==='keydown')}});
document.querySelectorAll('[data-key]').forEach(b=>b.onclick=()=>{send(b.dataset.key,true);send(b.dataset.key,false)});
document.querySelectorAll('[data-replay]').forEach(b=>b.onclick=()=>{pending=pending.catch(()=>{}).then(()=>fetch('/replay',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({protocol:b.dataset.replay})}))});
async function refresh(){try{const r=await fetch('/frame',{cache:'no-store'});if(r.status===200){const url=URL.createObjectURL(await r.blob()),img=document.querySelector('#screen'),old=img.src;img.src=url;if(old.startsWith('blob:'))URL.revokeObjectURL(old)}const s=await(await fetch('/status')).json();document.querySelector('#status').textContent=s.status}catch(e){}setTimeout(refresh,250)}refresh();</script>"""


def guest() -> None:
    from rootfs_emulate import GUEST_INIT, build_initramfs

    out = Path("/output")
    additions = """modprobe virtio_gpu
cp /openp2000 /newroot/emulation/openp2000
cp /activate-virtual-fb /newroot/emulation/activate-virtual-fb
cp /openp2000-h264 /newroot/emulation/openp2000-h264
for asset in source.h264 carplay.avcc config.avcc cp-replay.png aa-replay.png; do
    cp /fixtures/$asset /newroot/emulation/$asset
done
chmod 755 /newroot/emulation/openp2000
echo P2000_SWITCHING_TO_VENDOR_INIT"""
    init = GUEST_INIT.replace("echo P2000_SWITCHING_TO_VENDOR_INIT", additions)
    check = r'''#!/bin/sh
set -eu
export PATH=/emulation:/bin:/sbin:/usr/bin:/usr/sbin
echo OPENP2000_VENDOR_INIT_COMPLETED
mkdir -p /tmp/openp2000
port=
for p in /dev/vport*p1; do
    [ -c "$p" ] && port=$p && break
done
test -n "$port"
i=0
while [ ! -c /dev/fb0 ] && [ "$i" -lt 20 ]; do sleep 1; i=$((i+1)); done
test -c /dev/fb0
/emulation/activate-virtual-fb
mkdir -p /tmp/openp2000-video
/emulation/openp2000-h264 verify-library /usr/lib/libmfc.so
/emulation/openp2000-h264 prepare --source cp --input /emulation/carplay.avcc --config /emulation/config.avcc --output /tmp/openp2000-video/cp.h264
/emulation/openp2000-h264 prepare --source aa --input /emulation/source.h264 --output /tmp/openp2000-video/aa.h264
echo OPENP2000_ARM32_CP_AA_INGRESS_PASS
if /emulation/openp2000-h264 hardware --source aa --input /emulation/source.h264 --library /usr/lib/libmfc.so --allow-exclusive-hardware > /tmp/openp2000-video/hardware-check.txt 2>&1; then
    echo OPENP2000_UNEXPECTED_HARDWARE_SUCCESS
    exit 1
fi
grep hx170dec /tmp/openp2000-video/hardware-check.txt
echo OPENP2000_NO_ASIC_CORRECTLY_REJECTED
echo OPENP2000_ARM_EXECUTABLE_STARTING
/emulation/openp2000 --width 1280 --height 480 --output /tmp/openp2000 --framebuffer /dev/fb0 --interactive < "$port"
echo OPENP2000_APPLICATION_EXITED
'''
    with tempfile.TemporaryDirectory(prefix="openp2000-vm-") as temp:
        initrd, version = build_initramfs(
            Path("/input/rootfs.img"), out, Path(temp),
            extra_modules=("virtio_gpu", "virtio_console"),
            guest_init=init, guest_check=check,
            extra_files=((Path("/input/openp2000"), "openp2000"),
                         (Path("/input/activate-virtual-fb"), "activate-virtual-fb"),
                         (Path("/input/openp2000-h264"), "openp2000-h264")) + tuple(
                             (Path("/fixtures") / name, "fixtures/" + name)
                             for name in ("source.h264", "carplay.avcc", "config.avcc", "cp-replay.png", "aa-replay.png")),
        )
    command = [
        "qemu-system-aarch64", "-machine", "virt", "-cpu", "cortex-a53",
        "-accel", "tcg", "-m", "1536", "-smp", "1", "-display", "none",
        "-serial", "stdio", "-monitor", "none", "-nic", "none", "-no-reboot",
        "-qmp", "unix:/tmp/openp2000-qmp.sock,server=on,wait=off",
        "-device", "virtio-gpu-pci,xres=1280,yres=480",
        "-device", "virtio-serial-pci",
        "-chardev", "socket,id=input,path=/tmp/openp2000-input.sock,server=on,wait=off",
        "-device", "virtserialport,chardev=input,name=openp2000.input,nr=1",
        "-kernel", str(out / "test-kernel.Image"), "-initrd", str(initrd),
        "-append", "console=ttyAMA0 rdinit=/init panic=-1",
    ]
    (out / "qemu-command.json").write_text(json.dumps(command, indent=2) + "\n")
    (out / "kernel-version.txt").write_text(version + "\n")
    with (out / "serial.log").open("w") as log:
        raise SystemExit(subprocess.call(command, stdout=log, stderr=subprocess.STDOUT))


def connect(path: str) -> socket.socket:
    sock = socket.socket(socket.AF_UNIX)
    for _ in range(180):
        try:
            sock.connect(path)
            sock.settimeout(15)
            return sock
        except (FileNotFoundError, ConnectionRefusedError):
            time.sleep(.5)
    raise RuntimeError(f"Timed out waiting for {path}")


def bridge() -> None:
    qmp = connect("/tmp/openp2000-qmp.sock")
    stream = qmp.makefile("rwb", buffering=0)
    stream.readline()

    def request(command: dict) -> dict:
        stream.write(json.dumps(command).encode() + b"\n")
        while True:
            reply = json.loads(stream.readline())
            if "return" in reply or "error" in reply:
                return reply

    request({"execute": "qmp_capabilities"})
    inputs = connect("/tmp/openp2000-input.sock")
    print(json.dumps({"ready": True}), flush=True)
    for line in sys.stdin:
        try:
            command = json.loads(line)
            if "input" in command:
                inputs.sendall(json.dumps(command["input"]).encode() + b"\n")
                reply = {"return": {}}
            else:
                reply = request(command)
        except Exception as error:
            reply = {"error": str(error)}
        print(json.dumps(reply), flush=True)


class Session:
    def __init__(self, image: Path, binary: Path, output: Path):
        self.image, self.binary, self.output = image, binary, output
        self.name = f"openp2000-{time.time_ns()}"
        self.status = "Starting the disposable VM…"
        self.frame = b""
        self.lock = threading.Lock()
        self.cleanup_lock = threading.Lock()
        self.stopped = False
        self.control = None
        self.bridge_ready = False
        self.process = None
        self.expected_binary = executable_identity(binary)["binary_sha256"]
        self.expected_image = hashlib.sha256(image.read_bytes()).hexdigest()

    def rpc(self, command: dict) -> dict:
        with self.lock:
            if not self.bridge_ready or not self.control or self.control.poll() is not None:
                raise RuntimeError("VM control is not ready")
            self.control.stdin.write(json.dumps(command) + "\n")
            self.control.stdin.flush()
            reply = read_reply(self.control.stdout, 20)
            if "error" in reply:
                raise RuntimeError(str(reply["error"]))
            return reply

    def run(self) -> None:
        # Only the legacy VM capture needs the external frame converter.
        from rootfs_ui_live import ppm_to_png

        command = ["docker", "run", "--rm", "--name", self.name, "--network", "none",
                   "--cap-drop", "ALL", "--security-opt", "no-new-privileges", "--read-only",
                   "--tmpfs", "/tmp:rw,exec,size=2g", "-v", f"{REPO}:/repo:ro", "-v", f"{PORT_ROOT}:/port:ro",
                   "-e", "OPENP2000_P2000_REPO=/repo",
                   "-v", f"{self.image}:/input/rootfs.img:ro", "-v", f"{self.binary}:/input/openp2000:ro",
                   "-v", f"{self.binary.parent / 'openp2000-activate-virtual-fb'}:/input/activate-virtual-fb:ro",
                   "-v", f"{self.binary.parent / 'openp2000-h264-armv7'}:/input/openp2000-h264:ro",
                   "-v", f"{self.binary.parent / 'replay'}:/fixtures:ro",
                   "-v", f"{self.output}:/output", "p2000-emulation:0.1", "python3",
                   "/port/simulator.py", "--guest"]
        try:
            if (executable_identity(self.binary)["binary_sha256"] != self.expected_binary
                    or hashlib.sha256(self.image.read_bytes()).hexdigest() != self.expected_image):
                raise RuntimeError("Simulator input changed after identity capture")
            with (self.output / "launcher.log").open("w") as log:
                self.process = subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT)
                for _ in range(60):
                    if subprocess.run(["docker", "inspect", self.name], stdout=subprocess.DEVNULL,
                                      stderr=subprocess.DEVNULL, timeout=10).returncode == 0:
                        break
                    if self.process.poll() is not None:
                        raise RuntimeError("Container launch failed")
                    time.sleep(.25)
                with self.lock:
                    self.control = subprocess.Popen(
                        ["docker", "exec", "-i", self.name, "python3", "/port/simulator.py", "--bridge"],
                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, text=True, bufsize=1)
                    if not read_reply(self.control.stdout, 100).get("ready"):
                        raise RuntimeError("QEMU control did not become ready")
                    self.bridge_ready = True
                while not self.stopped:
                    if self.process.poll() is not None:
                        raise RuntimeError("VM exited; inspect serial.log")
                    self.rpc({"input": {"advance_ms": 200}})
                    self.rpc({"execute": "screendump", "arguments": {"filename": "/output/frame.ppm"}})
                    self.frame = ppm_to_png((self.output / "frame.ppm").read_bytes())
                    temp = self.output / "latest.tmp"
                    temp.write_bytes(self.frame)
                    temp.replace(self.output / "latest.png")
                    serial = (self.output / "serial.log").read_text(errors="replace")
                    if "OPENP2000_APPLICATION_EXITED" in serial:
                        raise RuntimeError("OpenP2000 exited; inspect serial.log")
                    self.status = ("OpenP2000 running · use the D-pad or keyboard" if '"ready"' in serial
                                   else "Booting the P2000 userspace…")
                    time.sleep(.2)
        except Exception as error:
            self.status = f"Stopped: {error}"
        finally:
            self.stop()

    def stop(self) -> None:
        self.stopped = True
        self.bridge_ready = False
        with self.cleanup_lock:
            subprocess.run(["docker", "rm", "-f", self.name], stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL, timeout=20)
            if self.control and self.control.poll() is None:
                if self.control.stdin:
                    self.control.stdin.close()
                self.control.terminate()
                try:
                    self.control.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    self.control.kill()
                    self.control.wait(timeout=5)
            if self.process and self.process.poll() is None:
                try:
                    self.process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    self.process.terminate()
                    self.process.wait(timeout=5)


def serve(args: argparse.Namespace) -> None:
    image, binary, output = args.image.resolve(), args.binary.resolve(), args.output.resolve()
    if not image.is_file() or not binary.is_file():
        raise ValueError("A built executable and rootfs image are required")
    for name in ("openp2000-h264-armv7", "openp2000-activate-virtual-fb"):
        if not (binary.parent / name).is_file():
            raise ValueError(f"Missing simulator component: {name}")
    for name in ("source.h264", "carplay.avcc", "config.avcc", "cp-replay.png", "aa-replay.png"):
        if not (binary.parent / "replay" / name).is_file():
            raise ValueError(f"Missing replay fixture: {name}")
    output.mkdir(parents=True, exist_ok=False)
    session = Session(image, binary, output)
    identity = {"image": str(image), "image_sha256": session.expected_image,
                "binary": str(binary), **executable_identity(binary),
                "width": 1280, "height": 480, "hardware_acceleration_emulated": False}
    (output / "source.json").write_text(json.dumps(identity, indent=2) + "\n")

    class Handler(BaseHTTPRequestHandler):
        def send(self, code: int, value: bytes, kind: str = "application/json") -> None:
            self.send_response(code)
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(value)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(value)

        def do_GET(self) -> None:
            if self.path == "/":
                self.send(200, PAGE.encode(), "text/html; charset=utf-8")
            elif self.path == "/frame":
                self.send(200 if session.frame else 204, session.frame, "image/png")
            elif self.path == "/status":
                self.send(200, json.dumps({"status": session.status, **identity}).encode())
            else:
                self.send_error(404)

        def do_POST(self) -> None:
            if self.headers.get("Origin") != f"http://127.0.0.1:{args.port}":
                self.send_error(403)
                return
            try:
                length = int(self.headers.get("Content-Length", "0"))
                if not 0 < length <= 1024:
                    raise ValueError("Invalid request size")
                data = json.loads(self.rfile.read(length))
                if not isinstance(data, dict):
                    raise ValueError("Expected a command object")
                if self.path == "/key":
                    if (type(data.get("key")) is not str or data["key"] not in KEYS
                            or type(data.get("pressed")) is not bool):
                        raise ValueError("Invalid key command")
                    session.rpc({"input": {"key": data["key"], "pressed": data["pressed"]}})
                elif self.path == "/replay" and data.get("protocol") in ("cp", "aa"):
                    protocol = data["protocol"]
                    session.rpc({"input": {"replay_frame": f"/emulation/{protocol}-replay.png",
                                             "protocol": "CarPlay" if protocol == "cp" else "Android Auto"}})
                else:
                    raise ValueError("Invalid command")
                self.send(200, b'{"ok":true}')
            except (ValueError, RuntimeError, KeyError) as error:
                self.send(400, json.dumps({"error": str(error)}).encode())

        def log_message(self, *_args) -> None:
            pass

    server = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    worker = threading.Thread(target=session.run, daemon=True)
    worker.start()
    print(f"OpenP2000 simulator: http://127.0.0.1:{args.port}", flush=True)
    try:
        server.serve_forever()
    finally:
        session.stop()
        server.server_close()
        worker.join(timeout=25)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--guest", action="store_true")
    parser.add_argument("--bridge", action="store_true")
    parser.add_argument("--image", type=Path, default=REPO / "firmware/modified/system/native_ui_call_quality_dpad_20261104/rootfs.img")
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--port", type=int, default=8770)
    args = parser.parse_args()
    if args.guest:
        guest()
    elif args.bridge:
        bridge()
    elif args.binary and args.output:
        serve(args)
    else:
        parser.error("--binary and --output are required")


if __name__ == "__main__":
    main()
