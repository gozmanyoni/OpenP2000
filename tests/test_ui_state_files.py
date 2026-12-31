# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
"""Every file the UI (livi/) writes in the root by default is kept across a power-off.

The UI names its files as `pub const FILE`, in the root the autostart mounts at /newroot;
install/nand-root.sh lists the files the NAND root copies to flash (NAND_STATE_COPY).
"""
import re
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
SETTINGS = REPO / "livi/native/crates/livi-ui-model/src/settings/openp2000"
FILE = re.compile(r'^pub const FILE: &str = "/newroot/(var/lib/openp2000/[^"]+)";$', re.M)


class UiStateFilesTests(unittest.TestCase):
    def test_the_nand_root_keeps_every_file_the_ui_writes(self):
        root = (REPO / "kernel-boot/k612/install/nand-root.sh").read_text(encoding="utf-8")
        kept = re.search(r'^NAND_STATE_COPY="([^"]*)"', root, re.M).group(1).split()
        written = {}
        for source in sorted(SETTINGS.glob("*.rs")):
            for path in FILE.findall(source.read_text(encoding="utf-8")):
                written[path] = source.name
        # The names the NAND scripts use too: a renamed constant must not empty this test.
        for name in ("setup", "wifi-country", "tyres", "volume", "revcam", "touch"):
            self.assertIn(f"var/lib/openp2000/{name}.conf", written)
        for path, source in written.items():
            self.assertIn(path, kept, f"{source} writes a file NAND_STATE_COPY does not keep")

    def test_the_owners_pictures_of_the_car(self):
        """The web interface writes them, the UI reads them: the same files and the same limit."""
        ui = (REPO / "livi/native/crates/openp2000-ui/src/display/home_picture.rs").read_text(encoding="utf-8")
        web = (REPO / "kernel-boot/k612/webui/src/carplay.c").read_text(encoding="utf-8")
        limit = re.search(r"^const MAX_BYTES: u64 = ([\d_]+);", ui, re.M).group(1).replace("_", "")
        self.assertRegex(web, rf"(?m)^#define HOME_MAX {limit}\b")
        self.assertIn('const DIR: &str = "/newroot/var/lib/openp2000";', ui)
        self.assertIn('#define DIR_PATH "/var/lib/openp2000"', web)
        self.assertIn('format!("home-{}.img"', ui)
        self.assertIn('"/home-%s.img"', web)

    def test_the_autostart_uses_that_root(self):
        autostart = (REPO / "kernel-boot/k612/initramfs/p2000-autostart").read_text(encoding="utf-8")
        self.assertRegex(autostart, r"(?m)^ROOT=/newroot$")


if __name__ == "__main__":
    unittest.main()
