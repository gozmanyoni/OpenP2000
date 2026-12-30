"""The UI's link order (ui_order.py, ui-link-order.ld) without a build."""

import importlib.util
from pathlib import Path
import re
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("ui_order", ROOT / "ui_order.py")
UI_ORDER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(UI_ORDER)

# The shapes GNU ld 2.44 writes: a long input section name on its own line
# with address and size on the next, a short one on one line, and the plain
# .text of an assembly object.
MAP = """\
Linker script and memory map

.init           0x00010134        0x8
 .init          0x00010134        0x4 crti.o

.text           0x00010140     0x1000
 *(.text._start_c)
 .text._start_c
                0x00010140       0x40 crt1.o
                0x00010140                _start_c
 .text.cold     0x00010180       0x80 lib.o
 .text          0x00010200      0x100 memcpy.lo
 .text._RNvCs1_3app4main
                0x00010300      0x200 app.o
 .text._RNvCs1_3app5never
                0x00010500      0x300 app.o

.rodata         0x00020000      0x100
 .rodata.x      0x00020000      0x100 app.o
"""


class LinkOrderTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.path = Path(self.dir.name)
        (self.path / "ui.map").write_text(MAP)

    def tearDown(self):
        self.dir.cleanup()

    def test_input_sections_are_read_from_both_line_shapes(self):
        names = [s[2] for s in UI_ORDER.input_sections(self.path / "ui.map")]
        self.assertEqual(
            names,
            [".text._start_c", ".text.cold", ".text", ".text._RNvCs1_3app4main", ".text._RNvCs1_3app5never"],
        )

    def test_order_lists_run_functions_once_in_first_run_order(self):
        # main runs, then the start, main again, the assembly .text and an
        # address outside every section.
        (self.path / "trace").write_text("10310\n10144\n10320\n10210\n90000\n")
        UI_ORDER.order(self.path / "ui.map", self.path / "order.ld", self.path / "trace")
        text = (self.path / "order.ld").read_text()
        self.assertEqual(
            re.findall(r"\*\((\S+)\)", text),
            [".text._RNvCs1_3app4main", ".text._start_c"],
        )
        self.assertIn(".text : {", text)
        self.assertTrue(UI_ORDER.check(self.path / "ui.map", self.path / "order.ld"))

    def test_a_later_trace_adds_only_what_the_first_did_not_run(self):
        (self.path / "start").write_text("10310\n")
        (self.path / "core").write_text("10510\n10144\n10320\n")
        UI_ORDER.order(self.path / "ui.map", self.path / "order.ld", self.path / "start", self.path / "core")
        self.assertEqual(
            re.findall(r"\*\((\S+)\)", (self.path / "order.ld").read_text()),
            [".text._RNvCs1_3app4main", ".text._RNvCs1_3app5never", ".text._start_c"],
        )

    def test_check_fails_when_most_sections_are_gone(self):
        (self.path / "order.ld").write_text(
            ".text : {\n  *(.text._start_c)\n" + "".join("  *(.text.gone%d)\n" % i for i in range(9)) + "}\n"
        )
        self.assertFalse(UI_ORDER.check(self.path / "ui.map", self.path / "order.ld"))

    def test_committed_order_is_a_text_ordering_fragment(self):
        text = (ROOT / "ui-link-order.ld").read_text()
        body = [line for line in text.splitlines() if line and not line.startswith("/*")]
        self.assertEqual(body[0], ".text : {")
        self.assertEqual(body[-1], "}")
        entries = body[1:-1]
        self.assertGreater(len(entries), 1000)
        self.assertTrue(all(re.fullmatch(r"  \*\(\.text\.[A-Za-z0-9_.$]+\)", e) for e in entries))
        self.assertEqual(len(entries), len(set(entries)))
        # The process entry comes first: the start-up runs from there.
        self.assertEqual(entries[0], "  *(.text._start_c)")


if __name__ == "__main__":
    unittest.main()
