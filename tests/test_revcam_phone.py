# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2027 Yoni Gozman
"""The phone's picture (VIDEO2) never stays up over the reverse camera, whenever the phone
connects: the camera driver's own display functions, compiled here with a made-up display."""
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

SOURCE = Path(__file__).resolve().parents[1] / "kernel-boot/k612/src/revcam/ark-revcam.c"
STUBS = r"""
#include <assert.h>
#include <stdbool.h>
#include <stdio.h>
typedef unsigned int u32;
typedef u32 dma_addr_t;
#define BIT(n) (1u << (n))
enum { LCDC_CONTROL, LCDC_PRIO0, LCDC_PRIO1, REGS };
enum { VIN_HIDE_WINDOW, VIN_SHOW_WINDOW, VIN_SET_WINDOW_ADDR };
struct ark_disp_addr { u32 yaddr; };
struct revcam {
	u32 *lcdc; void *dev; u32 crop_off, prio0_saved, prio1_saved;
	bool lcd_ok, no_video, busy, showing, prio_set, v2_hidden;
	unsigned long last_shown, n_shows, n_hides, n_v2_rehide, n_v2_left;
	int width, height, pic_w, pic_h, pic_x, pic_y;
};
static int layer = 3;
static bool prio = true, hide_video2 = true, held;
static unsigned long jiffies;
static u32 regs[REGS];
static u32 rd(u32 *base, int r) { return base[r]; }
static void wr(u32 *base, int r, u32 v) { base[r] = v; }
#define dev_info(d, ...) ((void)(d), (void)printf(__VA_ARGS__))
#define dev_warn dev_info
static void ark168vin_set_display(int l, int cmd, void *arg)
{
	u32 bit = l == 3 ? BIT(5) : BIT(6);
	(void)arg;
	if (cmd == VIN_SHOW_WINDOW) regs[LCDC_CONTROL] |= bit;
	if (cmd == VIN_HIDE_WINDOW) regs[LCDC_CONTROL] &= ~bit;
}
static bool ark1668_lcdfb_video_held(int l) { return l == 4 && held; }
static void layer_setup(struct revcam *rc) { (void)rc; }
"""
MAIN = r"""
#define PHONE (!!(regs[LCDC_CONTROL] & CTL_VIDEO2))
#define CAMERA (!!(regs[LCDC_CONTROL] & CTL_VIDEO1))
static void phone(bool on)
{
	held = on;
	ark168vin_set_display(4, on ? VIN_SHOW_WINDOW : VIN_HIDE_WINDOW, NULL);
}
int main(void)
{
	struct revcam rc = { .lcdc = regs, .lcd_ok = true };

	regs[LCDC_PRIO0] = 0x03000204;
	regs[LCDC_PRIO1] = 0x00033001;
	/* connects during reverse, and again */
	layer_show(&rc, 0);
	assert(CAMERA && !PHONE);
	phone(true);
	layer_show(&rc, 0);
	assert(CAMERA && !PHONE);
	phone(true);
	layer_show(&rc, 0);
	assert(!PHONE);
	/* the camera's signal is lost and comes back, the phone meanwhile too */
	layer_hide(&rc, "test");
	phone(true);
	layer_show(&rc, 0);
	assert(CAMERA && !PHONE);
	display_restore(&rc, "test");
	assert(!CAMERA && PHONE);
	assert(regs[LCDC_PRIO0] == 0x03000204 && regs[LCDC_PRIO1] == 0x00033001);
	/* there before reverse, gone at its end */
	layer_show(&rc, 0);
	assert(CAMERA && !PHONE);
	phone(false);
	display_restore(&rc, "test");
	assert(!CAMERA && !PHONE);
	/* connects and goes during one reverse */
	layer_show(&rc, 0);
	phone(true);
	layer_show(&rc, 0);
	phone(false);
	layer_show(&rc, 0);
	display_restore(&rc, "test");
	assert(!PHONE);
	return 0;
}
"""


@unittest.skipUnless(shutil.which("cc"), "no C compiler")
class Phone(unittest.TestCase):
    def test_the_phone_is_never_over_the_camera(self):
        text = SOURCE.read_text()
        code = text[text.index("#define CTL_VIDEO1"):text.index("/* ---- capture ------")]
        with tempfile.TemporaryDirectory() as tmp:
            c, exe = Path(tmp, "t.c"), Path(tmp, "t")
            c.write_text(STUBS + code + MAIN)
            subprocess.run(["cc", "-o", exe, c], check=True)
            run = subprocess.run([exe], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)


if __name__ == "__main__":
    unittest.main()
