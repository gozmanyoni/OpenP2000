"""Guard simulator evidence and control readiness without starting a VM."""

import importlib.util
import json
import os
from pathlib import Path
import struct
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("openp2000_simulator", ROOT / "simulator.py")
SIMULATOR = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SIMULATOR)


def elf32(machine=40, flags=0x5000400):
    data = bytearray(52)
    data[:6] = b"\x7fELF\x01\x01"
    struct.pack_into("<HH", data, 16, 2, machine)
    struct.pack_into("<I", data, 36, flags)
    return data


class SimulatorEvidenceTests(unittest.TestCase):
    def test_actual_arm32_identity_is_recorded(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "ui"
            path.write_bytes(elf32())
            identity = SIMULATOR.executable_identity(path)
            self.assertEqual(identity["elf_class"], 32)
            self.assertTrue(identity["hard_float"])
            self.assertEqual(identity["binary_bytes"], 52)
            self.assertEqual(len(identity["binary_sha256"]), 64)

    def test_filename_cannot_disguise_wrong_architecture(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "openp2000-ui-armv7"
            for data in (b"not ELF", elf32(machine=183), elf32(flags=0)):
                path.write_bytes(data)
                with self.assertRaises(ValueError):
                    SIMULATOR.executable_identity(path)
            data = elf32()
            data[4] = 2
            path.write_bytes(data)
            with self.assertRaises(ValueError):
                SIMULATOR.executable_identity(path)

    def test_control_timeout_and_invalid_objects_are_bounded(self):
        read_fd, write_fd = os.pipe()
        with os.fdopen(read_fd, "r") as stream, os.fdopen(write_fd, "w") as writer:
            with self.assertRaisesRegex(RuntimeError, "Timed out"):
                SIMULATOR.read_reply(stream, 0)
            writer.write("[]\n")
            writer.flush()
            with self.assertRaisesRegex(RuntimeError, "object"):
                SIMULATOR.read_reply(stream, 1)
            writer.write(json.dumps({"ready": True}) + "\n")
            writer.flush()
            self.assertEqual(SIMULATOR.read_reply(stream, 1), {"ready": True})

    def test_early_key_cannot_consume_startup_handshake(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            image, binary = root / "rootfs.img", root / "ui"
            image.write_bytes(b"fixture")
            binary.write_bytes(elf32())
            session = SIMULATOR.Session(image, binary, root)
            session.control = object()  # Accessing a pipe here would fail.
            with self.assertRaisesRegex(RuntimeError, "not ready"):
                session.rpc({"input": {"key": "Right", "pressed": True}})


if __name__ == "__main__":
    unittest.main()
