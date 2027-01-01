// SPDX-License-Identifier: GPL-2.0
// Copyright (C) 2026 Yoni Gozman
/*
 * P2000 (ARK1668) reverse camera for Linux 6.12: RN6752 video decoder on a
 * bit-banged I2C bus, the SoC's ITU-656 input, its hardware deinterlacer and an
 * LCD video layer, switched by the reverse input (GPIO 5, active low).
 *
 * The same data path as the stock 3.4 kernel (dvr_enter_carback and friends,
 * research/reverse-camera.md): the ITU-656 block writes fields into RAM by
 * DMA, the deinterlacer builds frames from three fields by DMA, the LCD
 * controller scans the frame out of RAM and scales it. The CPU only handles
 * one interrupt per field and one per frame; no pixel is copied. Userspace is
 * not involved: the camera picture appears even if the UI is dead.
 *
 * Differences to stock: the picture goes to VIDEO1 (layer 3) instead of VIDEO2, so CarPlay's
 * decoder can keep writing VIDEO2 meanwhile; only every
 * second field is deinterlaced (30 frames/s for NTSC); the reverse input is
 * polled (our GPIO driver has no interrupts); the RN6752 tables are stock's
 * bytes (rn6752-tables.h, generated from the vendor kernel).
 *
 * mode=0 (default) PROBE, read only: reads the decoder's ID and status over
 *        I2C and the SoC's registers, reports them in the kernel log and in
 *        the "status" sysfs file. Writes nothing to the decoder, the video
 *        input, the deinterlacer or the display.
 * mode=1 CAPTURE: configures the decoder; on reverse (or "force") captures
 *        capture_frames frames into RAM, stops and keeps the last field and
 *        frame for the "field" and "frame" sysfs files. No display change.
 * mode=2 DISPLAY: on reverse shows the camera on VIDEO1 until reverse ends,
 *        in the camera area of the UI's reverse view (out_*), with VIDEO1
 *        moved under the UI's layer (prio=1) so the UI's guide lines and
 *        sensors stay on top, and VIDEO2 (CarPlay) hidden until reverse ends (hide_video2).
 *        Never a frozen frame: the picture is hidden while the decoder
 *        reports no video (status bit 4, polled every status_ms) and when no
 *        new frame came for frame_timeout_ms; it shows again with fresh
 *        frames. Leaving reverse, a failed set-up or unloading puts the
 *        layer order and VIDEO2 back. "showing" in sysfs reads 1 while the
 *        picture is up; the UI makes its camera area see-through only then
 *        (research/revcam-build-20261222.md).
 *
 * Without a device-tree node (board=1, the default) the module creates its
 * own devices for hand loading: i2c-gpio bus 1 on gpio0 lines 3 (SDA) and 2
 * (SCL) as stock's i2c-gpio.1, and the camera device with the stock
 * addresses and VIC lines. i2c-algo-bit.ko and i2c-gpio.ko must be loaded
 * first.
 */

#include <linux/delay.h>
#include <linux/dma-mapping.h>
#include <linux/gpio/consumer.h>
#include <linux/gpio/machine.h>
#include <linux/i2c.h>
#include <linux/interrupt.h>
#include <linux/io.h>
#include <linux/irqdomain.h>
#include <linux/module.h>
#include <linux/mutex.h>
#include <linux/of.h>
#include <linux/of_address.h>
#include <linux/of_irq.h>
#include <linux/platform_data/i2c-gpio.h>
#include <linux/platform_device.h>
#include <linux/slab.h>
#include <linux/spinlock.h>
#include <linux/sysfs.h>
#include <linux/timer.h>
#include <linux/workqueue.h>

#include "car.h"	/* the car's panel and camera area (cars/make-car-header.sh) */
#include "rn6752-tables.h"

/* ---- parameters ------------------------------------------------------- */

static int mode;
module_param(mode, int, 0444);
MODULE_PARM_DESC(mode, "0 probe (read only, default), 1 capture to RAM, 2 display on reverse");

static bool board = true;
module_param(board, bool, 0444);
MODULE_PARM_DESC(board, "without a DT node, create the I2C bus and camera device (default 1)");

static char *cam_mode = "ntsc";
module_param(cam_mode, charp, 0444);
MODULE_PARM_DESC(cam_mode, "decoder start format: ntsc (unit's camera), pal, 720p25, 720p30");

static bool hard_reset = true;
module_param(hard_reset, bool, 0444);
MODULE_PARM_DESC(hard_reset, "reset the decoder with GPIO 0 like stock (else soft reset, reg 0x80)");

static bool ahd = true;
module_param(ahd, bool, 0444);
MODULE_PARM_DESC(ahd, "size the buffers for 720p cameras (default 1: 7.4 MiB of frames instead of 3.3 MiB)");

static int input = 1;
module_param(input, int, 0444);
MODULE_PARM_DESC(input, "decoder video input, register 0xD3: 1 (default, what stock reads while reversing) or 0");

static bool detect = true;
module_param(detect, bool, 0444);
MODULE_PARM_DESC(detect, "follow the format the decoder sees (default 1); 0 stays with cam_mode, 720p only between 25 and 30 pictures/s");

static bool pal_progressive = true;
module_param(pal_progressive, bool, 0444);
MODULE_PARM_DESC(pal_progressive, "PAL decoder output is progressive (P305 project RN6752V1_CVBS_PAL_PROGRESSIVE)");

static int capture_frames = 30;
module_param(capture_frames, int, 0444);
MODULE_PARM_DESC(capture_frames, "mode 1: frames to capture before stopping");

static int discard_frames = 4;
module_param(discard_frames, int, 0444);
MODULE_PARM_DESC(discard_frames, "frames dropped after a (re)start before the layer is shown");

static int poll_ms = 20;
module_param(poll_ms, int, 0444);
MODULE_PARM_DESC(poll_ms, "reverse input poll period; a change must hold for two polls");

static int layer = 3;
module_param(layer, int, 0444);
MODULE_PARM_DESC(layer, "LCD layer: 3 VIDEO1 (default), 4 VIDEO2 (stock's, CarPlay's: refused while CarPlay shows on it)");

static int prio = 1;
module_param(prio, int, 0444);
MODULE_PARM_DESC(prio, "layer 3 only: 1 (default) the UI's layer goes over VIDEO1 while the picture shows "
		 "(camera under the UI's guide lines and sensors), 0 the firmware's order (VIDEO1 above the UI, inferred)");

static bool hide_video2 = true;
module_param(hide_video2, bool, 0444);
MODULE_PARM_DESC(hide_video2, "layer 3 only: from the first picture until reverse ends, VIDEO2 (CarPlay) is hidden, "
		 "so nothing of the phone can show in the camera area (default 1)");

/*
 * A deinterlace is done before the next is due, 33 or 40 ms later (none was ever
 * skipped on the unit). One whose interrupt has not come after this long is given
 * up, before frame_timeout_ms hides the picture.
 */
#define DEIN_LOST_MS	100
static int frame_timeout_ms = 250;
module_param(frame_timeout_ms, int, 0444);
MODULE_PARM_DESC(frame_timeout_ms, "mode 2: no new frame for this long hides the picture (never a frozen frame; default 250)");

static int status_ms = 200;
module_param(status_ms, int, 0444);
MODULE_PARM_DESC(status_ms, "decoder status poll while capturing; status bit 4 (no video) hides the picture (default 200, 0 off)");

/* The camera area of the UI's reverse view (ui/reverse.slint; CIC: 1280 - 432 px sensor panel). */
static int out_x = CAR_CAMERA_X, out_y = CAR_CAMERA_Y, out_w = CAR_CAMERA_W, out_h = CAR_CAMERA_H;
static int fit;
module_param(fit, int, 0444);
MODULE_PARM_DESC(fit, "the picture in its area: 0 (default) stretched to it, 1 its own shape with black beside it, 2 its own shape, cut at the top and bottom to fill it");
static int sharpness;
module_param(sharpness, int, 0444);
MODULE_PARM_DESC(sharpness, "the decoder's sharpening in percent, 0 to 100: 0 (default) as in its table");
module_param(out_x, int, 0444);
module_param(out_y, int, 0444);
module_param(out_w, int, 0444);
module_param(out_h, int, 0444);
MODULE_PARM_DESC(out_w, "picture width on the panel (default " __stringify(CAR_CAMERA_W) ": the camera area of the UI's reverse view; " __stringify(CAR_PANEL_W) " full screen as stock)");

/* ---- hardware ---------------------------------------------------------- */

/* Stock addresses (P305 project ark1668.dtsi itu656in node; stock 3.4 static maps). */
#define ITU656_PHYS		0xe0800000
#define DEINT_PHYS		0xe0d00000
#define SYS_PHYS		0xe4900000
#define GPIO0_PHYS		0xe4600000
#define LCDC_PHYS		0xe0500000
#define VICL_PHYS		0xe0c00000
#define VICL_ITU656		12
#define VICL_DEINT		31
#define GPIO0_LABEL		"e4600000.gpio"
#define DEC_I2C_BUS		1
#define DEC_ADDR		0x2c

/* ITU-656 input (ark1668_itu656_regs.h) */
#define ITU_MODULE_EN		0x000	/* bit2: 1 = no write-back to RAM */
#define ITU_IMR			0x124
#define ITU_ICR			0x128
#define ITU_ISR			0x12c
#define ITU_LINES		0x8f4	/* measured lines per field */
#define ITU_PIXELS		0x8f8	/* measured samples per line */
#define ITU_DELTA		0x8fc
#define ITU_INPUT_SEL		0x900
#define ITU_ENABLE		0x930
#define ITU_SIZE		0x938
#define ITU_DEST1		0x950
#define ITU_DEST2		0x954
#define ITU_OUT_NUM		0x958
#define ITU_OUT_LINES		0x95c

#define ITU_INT_EVEN		BIT(8)
#define ITU_INT_TOTAL_LINE	BIT(6)
#define ITU_INT_ACTIVE_PIX	BIT(5)
#define ITU_INT_FIELD		BIT(0)
/* WRITE_MEMORY_TWO_FIELD | CBCR_YUYV | H_FILTER_COEF_AUTO |
 * YCBCR444_422_FILTER_ENABLE | CB_FIRST, global enable off (stock reg_init) */
#define ITU_ENABLE_CFG		(BIT(13) | BIT(11) | BIT(3) | BIT(1))

/* deinterlacer */
#define DI_START		0x00
#define DI_CTRL0		0x04
#define DI_CTRL1		0x08
#define DI_CTRL2		0x0c
#define DI_CTRL3		0x10
#define DI_FILM			0x14
#define DI_SADDR0		0x18
#define DI_SADDR1		0x1c
#define DI_SADDR2		0x20
#define DI_DADDRY		0x24
#define DI_DADDRU		0x28
#define DI_DADDRV		0x2c
#define DI_INT_MASK		0x48
#define DI_RAW_INT		0x4c
#define DI_INT_CLEAR		0x50
#define DI_SWITCHMODE		0x58

/* system controller */
#define SYS_AHB_CLK_EN		0x44	/* bit 10 */
#define SYS_AXI_CLK_EN		0x4c	/* bit 2 */
#define SYS_PER_CLK_EN		0x50	/* bit 12 */
#define SYS_DEV_CLK_CFG1	0x64	/* bit 0 set by stock's ark_itu656_enable */
#define SYS_SOFT_RSTNA		0x74	/* bit 9: ITU-656, 1 = running */
#define SYS_PAD_CTRL00		0x1c0
#define SYS_PAD_CTRL07		0x1dc
#define SYS_PAD_CTRL09		0x1e4
#define SYS_PAD_CTRL0A		0x1e8	/* [7:4] = 5: ITU channel 1 */
#define SYS_PAD_CTRL0B		0x1ec	/* [24:16] = 0x1ff: ITU channel 1 data pads */
#define SYS_PAD_CTRL0C		0x1f0

/* LCD controller, read only here (the LCD driver owns it) */
#define LCDC_CONTROL		0x04	/* bit5 VIDEO1, bit6 VIDEO2 enable */
#define LCDC_TIMING1		0x0c
#define LCDC_TIMING2		0x10
#define LCDC_PRIO0		0x60
#define LCDC_PRIO1		0x64

/* RN6752 */
#define RN_STATUS		0x00
#define RN_SHARPNESS		0x05	/* [6:0]; bit 7 is another switch (enh_LFS in the SDK) */
#define RN_RESET		0x80
#define RN_CHANNEL		0xd3
#define RN_ID_HI		0xfe
#define RN_ID_LO		0xfd

enum { DEC_UNKNOWN, DEC_RN6752, DEC_RN6752M, DEC_RN6752V1 };
enum { FMT_NONE, FMT_PAL, FMT_NTSC, FMT_720P25, FMT_720P30, FMT_1080P25, FMT_1080P30 };
static const char *const fmt_name[] = { "none", "CVBS PAL", "CVBS NTSC", "720P25", "720P30",
					"1080P25", "1080P30" };
static const char *const dec_name[] = { "unknown", "RN6752", "RN6752M", "RN6752V1" };

/* LCD driver exports (ark1668_lcdc_funcs.c, built in with FB_ARK1668LCD). */
struct ark_disp_addr {
	unsigned int yaddr;
	unsigned int cbaddr;
	unsigned int craddr;
	unsigned int wait_vsync;
};
int ark168vin_set_display(int layer, unsigned int cmd, void *arg);
int ark168vin_set_scal(int layer, int src_w, int src_h, int out_w, int out_h);
/* -1 while the LCD driver has not started (its register base is still NULL) */
int ark_disp_set_layer_en(int layer_id, int enable);
/* k612 patch 0021: a video layer's owner still has a picture (dmabuf) on it */
bool ark1668_lcdfb_video_held(int layer);
#define VIN_SHOW_WINDOW		_IO('O', 55)
#define VIN_HIDE_WINDOW		_IO('O', 56)
#define VIN_SET_WINDOW_POS	_IO('O', 57)
#define VIN_SET_SOURCE_SIZE	_IO('O', 58)
#define VIN_SET_WINDOW_FORMAT	_IO('O', 59)
#define VIN_SET_WINDOW_ADDR	_IO('O', 60)
#define VIN_SET_LAYER_SIZE	_IO('O', 62)
#define ARK_LCDC_FORMAT_VYUY	2	/* stock ark_itu656_display_init: VYUY, orders 0 */

#define NFIELDS			4
#define NFRAMES			4
#define FIELD_BYTES		(720 * 288 * 2)

struct revcam {
	struct device *dev;
	void __iomem *itu, *dein, *sys, *gpio0, *lcdc;
	int irq_itu, irq_dein;
	struct i2c_adapter *adap;
	struct i2c_client *dec;
	struct gpio_desc *reverse, *dec_reset;

	void *buf;
	dma_addr_t buf_dma;
	size_t buf_size, frame_size;	/* frame_size: one frame buffer */
	u32 crop_off;			/* display start offset into a frame */
	int pic_x, pic_y, pic_w, pic_h;	/* the whole picture on the panel (fit 2: beyond the area) */
	dma_addr_t field[NFIELDS], frame[NFRAMES];

	spinlock_t lock;		/* IRQ state below */
	struct mutex mlock;		/* start/stop, decoder */
	bool running, measured, interlaced, pal, showing, dein_busy, done;
	int cur_field, wr_frame, last_frame, last_field, discard, captured;
	u32 lines, pixels, width, height;
	u32 sys_cfg1_saved;
	unsigned long dein_start;	/* jiffies, while dein_busy */
	unsigned long n_fields, n_frames, n_dein_err, n_dein_skip, n_restart;
	struct timer_list measure_timer;

	struct timer_list poll_timer;
	int rev_state, rev_last;
	bool force;
	struct workqueue_struct *wq;
	struct work_struct switch_work, init_work, detect_work, sharp_work;

	int dec_id, dec_fmt;
	u8 sharp_table;			/* RN_SHARPNESS as the format's table has it */
	char report[1536];

	/* mode 2: what the display may do and what was changed (rc->lock) */
	bool lcd_ok;			/* the LCD driver answered at capture start */
	bool no_video;			/* decoder status bit 4 at the last poll */
	bool busy;			/* layer 4 refused: CarPlay shows on VIDEO2 */
	bool v2_hidden;			/* VIDEO2 hidden by us until reverse ends */
	bool prio_set;			/* layer order (LCDC 0x60, 0x64) set by us; the saved values restore it */
	u32 prio0_saved, prio1_saved;
	unsigned long last_shown;	/* jiffies of the last frame put on the layer */
	unsigned long started;		/* jiffies of the last capture start */
	unsigned long n_shows, n_hides, n_lost_timeout, n_lost_decoder, n_v2_rehide, n_v2_left;
	struct timer_list watch_timer;	/* frozen-frame watchdog */
	struct delayed_work status_work;/* decoder status poll */
	int dec_status;			/* last status register value, -errno */
	unsigned long n_status_err;
};

/* ---- register helpers --------------------------------------------------- */

static inline u32 rd(void __iomem *b, u32 o) { return readl(b + o); }
static inline void wr(void __iomem *b, u32 o, u32 v) { writel(v, b + o); }
static DEFINE_SPINLOCK(sys_lock);	/* read-modify-write of shared system registers */

static void sys_rmw(struct revcam *rc, u32 off, u32 mask, u32 val)
{
	unsigned long f;

	spin_lock_irqsave(&sys_lock, f);
	wr(rc->sys, off, (rd(rc->sys, off) & ~mask) | (val & mask));
	spin_unlock_irqrestore(&sys_lock, f);
}

/* ---- RN6752 --------------------------------------------------------------- */

static int dec_read(struct revcam *rc, u8 reg)
{
	int i, ret = -EIO;

	for (i = 0; i < 5; i++) {	/* stock retries 5 times */
		ret = i2c_smbus_read_byte_data(rc->dec, reg);
		if (ret >= 0)
			break;
	}
	return ret;
}

static int dec_write(struct revcam *rc, u8 reg, u8 val)
{
	int i, ret = -EIO;

	for (i = 0; i < 5; i++) {
		ret = i2c_smbus_write_byte_data(rc->dec, reg, val);
		if (!ret)
			break;
	}
	return ret;
}

static void dec_write_table(struct revcam *rc, const u8 *t, size_t len)
{
	size_t i;

	for (i = 0; i + 1 < len; i += 2)
		dec_write(rc, t[i], t[i + 1]);
}

/* The sharpening over the table's. The tables end on register page 0. Called with rc->mlock held. */
static void dec_sharpen(struct revcam *rc)
{
	int pct = READ_ONCE(sharpness);
	u8 v = rc->sharp_table;

	if (pct > 0)
		v = (v & 0x80) | DIV_ROUND_CLOSEST(pct * 0x7f, 100);
	if (dec_write(rc, RN_SHARPNESS, v))
		dev_warn(rc->dev, "decoder: sharpness not written\n");
}

static int dec_identify(struct revcam *rc)
{
	int hi = dec_read(rc, RN_ID_HI), lo = dec_read(rc, RN_ID_LO);

	if (hi < 0 || lo < 0)
		return hi < 0 ? hi : lo;
	switch (hi << 8 | lo) {	/* stock rn6752_check_id 0x8030e050 */
	case 0x0401: return DEC_RN6752;
	case 0x0501: return DEC_RN6752M;
	case 0x2601: return DEC_RN6752V1;
	default:     return DEC_UNKNOWN;
	}
}

/* stock rn6752m_pre_init (0x8030dbc0), also used for the V1 */
static void dec_pre_init(struct revcam *rc)
{
	int i, b5 = 0, b6 = 0;

	dec_write(rc, 0xe1, 0x80);
	dec_write(rc, 0xfa, 0x81);
	for (i = 1; i <= 6; i++) {
		int v = dec_read(rc, 0xfb);

		if (i == 5)
			b5 = v;
		if (i == 6)
			b6 = v;
	}
	dec_write(rc, 0xef, 0xaa);
	if (!b5 && !b6) {
		dec_write(rc, 0xe7, 0xff);
		dec_write(rc, 0xff, 0x09);
		dec_write(rc, 0x03, 0x0c);
		dec_write(rc, 0xff, 0x0b);
		dec_write(rc, 0x03, 0x0c);
		return;
	}
	if ((b6 == 0x34 && b5 == 0xa9) || (b6 == 0x2c && b5 == 0xa8))
		dec_write(rc, 0xe7, 0xff);
	dec_write(rc, 0xfc, 0x60);
	dec_write(rc, 0xff, 0x09);
	dec_write(rc, 0x03, 0x18);
	dec_write(rc, 0xff, 0x0b);
	dec_write(rc, 0x03, 0x18);
}

/* stock rn6752_init_reg_cfg: the table per chip and format */
static int dec_set_format(struct revcam *rc, int fmt)
{
	const u8 *t = NULL;
	size_t n = 0, i;

#define T(x) do { t = x; n = sizeof(x); } while (0)
	switch (rc->dec_id) {
	case DEC_RN6752:
		if (fmt == FMT_PAL) T(stock_rn6752_itu656_cvbs_pal);
		else if (fmt == FMT_NTSC) T(stock_rn6752_itu656_cvbs_ntsc);
		else if (fmt == FMT_720P25) T(stock_rn6752_itu656_720p_pal);
		else if (fmt == FMT_720P30) T(stock_rn6752_itu656_720p_ntsc);
		break;
	case DEC_RN6752M:
		if (fmt == FMT_PAL) T(stock_rn6752m_itu656_cvbs_pal);
		else if (fmt == FMT_NTSC) T(stock_rn6752m_itu656_cvbs_ntsc);
		else if (fmt == FMT_720P25) T(stock_rn6752m_itu656_720p_25fps);
		else if (fmt == FMT_720P30) T(stock_rn6752m_itu656_720p_30fps);
		break;
	case DEC_RN6752V1:
		if (fmt == FMT_PAL) T(stock_rn6752v1_itu656_cvbs_pal);
		else if (fmt == FMT_NTSC) T(stock_rn6752v1_itu656_cvbs_ntsc);
		else if (fmt == FMT_720P25) T(stock_rn6752v1_itu656_720p_25fps);
		else if (fmt == FMT_720P30) T(stock_rn6752m_itu656_720p_30fps);
		break;
	}
#undef T
	if (!t)
		return -EINVAL;
	if (rc->dec_id != DEC_RN6752)
		dec_pre_init(rc);
	dec_write_table(rc, t, n);
	rc->sharp_table = 0;
	for (i = 0; i + 1 < n; i += 2)
		if (t[i] == RN_SHARPNESS)
			rc->sharp_table = t[i + 1];
	if (sharpness > 0)
		dec_sharpen(rc);
	rc->dec_fmt = fmt;
	dev_info(rc->dev, "decoder set to %s (%zu writes)\n", fmt_name[fmt], n / 2);
	return 0;
}

static void video_state(struct revcam *rc, int st, bool quiet);

/*
 * Format of the signal the decoder sees, or FMT_NONE. Stock
 * rn6752v1_input_signal_check (0x8030deec): status bit 4 low on five reads
 * 50 ms apart, then the format from bits 7..4, 0. Writes 0x49 and 0x19 first.
 */
static int dec_detect(struct revcam *rc)
{
	int i, st = 0;

	dec_write(rc, 0x49, 0x81);
	dec_write(rc, 0x19, 0x0a);
	for (i = 0; i < 5; i++) {
		st = dec_read(rc, RN_STATUS);
		if (st < 0 || (st & 0x10))
			return FMT_NONE;
		/* status_work cannot tell meanwhile: our caller holds rc->mlock */
		video_state(rc, st, false);
		if (i < 4)
			msleep(50);
	}
	switch (st & 0xf1) {
	case 0x00: case 0x80: return FMT_PAL;
	case 0x01: case 0x81: return FMT_NTSC;
	case 0x20: case 0xa0: return FMT_720P25;
	case 0x21: case 0xa1: return FMT_720P30;
	case 0x40: case 0xc0: return FMT_1080P25;
	case 0x41: case 0xc1: return FMT_1080P30;
	}
	return FMT_NONE;
}

static bool fmt_interlaced(int fmt)
{
	/* NTSC is interlaced; the P305 project's tree marks the V1's PAL table progressive "only for msn" */
	return fmt == FMT_NTSC || (fmt == FMT_PAL && !pal_progressive);
}

/* ---- LCD layer ------------------------------------------------------------ */

/*
 * Sizes the picture for "fit". Analogue cameras are 4:3, 720p ones 16:9,
 * whatever their sample counts. Only rows can be cut: the layer takes its line
 * length from the source width, so an area narrower than the picture's shape
 * (848x480 for 16:9, by 5 pixels) is stretched instead. Runs under rc->lock.
 */
static void layer_setup(struct revcam *rc)
{
	u32 sw = rc->width, sh = rc->height, crop = 0;
	int n = rc->interlaced ? 4 : 16, d = rc->interlaced ? 3 : 9;
	int x = out_x, y = out_y, w = out_w, h = out_h;
	u32 v;

	/* stock crops 2 lines at the top and 4 at the bottom of a deinterlaced frame */
	if (rc->interlaced) {
		crop = 2;
		sh -= 6;
	}
	if (fit == 1) {
		if (w * d > h * n)
			w = (h * n / d) & ~1;
		else
			h = (w * d / n) & ~1;
		x += (out_w - w) / 2;
		y += (out_h - h) / 2;
	}
	rc->pic_x = x;
	rc->pic_y = y;
	rc->pic_w = w;
	rc->pic_h = h;
	if (fit == 2 && w * d > h * n) {
		u32 rows = (sh * h / (w * d / n)) & ~1;

		rc->pic_h = w * d / n;
		rc->pic_y = y - (rc->pic_h - h) / 2;
		crop += (sh - rows) / 2;
		sh = rows;
	}
	v = sw | sh << 16;
	ark168vin_set_display(layer, VIN_SET_SOURCE_SIZE, &v);
	v = x | y << 16;
	ark168vin_set_display(layer, VIN_SET_WINDOW_POS, &v);
	v = w | h << 16;
	ark168vin_set_display(layer, VIN_SET_LAYER_SIZE, &v);
	ark168vin_set_scal(layer, sw, sh, w, h);
	v = ARK_LCDC_FORMAT_VYUY;
	ark168vin_set_display(layer, VIN_SET_WINDOW_FORMAT, &v);
	rc->crop_off = crop * sw * 2;
}

#define CTL_VIDEO1		BIT(5)
#define CTL_VIDEO2		BIT(6)
#define PRIO0_MASK		0x07070707	/* LCDC 0x60: VIDEO1 [2:0], OSD1 [10:8], OSD2 [18:16], OSD3 [26:24] */
#define PRIO1_MASK		0x7		/* LCDC 0x64: VIDEO2 [2:0]; the rest is blending, the LCD driver's */
#define PRIO0_CAMERA		0x04000301	/* VIDEO1 1, OSD1 3, OSD2 0, OSD3 4 */
#define PRIO1_CAMERA		0x2		/* VIDEO2 2 */

static void prio_write(struct revcam *rc, u32 p0, u32 p1)
{
	wr(rc->lcdc, LCDC_PRIO0, (rd(rc->lcdc, LCDC_PRIO0) & ~PRIO0_MASK) | (p0 & PRIO0_MASK));
	wr(rc->lcdc, LCDC_PRIO1, (rd(rc->lcdc, LCDC_PRIO1) & ~PRIO1_MASK) | (p1 & PRIO1_MASK));
}

/*
 * CarPlay's layer (VIDEO2) may be over everything in the camera's layer order, so it is
 * hidden before that order is set and looked at again with every camera frame: a phone
 * that connects during reverse shows its layer itself. Called with rc->lock held.
 */
static void phone_hide(struct revcam *rc)
{
	if (layer != 3 || !hide_video2 || !(rd(rc->lcdc, LCDC_CONTROL) & CTL_VIDEO2))
		return;
	ark168vin_set_display(4, VIN_HIDE_WINDOW, NULL);
	if (rc->v2_hidden) {
		rc->n_v2_rehide++;
		return;
	}
	rc->v2_hidden = true;
	dev_info(rc->dev, "VIDEO2 (CarPlay) hidden until reverse ends\n");
}

/*
 * Before the first picture of a reverse (layer 3 only): VIDEO1 under the UI's
 * layer (prio=1). VIDEO2 is hidden by then (phone_hide).
 *
 * The five fields of 0x60 and 0x64 are a permutation of 0..4. That each is its
 * layer's height is not so: this driver first only swapped VIDEO1 and OSD1 of
 * the firmware's 03000204/1, and on the car the camera covered the UI. The
 * fields may be places that hold layer numbers. The values here put the UI over
 * VIDEO1 in every such reading that fits what was seen on the car
 * (tests/test_revcam_layers.py). VIDEO2 may end up over the UI, but is hidden;
 * OSD2 and OSD3 are not up in reverse.
 * The LCD driver never writes these fields. Called with rc->lock held.
 */
static void display_take(struct revcam *rc)
{
	if (layer != 3)
		return;
	if (prio && !rc->prio_set) {
		rc->prio0_saved = rd(rc->lcdc, LCDC_PRIO0);
		rc->prio1_saved = rd(rc->lcdc, LCDC_PRIO1);
		prio_write(rc, PRIO0_CAMERA, PRIO1_CAMERA);
		rc->prio_set = true;
		dev_info(rc->dev, "layer order: VIDEO1 under the UI (0x60 %08x -> %08x, 0x64 %08x -> %08x)\n",
			 rc->prio0_saved, rd(rc->lcdc, LCDC_PRIO0), rc->prio1_saved, rd(rc->lcdc, LCDC_PRIO1));
	}
}

static void layer_show(struct revcam *rc, dma_addr_t a)
{
	struct ark_disp_addr addr = { .yaddr = a + rc->crop_off };
	u32 bit = layer == 3 ? CTL_VIDEO1 : CTL_VIDEO2;

	/* never without the LCD driver, without video, or over CarPlay's picture */
	if (!rc->lcd_ok || rc->no_video || rc->busy)
		return;
	if (!rc->showing) {
		if (layer == 4 && (rd(rc->lcdc, LCDC_CONTROL) & CTL_VIDEO2)) {
			rc->busy = true;
			dev_warn(rc->dev, "layer 4 (VIDEO2) is in use (CarPlay?): no picture this reverse\n");
			return;
		}
		layer_setup(rc);
	}
	phone_hide(rc);
	if (!rc->showing)
		display_take(rc);
	ark168vin_set_display(layer, VIN_SET_WINDOW_ADDR, &addr);
	rc->last_shown = jiffies;
	/*
	 * The LCD driver changes LCDC_CONTROL with unlocked read-modify-writes
	 * (CarPlay's layer show/hide); one racing with ours could drop our
	 * enable bit, so it is checked again with every frame.
	 */
	if (!rc->showing || !(rd(rc->lcdc, LCDC_CONTROL) & bit)) {
		ark168vin_set_display(layer, VIN_SHOW_WINDOW, NULL);
		dev_info(rc->dev, "picture %s on layer %d (%ux%u to %dx%d at %d,%d)\n",
			 rc->showing ? "re-enabled" : "shown", layer, rc->width, rc->height,
			 rc->pic_w, rc->pic_h, rc->pic_x, rc->pic_y);
		if (!rc->showing)
			rc->n_shows++;
		rc->showing = true;
	}
}

/* Hides the picture and puts the layer order back. Called with rc->lock held. */
static void layer_hide(struct revcam *rc, const char *why)
{
	if (rc->showing) {
		ark168vin_set_display(layer, VIN_HIDE_WINDOW, NULL);
		rc->showing = false;
		rc->n_hides++;
		dev_info(rc->dev, "picture hidden (%s)\n", why);
	}
	if (rc->prio_set) {
		prio_write(rc, rc->prio0_saved, rc->prio1_saved);
		rc->prio_set = false;
		dev_info(rc->dev, "layer order restored (0x60 %08x, 0x64 %08x)\n",
			 rd(rc->lcdc, LCDC_PRIO0), rd(rc->lcdc, LCDC_PRIO1));
	}
}

/* Reverse ends (or the module goes): everything as it was. rc->lock held. */
static void display_restore(struct revcam *rc, const char *why)
{
	layer_hide(rc, why);
	if (rc->v2_hidden) {
		/*
		 * Only if CarPlay still has a picture there: a session that ended
		 * during reverse gave the layer up and its last buffer was released
		 * (patch 0010); the next session shows the layer itself.
		 */
		if (ark1668_lcdfb_video_held(4)) {
			ark168vin_set_display(4, VIN_SHOW_WINDOW, NULL);
			dev_info(rc->dev, "VIDEO2 (CarPlay) shown again\n");
		} else {
			rc->n_v2_left++;
			dev_info(rc->dev, "VIDEO2 left hidden: CarPlay gave its layer up during reverse\n");
		}
		rc->v2_hidden = false;
	}
	rc->busy = false;
}

/* ---- capture ---------------------------------------------------------------- */

static void dein_reset(struct revcam *rc)
{
	wr(rc->dein, DI_CTRL0, 1);
	ndelay(100);
	wr(rc->dein, DI_CTRL0, 0);
}

/* stock deinterlace_process for 720H, YUV422 in and out */
static void dein_run(struct revcam *rc, int odd_even, dma_addr_t s0, dma_addr_t s1,
		     dma_addr_t s2, dma_addr_t dst)
{
	u32 ppl = 90 * 2, lines = rc->pal ? 288 : 240, pn = rc->pal ? 0 : 1;
	u32 vary = rc->pal ? 0x800 : 0x8;
	u32 v = BIT(31) | ppl << 20 | lines << 11 | 1 << 2 | odd_even << 1;

	wr(rc->dein, DI_CTRL0, v);
	wr(rc->dein, DI_CTRL0, v);
	wr(rc->dein, DI_CTRL1, 0x8 << 24 | vary << 8 | 0x8);
	wr(rc->dein, DI_CTRL2, 0x300a4230);
	wr(rc->dein, DI_CTRL3, 0x07 << 16 | 1 << 15 | pn << 13 | BIT(11) | BIT(10) | BIT(9) |
	   BIT(3) | BIT(1));
	wr(rc->dein, DI_FILM, 0);
	wr(rc->dein, DI_SADDR0, s0);
	wr(rc->dein, DI_SADDR1, s1);
	wr(rc->dein, DI_SADDR2, s2);
	wr(rc->dein, DI_DADDRY, dst);
	wr(rc->dein, DI_DADDRU, 0);
	wr(rc->dein, DI_DADDRV, 0);
	wr(rc->dein, DI_SWITCHMODE, 0);
	wr(rc->dein, DI_INT_CLEAR, 3);
	wr(rc->dein, DI_START, 1);
}

static void frame_done(struct revcam *rc, int idx)
{
	rc->last_frame = idx;
	rc->n_frames++;
	if (rc->discard > 0) {
		rc->discard--;
		return;
	}
	if (mode == 2) {
		layer_show(rc, rc->frame[idx]);
	} else if (mode == 1 && ++rc->captured >= capture_frames && !rc->done) {
		rc->done = true;
		wr(rc->itu, ITU_MODULE_EN, rd(rc->itu, ITU_MODULE_EN) | BIT(2));
		wr(rc->itu, ITU_IMR, 0);
		dev_info(rc->dev, "captured %d frames %ux%u, field %d and frame %d kept\n",
			 rc->captured, rc->width, rc->height, rc->last_field, idx);
	}
}

static irqreturn_t itu_irq(int irq, void *data)
{
	struct revcam *rc = data;
	u32 st = rd(rc->itu, ITU_ISR);
	u32 change = ITU_INT_TOTAL_LINE;
	int field, c;

	wr(rc->itu, ITU_ICR, 0xff);
	spin_lock(&rc->lock);
	if (!rc->running || rc->done)
		goto out;
	if (!rc->interlaced)
		change |= ITU_INT_ACTIVE_PIX;
	if (st & change) {
		/* the input format changed: stop writing and measure again */
		layer_hide(rc, "input format changed");
		wr(rc->itu, ITU_MODULE_EN, rd(rc->itu, ITU_MODULE_EN) | BIT(2));
		rc->measured = false;
		mod_timer(&rc->measure_timer, jiffies + msecs_to_jiffies(50));
	}
	if (!(st & ITU_INT_FIELD) || !rc->measured)
		goto out;
	rc->n_fields++;
	if (!rc->interlaced) {
		/* frame written into frame[wr_frame]; the next goes to the next slot */
		c = rc->wr_frame;
		rc->wr_frame = (c + 1) % NFRAMES;
		wr(rc->itu, ITU_DEST1, rc->frame[rc->wr_frame]);
		frame_done(rc, c);
		goto out;
	}
	/* stock: program the next field buffer, then deinterlace three fields */
	field = (st >> 8) & 1;
	if (rc->pal)
		field = !field;
	wr(rc->itu, ITU_DEST1, rc->field[rc->cur_field]);
	rc->last_field = (rc->cur_field + 3) % NFIELDS;
	rc->cur_field = (rc->cur_field + 1) % NFIELDS;
	c = rc->cur_field;
	if (field)		/* odd: only even fields make frames (30/s) */
		goto out;
	if (rc->dein_busy) {
		if (time_before(jiffies, rc->dein_start + msecs_to_jiffies(DEIN_LOST_MS))) {
			rc->n_dein_skip++;
			goto out;
		}
		/* else no frame would come until the next reverse */
		dein_reset(rc);
		rc->n_dein_err++;
		dev_warn_ratelimited(rc->dev, "deinterlacer gave no interrupt for %u ms: reset\n",
				     jiffies_to_msecs(jiffies - rc->dein_start));
	}
	rc->dein_busy = true;
	rc->dein_start = jiffies;
	dein_run(rc, 1, rc->field[c], rc->field[(c + 1) % NFIELDS], rc->field[(c + 2) % NFIELDS],
		 rc->frame[rc->wr_frame]);
out:
	spin_unlock(&rc->lock);
	return IRQ_HANDLED;
}

static irqreturn_t dein_irq(int irq, void *data)
{
	struct revcam *rc = data;
	u32 raw = rd(rc->dein, DI_RAW_INT);
	int c;

	if (!(raw & 3))
		return IRQ_NONE;
	wr(rc->dein, DI_INT_CLEAR, raw & 3);
	spin_lock(&rc->lock);
	rc->dein_busy = false;
	if (raw & 2) {
		dein_reset(rc);
		rc->n_dein_err++;
	} else if (rc->running && !rc->done) {
		c = rc->wr_frame;
		rc->wr_frame = (c + 1) % NFRAMES;
		frame_done(rc, c);
	}
	spin_unlock(&rc->lock);
	return IRQ_HANDLED;
}

/* stock dither_timeout_timer: measure the input, size the write-back, enable it */
static void measure(struct timer_list *t)
{
	struct revcam *rc = from_timer(rc, t, measure_timer);
	unsigned long f;
	u32 lines, pix;

	spin_lock_irqsave(&rc->lock, f);
	if (!rc->running || rc->done)
		goto out;
	lines = rd(rc->itu, ITU_LINES) & 0x7fe;
	pix = (rd(rc->itu, ITU_PIXELS) & 0xffe) >> 1;
	rc->lines = lines;
	rc->pixels = pix;
	if (lines < 200) {		/* no signal yet */
		mod_timer(&rc->measure_timer, jiffies + msecs_to_jiffies(100));
		goto out;
	}
	if (rc->interlaced) {
		rc->pal = lines >= 278 && lines < 298;
		lines = rc->pal ? 288 : 240;
		pix = 720;
	}
	if (pix * lines * 2 > (rc->interlaced ? FIELD_BYTES : rc->frame_size) || !pix) {
		dev_err_ratelimited(rc->dev, "input %ux%u does not fit the buffers\n", pix, lines);
		mod_timer(&rc->measure_timer, jiffies + msecs_to_jiffies(500));
		goto out;
	}
	wr(rc->itu, ITU_OUT_LINES, lines);
	wr(rc->itu, ITU_OUT_NUM, lines * pix);
	wr(rc->itu, ITU_SIZE, pix << 16);
	rc->width = pix;
	rc->height = rc->interlaced ? lines * 2 : lines;
	rc->discard = discard_frames;
	rc->wr_frame = 0;
	rc->dein_busy = false;
	if (!rc->interlaced)
		wr(rc->itu, ITU_DEST1, rc->frame[0]);
	rc->measured = true;
	wr(rc->itu, ITU_MODULE_EN, rd(rc->itu, ITU_MODULE_EN) & ~BIT(2));
out:
	spin_unlock_irqrestore(&rc->lock, f);
}

/*
 * Until the camera, which has power only in reverse, first gives a picture the decoder is
 * asked more often: at status_ms the picture came up to that much later.
 */
#define START_STATUS_MS	40
static unsigned long status_wait(struct revcam *rc)
{
	bool starting = rc->no_video && time_before(jiffies, rc->started + 3 * HZ);

	return msecs_to_jiffies(starting ? min(status_ms, START_STATUS_MS) : status_ms);
}

/* stock dvr_start: pad_select, reg_init, enable (channel 1, BT.656) */
static void capture_start(struct revcam *rc)
{
	unsigned long f;

	sys_rmw(rc, SYS_PAD_CTRL0A, 0xf0, 0x50);
	sys_rmw(rc, SYS_PAD_CTRL0B, 0x1ff << 16, 0x1ff << 16);
	sys_rmw(rc, SYS_PER_CLK_EN, BIT(12), BIT(12));
	sys_rmw(rc, SYS_AXI_CLK_EN, BIT(2), BIT(2));
	sys_rmw(rc, SYS_AHB_CLK_EN, BIT(10), BIT(10));
	sys_rmw(rc, SYS_SOFT_RSTNA, BIT(9), 0);
	usleep_range(1000, 2000);
	sys_rmw(rc, SYS_SOFT_RSTNA, BIT(9), BIT(9));

	dein_reset(rc);
	wr(rc->dein, DI_INT_CLEAR, 3);
	wr(rc->dein, DI_INT_MASK, 3);

	spin_lock_irqsave(&rc->lock, f);
	rc->interlaced = fmt_interlaced(rc->dec_fmt);
	rc->measured = false;
	rc->done = false;
	rc->captured = 0;
	rc->cur_field = 0;
	rc->last_frame = -1;
	rc->last_field = -1;
	wr(rc->itu, ITU_MODULE_EN, BIT(2));
	wr(rc->itu, ITU_INPUT_SEL, 1);
	wr(rc->itu, ITU_ICR, 0xff);
	wr(rc->itu, ITU_DELTA, 10 << 16 | 20 << 8 | (rc->interlaced ? 0xff : 10));
	wr(rc->itu, ITU_DEST1, rc->interlaced ? rc->field[0] : rc->frame[0]);
	wr(rc->itu, ITU_DEST2, rc->interlaced ? rc->field[0] : rc->frame[0]);
	wr(rc->itu, ITU_IMR, ITU_INT_FIELD);
	wr(rc->itu, ITU_ENABLE, ITU_ENABLE_CFG);
	/* ark_itu656_enable */
	wr(rc->itu, ITU_ENABLE, rd(rc->itu, ITU_ENABLE) | 1);
	wr(rc->itu, ITU_IMR, rd(rc->itu, ITU_IMR) | ITU_INT_TOTAL_LINE |
	   (rc->interlaced ? 0 : ITU_INT_ACTIVE_PIX));
	rc->sys_cfg1_saved = rd(rc->sys, SYS_DEV_CLK_CFG1) & 1;
	sys_rmw(rc, SYS_DEV_CLK_CFG1, 1, 1);
	rc->running = true;
	rc->started = jiffies;
	/* the line-count interrupt may not come if the signal was stable already */
	mod_timer(&rc->measure_timer, jiffies + msecs_to_jiffies(60));
	if (mode == 2)
		mod_timer(&rc->watch_timer, jiffies + msecs_to_jiffies(50));
	spin_unlock_irqrestore(&rc->lock, f);
	if (status_ms > 0)
		mod_delayed_work(system_unbound_wq, &rc->status_work, status_wait(rc));
	dev_info(rc->dev, "capture started (%s, %s)\n", fmt_name[rc->dec_fmt],
		 rc->interlaced ? "interlaced" : "progressive");
}

/* restore: put the display back as before the reverse (else only the picture is hidden: a restart) */
static void capture_stop(struct revcam *rc, bool restore)
{
	unsigned long f;

	spin_lock_irqsave(&rc->lock, f);
	if (!rc->running) {
		spin_unlock_irqrestore(&rc->lock, f);
		return;
	}
	rc->running = false;
	if (restore)
		display_restore(rc, "capture stopped");
	else
		layer_hide(rc, "capture restarts");
	wr(rc->itu, ITU_MODULE_EN, rd(rc->itu, ITU_MODULE_EN) | BIT(2));
	wr(rc->itu, ITU_IMR, 0);
	wr(rc->itu, ITU_ENABLE, rd(rc->itu, ITU_ENABLE) & ~1);
	spin_unlock_irqrestore(&rc->lock, f);
	del_timer_sync(&rc->measure_timer);
	del_timer_sync(&rc->watch_timer);
	/* status_work ends by itself once it sees !running (it may wait for mlock, held here) */
	msleep(40);	/* let a running deinterlace finish (stock waits 20-100 ms) */
	wr(rc->dein, DI_INT_MASK, 0);
	sys_rmw(rc, SYS_DEV_CLK_CFG1, 1, rc->sys_cfg1_saved);
	dev_info(rc->dev, "capture stopped: %lu fields, %lu frames, %lu deinterlace errors, %lu skipped\n",
		 rc->n_fields, rc->n_frames, rc->n_dein_err, rc->n_dein_skip);
}

/* ---- reverse input, decoder work ----------------------------------------- */

static bool fmt_720p(int fmt)
{
	return fmt == FMT_720P25 || fmt == FMT_720P30;
}

static void detect_work(struct work_struct *w)
{
	struct revcam *rc = container_of(w, struct revcam, detect_work);
	int fmt, tries;

	/* the camera is powered by the MCU only while reversing; give it ~3 s */
	for (tries = 0; tries < 10; tries++) {
		mutex_lock(&rc->mlock);
		if (!rc->running) {
			mutex_unlock(&rc->mlock);
			return;
		}
		fmt = dec_detect(rc);
		if (fmt != FMT_NONE) {
			if (!detect && fmt != rc->dec_fmt && !(fmt_720p(fmt) && fmt_720p(rc->dec_fmt)))
				dev_info(rc->dev, "staying with %s\n", fmt_name[rc->dec_fmt]);
			else if (fmt != rc->dec_fmt && !dec_set_format(rc, fmt)) {
				/* stock rn6752_test_and_dvr_restart */
				rc->n_restart++;
				capture_stop(rc, false);
				capture_start(rc);
			}
			dev_info(rc->dev, "decoder sees %s\n", fmt_name[fmt]);
			mutex_unlock(&rc->mlock);
			return;
		}
		mutex_unlock(&rc->mlock);
		msleep(300);
	}
	dev_info(rc->dev, "decoder sees no signal\n");
}

/* Decoder status register, -errno. Called with rc->mlock held. */
static int dec_status(struct revcam *rc)
{
	int st = dec_read(rc, RN_STATUS);

	if (st < 0)
		rc->n_status_err++;
	rc->dec_status = st;
	return st;
}

/* Records the decoder's video state; hides the picture when it has none. */
static void video_state(struct revcam *rc, int st, bool quiet)
{
	unsigned long f;
	bool nv;

	if (st < 0)
		return;		/* no answer: keep the last state, the frame watchdog still runs */
	nv = st & 0x10;
	spin_lock_irqsave(&rc->lock, f);
	if (nv != rc->no_video) {
		rc->no_video = nv;
		if (nv) {
			if (rc->showing)
				rc->n_lost_decoder++;
			layer_hide(rc, "decoder reports no video");
		} else {
			/* a few fresh frames before the picture shows again */
			rc->discard = max(rc->discard, 2);
		}
		if (!quiet)
			dev_info(rc->dev, "decoder: %s (status %02x)\n", nv ? "no video" : "video", st);
	}
	spin_unlock_irqrestore(&rc->lock, f);
}

/* Decoder status poll while capturing (I2C, so in process context). */
static void status_work(struct work_struct *w)
{
	struct revcam *rc = container_of(to_delayed_work(w), struct revcam, status_work);

	/* never wait for mlock: switch_work holds it while it stops the capture */
	if (mutex_trylock(&rc->mlock)) {
		if (!rc->running) {
			mutex_unlock(&rc->mlock);
			return;
		}
		video_state(rc, dec_status(rc), false);
		mutex_unlock(&rc->mlock);
	} else if (!READ_ONCE(rc->running)) {
		return;
	}
	queue_delayed_work(system_unbound_wq, &rc->status_work, status_wait(rc));
}

/* Frozen-frame watchdog (mode 2): no new frame for frame_timeout_ms hides the picture. */
static void watch(struct timer_list *t)
{
	struct revcam *rc = from_timer(rc, t, watch_timer);
	unsigned long f;

	spin_lock_irqsave(&rc->lock, f);
	if (!rc->running) {
		spin_unlock_irqrestore(&rc->lock, f);
		return;
	}
	if (rc->showing && time_after(jiffies, rc->last_shown + msecs_to_jiffies(frame_timeout_ms))) {
		rc->n_lost_timeout++;
		dev_info(rc->dev, "no new frame for %u ms\n", jiffies_to_msecs(jiffies - rc->last_shown));
		layer_hide(rc, "video lost");
		rc->discard = max(rc->discard, 2);
	}
	mod_timer(&rc->watch_timer, jiffies + msecs_to_jiffies(50));
	spin_unlock_irqrestore(&rc->lock, f);
}

static int cam_fmt(void)
{
	if (!strcmp(cam_mode, "pal"))
		return FMT_PAL;
	if (!strcmp(cam_mode, "720p25"))
		return FMT_720P25;
	if (!strcmp(cam_mode, "720p30"))
		return FMT_720P30;
	return FMT_NTSC;
}

/* Reset, identify and set up the decoder. Called with rc->mlock held. */
static void decoder_init(struct revcam *rc)
{
	if (rc->dec_reset && hard_reset) {
		/* stock rn6752_reset with GPIO 0: low 30 ms, high, 60 ms */
		gpiod_set_value_cansleep(rc->dec_reset, 1);
		msleep(30);
		gpiod_set_value_cansleep(rc->dec_reset, 0);
		msleep(60);
	} else {
		dec_write(rc, RN_RESET, 0x31);
		msleep(100);
		dec_write(rc, RN_RESET, 0x30);
	}
	/*
	 * Stock's reset writes 0, but dvr_start (0x8030a90c) and dvr_enter_carback
	 * select channel 0, and rn6752_select_channel (0x8030e55c) writes the
	 * number inverted: the camera is read from input 1.
	 */
	dec_write(rc, RN_CHANNEL, !!input);
	dec_write(rc, 0x1a, 0x83);	/* no blue screen */
	rc->dec_id = dec_identify(rc);
	if (rc->dec_id <= DEC_UNKNOWN)
		dev_err(rc->dev, "no RN6752 at 0x%02x after reset (%d): no picture\n", DEC_ADDR, rc->dec_id);
	else
		dec_set_format(rc, cam_fmt());
}

static void switch_work(struct work_struct *w)
{
	struct revcam *rc = container_of(w, struct revcam, switch_work);
	bool on = rc->rev_state || rc->force;
	unsigned long f;
	int st;

	/* init_work ran first: same ordered queue, queued at probe */
	dev_info(rc->dev, "reverse %s%s\n", rc->rev_state ? "on" : "off", rc->force ? " (forced)" : "");
	mutex_lock(&rc->mlock);
	if (on && !rc->running) {
		if (rc->dec_id <= DEC_UNKNOWN) {
			/* not there at load (camera power, cold start): one more try */
			decoder_init(rc);
			if (rc->dec_id <= DEC_UNKNOWN) {
				mutex_unlock(&rc->mlock);
				return;
			}
		}
		spin_lock_irqsave(&rc->lock, f);
		rc->busy = false;
		/* the LCD driver's exports dereference its register base: only once it runs */
		rc->lcd_ok = mode != 2 || ark_disp_set_layer_en(3, 0) == 0;
		spin_unlock_irqrestore(&rc->lock, f);
		if (!rc->lcd_ok)
			dev_warn(rc->dev, "LCD driver not started: no picture this reverse\n");
		/* the decoder's state before any frame can show */
		st = dec_status(rc);
		rc->no_video = st < 0 || (st & 0x10);
		if (st < 0)
			dev_info(rc->dev, "decoder: no answer (%d)\n", st);
		else
			dev_info(rc->dev, "decoder: %s (status %02x)\n", st & 0x10 ? "no video" : "video", st);
		capture_start(rc);
		/* not on rc->wq: it may take seconds, and a release must not wait */
		queue_work(system_unbound_wq, &rc->detect_work);
	} else if (!on && rc->running) {
		capture_stop(rc, true);
	}
	mutex_unlock(&rc->mlock);
}

static void poll_reverse(struct timer_list *t)
{
	struct revcam *rc = from_timer(rc, t, poll_timer);
	int v = gpiod_get_value(rc->reverse);	/* 1 = reversing (active low) */

	if (v >= 0) {
		if (v != rc->rev_state && v == rc->rev_last) {
			rc->rev_state = v;
			queue_work(rc->wq, &rc->switch_work);
		}
		rc->rev_last = v;
	}
	mod_timer(&rc->poll_timer, jiffies + msecs_to_jiffies(poll_ms));
}

static void init_work(struct work_struct *w)
{
	struct revcam *rc = container_of(w, struct revcam, init_work);

	mutex_lock(&rc->mlock);
	decoder_init(rc);
	mutex_unlock(&rc->mlock);
}

/* A new sharpness for a decoder that has its table; one that has not gets it with the table. */
static void sharp_work(struct work_struct *w)
{
	struct revcam *rc = container_of(w, struct revcam, sharp_work);

	mutex_lock(&rc->mlock);
	if (rc->dec_fmt != FMT_NONE)
		dec_sharpen(rc);
	mutex_unlock(&rc->mlock);
}

/* ---- read-only report ------------------------------------------------------ */

static void report(struct revcam *rc)
{
	char *p = rc->report, *e = rc->report + sizeof(rc->report);
	u32 gates, rst, mod, data;
	unsigned int i;
	int id, st[8];

	id = dec_identify(rc);
	p += scnprintf(p, e - p, "decoder i2c-%d 0x%02x: ", DEC_I2C_BUS, DEC_ADDR);
	if (id < 0) {
		p += scnprintf(p, e - p, "no answer (%d)\n", id);
	} else {
		p += scnprintf(p, e - p, "id %02x%02x = %s\n", dec_read(rc, RN_ID_HI),
			       dec_read(rc, RN_ID_LO), dec_name[id]);
		for (i = 0; i < ARRAY_SIZE(st); i++) {
			st[i] = dec_read(rc, RN_STATUS);
			msleep(20);
		}
		p += scnprintf(p, e - p, "status 0x00 x8/20ms: %02x %02x %02x %02x %02x %02x %02x %02x "
			       "(bit4 1 = no video; bits 7,5,0 format)\n",
			       st[0] & 0xff, st[1] & 0xff, st[2] & 0xff, st[3] & 0xff,
			       st[4] & 0xff, st[5] & 0xff, st[6] & 0xff, st[7] & 0xff);
		p += scnprintf(p, e - p, "0x26 %02x 0xaf %02x channel(0xd3) %02x counters 0x75 %02x 0x77 %02x 0x78 %02x 0x79 %02x\n",
			       dec_read(rc, 0x26) & 0xff, dec_read(rc, 0xaf) & 0xff,
			       dec_read(rc, RN_CHANNEL) & 0xff, dec_read(rc, 0x75) & 0xff,
			       dec_read(rc, 0x77) & 0xff, dec_read(rc, 0x78) & 0xff,
			       dec_read(rc, 0x79) & 0xff);
	}
	mod = rd(rc->gpio0, 0x00);
	data = rd(rc->gpio0, 0x04);
	p += scnprintf(p, e - p, "gpio0 MOD %08x RDATA %08x: reverse(5) %s, decoder reset(0) %s %s, scl(2) %s, sda(3) %s\n",
		       mod, data, data & BIT(5) ? "high (not reversing)" : "LOW (reversing)",
		       mod & BIT(0) ? "input" : "output", data & BIT(0) ? "high" : "low",
		       data & BIT(2) ? "high" : "low", data & BIT(3) ? "high" : "low");
	gates = (rd(rc->sys, SYS_PER_CLK_EN) >> 12 & 1) | (rd(rc->sys, SYS_AXI_CLK_EN) >> 2 & 1) << 1 |
		(rd(rc->sys, SYS_AHB_CLK_EN) >> 10 & 1) << 2;
	rst = rd(rc->sys, SYS_SOFT_RSTNA) >> 9 & 1;
	p += scnprintf(p, e - p, "sys pads 1c0 %08x 1dc %08x 1e4 %08x 1e8 %08x 1ec %08x 1f0 %08x clk-cfg1 %08x itu gates %x/7 reset-released %u\n",
		       rd(rc->sys, SYS_PAD_CTRL00), rd(rc->sys, SYS_PAD_CTRL07),
		       rd(rc->sys, SYS_PAD_CTRL09), rd(rc->sys, SYS_PAD_CTRL0A),
		       rd(rc->sys, SYS_PAD_CTRL0B), rd(rc->sys, SYS_PAD_CTRL0C),
		       rd(rc->sys, SYS_DEV_CLK_CFG1), gates, rst);
	if (gates == 7 && rst)
		p += scnprintf(p, e - p, "itu656 module %08x input %08x enable %08x lines %u samples %u\n",
			       rd(rc->itu, ITU_MODULE_EN), rd(rc->itu, ITU_INPUT_SEL),
			       rd(rc->itu, ITU_ENABLE), rd(rc->itu, ITU_LINES) & 0x7fe,
			       (rd(rc->itu, ITU_PIXELS) & 0xffe) >> 1);
	else
		p += scnprintf(p, e - p, "itu656 not read (clock gated or in reset)\n");
	p += scnprintf(p, e - p, "lcdc control %08x (video1 %s, video2 %s) priority %08x %08x timing1 %08x timing2 %08x\n",
		       rd(rc->lcdc, LCDC_CONTROL), rd(rc->lcdc, LCDC_CONTROL) & BIT(5) ? "on" : "off",
		       rd(rc->lcdc, LCDC_CONTROL) & BIT(6) ? "on" : "off",
		       rd(rc->lcdc, LCDC_PRIO0), rd(rc->lcdc, LCDC_PRIO1),
		       rd(rc->lcdc, LCDC_TIMING1), rd(rc->lcdc, LCDC_TIMING2));
	dev_info(rc->dev, "probe report:\n%s", rc->report);
}

/* ---- sysfs -------------------------------------------------------------------- */

static ssize_t status_show(struct device *dev, struct device_attribute *a, char *buf)
{
	struct revcam *rc = dev_get_drvdata(dev);
	int n;

	n = sysfs_emit(buf, "mode %d decoder %s format %s reverse %d force %d running %d showing %d\n"
		       "input measured %u lines x %u samples, picture %ux%u %s\n"
		       "fields %lu frames %lu deinterlace errors %lu skipped %lu restarts %lu last frame %d field %d\n",
		       mode, dec_name[rc->dec_id > 0 ? rc->dec_id : 0], fmt_name[rc->dec_fmt],
		       rc->rev_state, rc->force, rc->running, rc->showing,
		       rc->lines, rc->pixels, rc->width, rc->height,
		       rc->interlaced ? "interlaced" : "progressive", rc->n_fields, rc->n_frames,
		       rc->n_dein_err, rc->n_dein_skip, rc->n_restart, rc->last_frame, rc->last_field);
	n += sysfs_emit_at(buf, n, "display layer %d prio %d hide_video2 %d out %dx%d at %d,%d fit %d: lcd %d no-video %d busy %d "
			   "video2-hidden %d order-swapped %d shown %lu hidden %lu lost (no frame) %lu lost (decoder) %lu "
			   "video2 re-hidden %lu video2 left hidden %lu\n"
			   "decoder status %02x (%s) read errors %lu sharpness %d%%\n",
			   layer, prio, hide_video2, out_w, out_h, out_x, out_y, fit, rc->lcd_ok, rc->no_video, rc->busy,
			   rc->v2_hidden, rc->prio_set, rc->n_shows, rc->n_hides, rc->n_lost_timeout,
			   rc->n_lost_decoder, rc->n_v2_rehide, rc->n_v2_left, rc->dec_status < 0 ? 0 : rc->dec_status,
			   rc->dec_status < 0 ? "no answer" : rc->dec_status & 0x10 ? "no video" : "video",
			   rc->n_status_err, sharpness);
	return n + sysfs_emit_at(buf, n, "%s", rc->report);
}
static DEVICE_ATTR_RO(status);

/* "1" while a live camera picture is on the screen (the UI opens its camera area then). */
static ssize_t showing_show(struct device *dev, struct device_attribute *a, char *buf)
{
	struct revcam *rc = dev_get_drvdata(dev);

	return sysfs_emit(buf, "%d\n", READ_ONCE(rc->showing) ? 1 : 0);
}
static DEVICE_ATTR_RO(showing);

/*
 * The picture's area and fit, "width height x y fit", as the parameters out_*
 * and fit. Written by Settings > Car; counts at once.
 */
static bool view_ok(int w, int h, int x, int y, int f)
{
	return w >= 16 && h >= 16 && w <= CAR_PANEL_W && h <= CAR_PANEL_H && x >= 0 && y >= 0 &&
	       x <= CAR_PANEL_W - w && y <= CAR_PANEL_H - h && f >= 0 && f <= 2;
}

static ssize_t view_show(struct device *dev, struct device_attribute *a, char *buf)
{
	return sysfs_emit(buf, "%d %d %d %d %d\n", out_w, out_h, out_x, out_y, fit);
}

static ssize_t view_store(struct device *dev, struct device_attribute *a, const char *buf,
			  size_t len)
{
	struct revcam *rc = dev_get_drvdata(dev);
	int w, h, x, y, f;
	unsigned long flags;

	if (sscanf(buf, "%d %d %d %d %d", &w, &h, &x, &y, &f) != 5 || !view_ok(w, h, x, y, f))
		return -EINVAL;
	spin_lock_irqsave(&rc->lock, flags);
	out_w = w;
	out_h = h;
	out_x = x;
	out_y = y;
	fit = f;
	if (rc->showing)
		layer_setup(rc);
	spin_unlock_irqrestore(&rc->lock, flags);
	return len;
}
static DEVICE_ATTR_RW(view);

/*
 * Where the whole camera picture lies on the panel, "x y width height", for the
 * UI's guide lines; with fit 2 it reaches beyond the panel. Zeros before the
 * first picture.
 */
static ssize_t picture_show(struct device *dev, struct device_attribute *a, char *buf)
{
	struct revcam *rc = dev_get_drvdata(dev);
	unsigned long flags;
	int x, y, w, h;

	spin_lock_irqsave(&rc->lock, flags);
	x = rc->pic_x;
	y = rc->pic_y;
	w = rc->pic_w;
	h = rc->pic_h;
	spin_unlock_irqrestore(&rc->lock, flags);
	return sysfs_emit(buf, "%d %d %d %d\n", x, y, w, h);
}
static DEVICE_ATTR_RO(picture);

/* The sharpening in percent, as the parameter. Written by Settings > Screen > Camera; counts at once. */
static ssize_t sharpness_show(struct device *dev, struct device_attribute *a, char *buf)
{
	return sysfs_emit(buf, "%d\n", sharpness);
}

static ssize_t sharpness_store(struct device *dev, struct device_attribute *a, const char *buf,
			       size_t len)
{
	struct revcam *rc = dev_get_drvdata(dev);
	int v;

	if (mode == 0)
		return -EPERM;
	if (kstrtoint(buf, 10, &v) || v < 0 || v > 100)
		return -EINVAL;
	WRITE_ONCE(sharpness, v);
	/* the UI does not wait for the I2C bus */
	queue_work(rc->wq, &rc->sharp_work);
	return len;
}
static DEVICE_ATTR_RW(sharpness);

static ssize_t force_store(struct device *dev, struct device_attribute *a, const char *buf,
			   size_t len)
{
	struct revcam *rc = dev_get_drvdata(dev);
	bool v;

	if (mode == 0)
		return -EPERM;
	if (kstrtobool(buf, &v))
		return -EINVAL;
	rc->force = v;
	queue_work(rc->wq, &rc->switch_work);
	return len;
}
static DEVICE_ATTR_WO(force);

static struct attribute *revcam_attrs[] = {
	&dev_attr_status.attr,
	&dev_attr_force.attr,
	&dev_attr_showing.attr,
	&dev_attr_view.attr,
	&dev_attr_picture.attr,
	&dev_attr_sharpness.attr,
	NULL
};

static ssize_t buf_read(struct revcam *rc, dma_addr_t which, size_t size, char *buf,
			loff_t off, size_t count)
{
	if (!rc->buf || !which || (rc->running && !rc->done))
		return -EBUSY;
	if (off >= size)
		return 0;
	count = min_t(size_t, count, size - off);
	memcpy(buf, rc->buf + (which - rc->buf_dma) + off, count);
	return count;
}

/* the last frame, YUYV, width x height (see status) */
static ssize_t frame_read(struct file *f, struct kobject *k, struct bin_attribute *a,
			  char *buf, loff_t off, size_t count)
{
	struct revcam *rc = dev_get_drvdata(kobj_to_dev(k));

	if (rc->last_frame < 0)
		return -ENODATA;
	return buf_read(rc, rc->frame[rc->last_frame], rc->width * rc->height * 2, buf, off, count);
}
static BIN_ATTR_RO(frame, 0);

/* the last raw field (interlaced input), YUYV, width x height/2 */
static ssize_t field_read(struct file *f, struct kobject *k, struct bin_attribute *a,
			  char *buf, loff_t off, size_t count)
{
	struct revcam *rc = dev_get_drvdata(kobj_to_dev(k));

	if (rc->last_field < 0)
		return -ENODATA;
	return buf_read(rc, rc->field[rc->last_field], rc->width * rc->height, buf, off, count);
}
static BIN_ATTR_RO(field, 0);

static struct bin_attribute *revcam_bin_attrs[] = {
	&bin_attr_frame,
	&bin_attr_field,
	NULL
};

static const struct attribute_group revcam_group = {
	.attrs = revcam_attrs,
	.bin_attrs = revcam_bin_attrs,
};

/* ---- probe -------------------------------------------------------------------- */

static void __iomem *map(struct platform_device *pdev, const char *name, phys_addr_t fallback,
			 size_t size)
{
	struct resource *r = platform_get_resource_byname(pdev, IORESOURCE_MEM, name);

	/* no request: other drivers own the system, GPIO and LCD blocks */
	return devm_ioremap(&pdev->dev, r ? r->start : fallback, r ? resource_size(r) : size);
}

static struct i2c_adapter *find_adapter(struct device *dev)
{
	struct device_node *np = of_parse_phandle(dev->of_node, "p2000,decoder-i2c-bus", 0);
	struct i2c_adapter *a;

	if (!np)
		return i2c_get_adapter(DEC_I2C_BUS);
	a = of_find_i2c_adapter_by_node(np);
	of_node_put(np);
	return a;
}

static void put_adapter(void *a)
{
	i2c_put_adapter(a);
}

static void stop_all(void *data)
{
	struct revcam *rc = data;

	timer_shutdown_sync(&rc->poll_timer);
	cancel_work_sync(&rc->detect_work);
	flush_workqueue(rc->wq);
	mutex_lock(&rc->mlock);
	capture_stop(rc, true);
	mutex_unlock(&rc->mlock);
	cancel_work_sync(&rc->detect_work);
	cancel_delayed_work_sync(&rc->status_work);
	timer_shutdown_sync(&rc->measure_timer);
	timer_shutdown_sync(&rc->watch_timer);
	destroy_workqueue(rc->wq);
}

static int revcam_probe(struct platform_device *pdev)
{
	struct device *dev = &pdev->dev;
	struct revcam *rc;
	size_t fsz;
	int i, ret;

	if (mode < 0 || mode > 2 || (layer != 3 && layer != 4) ||
	    !view_ok(out_w, out_h, out_x, out_y, fit) || frame_timeout_ms < 60 ||
	    sharpness < 0 || sharpness > 100)
		return -EINVAL;
	rc = devm_kzalloc(dev, sizeof(*rc), GFP_KERNEL);
	if (!rc)
		return -ENOMEM;
	rc->dev = dev;
	spin_lock_init(&rc->lock);
	mutex_init(&rc->mlock);
	timer_setup(&rc->measure_timer, measure, 0);
	timer_setup(&rc->poll_timer, poll_reverse, 0);
	timer_setup(&rc->watch_timer, watch, 0);
	INIT_DELAYED_WORK(&rc->status_work, status_work);
	INIT_WORK(&rc->switch_work, switch_work);
	INIT_WORK(&rc->init_work, init_work);
	INIT_WORK(&rc->detect_work, detect_work);
	INIT_WORK(&rc->sharp_work, sharp_work);
	rc->last_frame = -1;
	rc->last_field = -1;
	rc->dec_status = -ENODATA;
	platform_set_drvdata(pdev, rc);

	rc->itu = map(pdev, "itu656", ITU656_PHYS, 0x1000);
	rc->dein = map(pdev, "deinterlace", DEINT_PHYS, 0x100);
	rc->sys = map(pdev, "sys", SYS_PHYS, 0x200);
	rc->gpio0 = map(pdev, "gpio0", GPIO0_PHYS, 0x20);
	rc->lcdc = map(pdev, "lcdc", LCDC_PHYS, 0x100);
	if (!rc->itu || !rc->dein || !rc->sys || !rc->gpio0 || !rc->lcdc)
		return -ENOMEM;

	rc->adap = find_adapter(dev);
	if (!rc->adap)
		return dev_err_probe(dev, -EPROBE_DEFER, "decoder I2C bus not there (load i2c-gpio.ko)\n");
	ret = devm_add_action_or_reset(dev, put_adapter, rc->adap);
	if (ret)
		return ret;
	rc->dec = devm_i2c_new_dummy_device(dev, rc->adap, DEC_ADDR);
	if (IS_ERR(rc->dec))
		return PTR_ERR(rc->dec);

	if (mode == 0) {
		report(rc);
		return devm_device_add_group(dev, &revcam_group);
	}

	/* capture and display: the reverse input, the decoder reset, buffers, IRQs */
	rc->reverse = devm_gpiod_get(dev, "reverse", GPIOD_IN);
	if (IS_ERR(rc->reverse))
		return dev_err_probe(dev, PTR_ERR(rc->reverse), "reverse GPIO\n");
	rc->dec_reset = devm_gpiod_get_optional(dev, "decoder-reset", GPIOD_ASIS);
	if (IS_ERR(rc->dec_reset))
		return dev_err_probe(dev, PTR_ERR(rc->dec_reset), "decoder reset GPIO\n");
	if (rc->dec_reset && hard_reset) {
		/* stock rn6752_init: ark_sys_pad_config_gpio_mode(0), 0x1E4 [1:0] = 0 */
		sys_rmw(rc, SYS_PAD_CTRL09, 0x3, 0);
		gpiod_direction_output(rc->dec_reset, 0);	/* released (high) */
	}

	fsz = ahd ? 1280 * 720 * 2 : 720 * 576 * 2;
	rc->buf_size = NFIELDS * FIELD_BYTES + NFRAMES * fsz;
	ret = dma_set_coherent_mask(dev, DMA_BIT_MASK(32));
	if (ret)
		return ret;
	rc->buf = dmam_alloc_coherent(dev, rc->buf_size, &rc->buf_dma, GFP_KERNEL);
	if (!rc->buf && ahd) {
		/* rather a camera without 720p than none */
		dev_warn(dev, "no %zu bytes for 720p, PAL and NTSC only\n", rc->buf_size);
		fsz = 720 * 576 * 2;
		rc->buf_size = NFIELDS * FIELD_BYTES + NFRAMES * fsz;
		rc->buf = dmam_alloc_coherent(dev, rc->buf_size, &rc->buf_dma, GFP_KERNEL);
	}
	if (!rc->buf)
		return dev_err_probe(dev, -ENOMEM, "%zu bytes of contiguous memory\n", rc->buf_size);
	for (i = 0; i < NFIELDS; i++)
		rc->field[i] = rc->buf_dma + i * FIELD_BYTES;
	for (i = 0; i < NFRAMES; i++)
		rc->frame[i] = rc->buf_dma + NFIELDS * FIELD_BYTES + i * fsz;
	rc->frame_size = fsz;

	rc->irq_itu = platform_get_irq_byname_optional(pdev, "itu656");
	if (rc->irq_itu < 0)
		rc->irq_itu = platform_get_irq(pdev, 0);
	rc->irq_dein = platform_get_irq_byname_optional(pdev, "deinterlace");
	if (rc->irq_dein < 0)
		rc->irq_dein = platform_get_irq(pdev, 1);
	if (rc->irq_itu < 0 || rc->irq_dein < 0)
		return dev_err_probe(dev, -ENXIO, "interrupts\n");
	ret = devm_request_irq(dev, rc->irq_itu, itu_irq, 0, "revcam-itu656", rc);
	if (!ret)
		ret = devm_request_irq(dev, rc->irq_dein, dein_irq, 0, "revcam-deinterlace", rc);
	if (ret)
		return ret;
	/* devm runs this before the interrupts are freed */
	rc->wq = alloc_ordered_workqueue("revcam", WQ_HIGHPRI);
	if (!rc->wq)
		return -ENOMEM;
	ret = devm_add_action_or_reset(dev, stop_all, rc);
	if (ret)
		return ret;

	ret = devm_device_add_group(dev, &revcam_group);
	if (ret)
		return ret;

	queue_work(rc->wq, &rc->init_work);
	/* stock carback_first_enter: start at once if already reversing */
	rc->rev_state = rc->rev_last = gpiod_get_value(rc->reverse) > 0;
	if (rc->rev_state)
		queue_work(rc->wq, &rc->switch_work);
	mod_timer(&rc->poll_timer, jiffies + msecs_to_jiffies(poll_ms));
	dev_info(dev, "mode %d, %zu KiB at %pad, reverse %s\n", mode, rc->buf_size >> 10,
		 &rc->buf_dma, rc->rev_state ? "engaged" : "off");
	return 0;
}

static const struct of_device_id revcam_of_match[] = {
	{ .compatible = "p2000,ark1668-revcam" },
	{ }
};
MODULE_DEVICE_TABLE(of, revcam_of_match);

static struct platform_driver revcam_driver = {
	.probe = revcam_probe,
	.driver = {
		.name = "p2000-revcam",
		.of_match_table = revcam_of_match,
	},
};

/* ---- hand loading without a device-tree node -------------------------------- */

static struct platform_device *i2c_pdev, *cam_pdev;

static struct gpiod_lookup_table i2c_gpios = {
	.dev_id = "i2c-gpio.1",
	.table = {
		/* stock i2c-gpio.1 pdata 0x805f64c8: sda 3, scl 2, 5 us, 10 jiffies, scl output only */
		GPIO_LOOKUP(GPIO0_LABEL, 3, "sda", GPIO_ACTIVE_HIGH | GPIO_OPEN_DRAIN),
		GPIO_LOOKUP(GPIO0_LABEL, 2, "scl", GPIO_ACTIVE_HIGH),
		{ }
	},
};

static struct gpiod_lookup_table cam_gpios = {
	.dev_id = "p2000-revcam",
	.table = {
		GPIO_LOOKUP(GPIO0_LABEL, 5, "reverse", GPIO_ACTIVE_LOW),
		GPIO_LOOKUP(GPIO0_LABEL, 0, "decoder-reset", GPIO_ACTIVE_LOW),
		{ }
	},
};

static const struct i2c_gpio_platform_data i2c_pdata = {
	.udelay = 5,
	.timeout = HZ / 10,
	.scl_is_output_only = 1,
};

static int vicl_irq(unsigned int hwirq)
{
	struct of_phandle_args args = { .args_count = 1, .args = { hwirq } };
	struct device_node *np;
	struct resource r;
	int irq = -ENODEV;

	for_each_compatible_node(np, NULL, "arm,pl192-vic") {
		if (!of_address_to_resource(np, 0, &r) && r.start == VICL_PHYS) {
			args.np = np;
			irq = irq_create_of_mapping(&args);
			of_node_put(np);
			break;
		}
	}
	return irq > 0 ? irq : -ENODEV;
}

static int board_register(void)
{
	struct resource res[] = {
		DEFINE_RES_MEM_NAMED(ITU656_PHYS, 0x1000, "itu656"),
		DEFINE_RES_MEM_NAMED(DEINT_PHYS, 0x100, "deinterlace"),
		DEFINE_RES_IRQ_NAMED(0, "itu656"),
		DEFINE_RES_IRQ_NAMED(0, "deinterlace"),
	};
	struct platform_device_info cam = {
		.name = "p2000-revcam",
		.id = PLATFORM_DEVID_NONE,
		.res = res,
		.num_res = ARRAY_SIZE(res),
		.dma_mask = DMA_BIT_MASK(32),
	};
	int a = vicl_irq(VICL_ITU656), b = vicl_irq(VICL_DEINT);

	if (a < 0 || b < 0) {
		pr_err("revcam: VIC lines %d/%d not mapped\n", VICL_ITU656, VICL_DEINT);
		return -ENODEV;
	}
	res[2].start = res[2].end = a;
	res[3].start = res[3].end = b;

	gpiod_add_lookup_table(&i2c_gpios);
	gpiod_add_lookup_table(&cam_gpios);
	/* binds at once when i2c-gpio.ko is loaded; the adapter is then i2c-1 */
	i2c_pdev = platform_device_register_data(NULL, "i2c-gpio", DEC_I2C_BUS, &i2c_pdata,
						 sizeof(i2c_pdata));
	if (IS_ERR(i2c_pdev))
		goto err;
	cam_pdev = platform_device_register_full(&cam);
	if (IS_ERR(cam_pdev)) {
		platform_device_unregister(i2c_pdev);
		goto err;
	}
	return 0;
err:
	gpiod_remove_lookup_table(&cam_gpios);
	gpiod_remove_lookup_table(&i2c_gpios);
	return -ENODEV;
}

static int __init revcam_init(void)
{
	struct device_node *np = of_find_compatible_node(NULL, NULL, "p2000,ark1668-revcam");
	int ret;

	ret = platform_driver_register(&revcam_driver);
	if (ret || np || !board) {
		of_node_put(np);
		return ret;
	}
	ret = board_register();
	if (ret)
		platform_driver_unregister(&revcam_driver);
	return ret;
}

static void __exit revcam_exit(void)
{
	if (cam_pdev) {
		platform_device_unregister(cam_pdev);
		platform_device_unregister(i2c_pdev);
		gpiod_remove_lookup_table(&cam_gpios);
		gpiod_remove_lookup_table(&i2c_gpios);
	}
	platform_driver_unregister(&revcam_driver);
}

module_init(revcam_init);
module_exit(revcam_exit);
MODULE_DESCRIPTION("P2000 ARK1668 reverse camera: RN6752, ITU-656 input, deinterlacer, LCD video layer");
MODULE_LICENSE("GPL");
