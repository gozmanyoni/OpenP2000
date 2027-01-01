// SPDX-License-Identifier: GPL-2.0-or-later
/*
 * ark_nand_ro: driver for the ArkMicro ARK1668 NAND flash controller, for
 * Linux 6.12 on the P2000 head unit. READ-ONLY for every stock partition;
 * program and erase exist for ONE partition only, "p2000-state" (the first
 * 25 blocks of the unpartitioned tail, 0x7c60000..0x7f80000). Even that one
 * is read-only at boot: writing to it is switched on only at run time, by
 * root, through /sys/module/ark_nand_ro/parameters/state_write (a value on
 * the kernel command line is refused), and only if the write path is built
 * (state_rw: default on when built in, off as a module).
 *
 * A second writable area, "p2000-addon" (research/ota-updates.md, option A3:
 * the last 160 blocks of the stock "rootfs" range, 0x5ba0000..0x6fa0000),
 * exists only when the rootfs range is split at probe (addon_split, default
 * on): mtd6 "rootfs" then ends at 0x5ba0000 (688 blocks) and the addon is
 * appended as mtd14, so mtd0..mtd13 keep their numbers. The split is NOT
 * made when any block of that tail carries a UBI erase-counter header with
 * the image sequence number of the UBI image at the start of mtd6 (a root
 * image larger than 688 blocks, or a stock root that UBI has auto-resized):
 * mtd6 then keeps its 848 blocks and there is no p2000-addon. Writing to the
 * addon has its own run-time switch, addon_write (root only, 0600, refused
 * from the command line), independent of state_write; both start off.
 *
 * Ported from ArkMicro's 4.19 driver drivers/mtd/nand/raw/ark_nand.c
 * (commit fee2b89efd2a, MODULE_AUTHOR "Sim", GPL v2 or later), taking the
 * variant that file calls USE_DATA_INTERFACE, because that is the sequence
 * the stock 3.4 kernel of this unit executes (disassembly, see
 * kernel-boot/k612/research/nand-driver-port.md, section 6, and
 * research/persistent-state.md for the write path: stock 3.4
 * ark_nand_write_page_syndrome 0x803222b8, ark_nand_enable_hwecc 0x80321cfc,
 * ark_nand_calculate_ecc 0x80321ea4, ark_nand_write_buf 0x80321970).
 *
 * What it can do: READID, RESET, STATUS, page and OOB reads everywhere;
 * page program (hardware BCH, the stock on-flash format), OOB program
 * (bad-block markers only, through the core) and block erase INSIDE
 * p2000-state or p2000-addon, each only while its own switch is on. What it
 * cannot do, by construction:
 *  - write anywhere else: (1) every other partition and the master MTD lack
 *    MTD_WRITEABLE, so the MTD core refuses (EROFS) before the driver is
 *    called; (2) the master's erase/write/markbad entry points are wrapped
 *    and refuse any range outside the switched-on area; (3) the command
 *    latch holds back SEQIN and ERASE1 until their address cycles are
 *    complete, checks the row (and column) against the switched-on areas,
 *    and sends nothing if it is outside; PAGEPROG/ERASE2 and data-out are
 *    only passed after such a checked command (ark_wg_*, host-tested in
 *    nand/write-path-test.sh);
 *  - every partition, p2000-state and p2000-addon included, is registered
 *    without MTD_WRITEABLE and the guard is closed (the probe fails
 *    otherwise); state_write=1 (addon_write=1) at run time adds
 *    MTD_WRITEABLE to p2000-state (p2000-addon) alone and opens the guard
 *    for that area alone; 0 takes both back;
 *  - the bad-block table is an in-memory scan only (NAND_BBT_USE_FLASH is
 *    forced off, so the core never searches for nor writes a flash table;
 *    stock's own table in the last 4 blocks, "stock-bbt", stays read-only);
 *  - every programmed page is read back through the BCH decoder and
 *    compared; a mismatch fails the write and switches writing off for the
 *    rest of the boot (no bad-block marker is written after that).
 *
 * Every wait is bounded and fails the operation on expiry.
 *
 * Read timing (read_timing, default 5,4 built in, stock as a module): ECC
 * page reads may run with shorter RD_TRP/RD_TREH fields in NAND_CR, only
 * after a self-check at probe, never below the 4,3 measured clean on the
 * unit, and never again in a boot after one of them failed (the page is then
 * read again at the stock timing). Everything else, OOB reads and the
 * read-back after a program included, runs at the stock timing. See the
 * ARK-RTIMING block (host-tested: nand/read-timing-test.sh).
 *
 * Original notice (P305 project copy of github.com/Wh1terat/linux-arkmicro, commit fee2b89efd2a,
 * drivers/mtd/nand/raw/ark_nand.c; it has no copyright line, its
 * notice is):
 *
 *   This program is free software; you can redistribute it and/or modify
 *   it under the terms of the GNU General Public License as published by
 *   the Free Software Foundation; either version 2 of the License, or
 *   (at your option) any later version.
 *
 *   MODULE_AUTHOR("Sim");
 *   MODULE_DESCRIPTION("Arkmicro NAND Flash Controller driver");
 *   MODULE_LICENSE("GPL v2")
 *
 * Ported to Linux 6.12 and extended (write guard, p2000-state and p2000-addon
 * write paths) for OpenP2000 by Yoni Gozman, 2026.
 */

#include <linux/debugfs.h>
#include <linux/delay.h>
#include <linux/io.h>
#include <linux/iopoll.h>
#include <linux/ktime.h>
#include <linux/math64.h>
#include <linux/module.h>
#include <linux/mtd/mtd.h>
#include <linux/mtd/partitions.h>
#include <linux/mtd/rawnand.h>
#include <linux/mutex.h>
#include <linux/of.h>
#include <linux/platform_device.h>
#include <linux/sched.h>
#include <linux/seq_file.h>
#include <linux/slab.h>
#include <linux/string.h>
#include <linux/crc32.h>
#include <linux/unaligned.h>

#define DRV_NAME		"ark_nand_ro"
/* The stock MTD name, so that U-Boot's mtdparts=ark1680-nand:... matches. */
#define ARK_MTD_NAME		"ark1680-nand"
#define ARK_NFC_BASE		0xec000000	/* P305 project ark1668.dtsi:441 */
#define ARK_NFC_SIZE		0x1000

/* Registers (names and offsets as in the 4.19 driver). */
#define ARK_NAND_CR		0x000
#define ARK_NAND_CLE_WR		0x004
#define ARK_NAND_ALE_WR		0x008
#define ARK_NAND_STATUS_RD	0x010	/* one byte per read: ID, status */
#define ARK_NAND_DATA		0x014	/* one 32-bit word per read or write */
#define ARK_EX_BCH_ENCODE_RESULT 0x1d0	/* 4 words for the 7-bit code */
#define ARK_EX_BCH_DECODE_STATUS 0x278
#define ARK_BCH_CR		0x27c
#define ARK_BCH_NAND_STATUS	0x280
#define ARK_BCH_INT		0x288
#define ARK_BCH_INT_MASK	0x28c
#define ARK_EX_BCH_DECODE_RESULT 0x29c

#define ARK_NAND_CR_CS_MASK	(0x3 << 23)

#define ARK_BCH_CR_SECTOR_MODE	BIT(8)
#define ARK_BCH_CR_SECTOR_LEN	BIT(7)
#define ARK_BCH_CR_ENC_RESET	BIT(3)
#define ARK_BCH_CR_DEC_RESET	BIT(2)
#define ARK_BCH_CR_SOFT_ECC	BIT(1)
#define ARK_BCH_CR_ENABLE	BIT(0)
/* Stock probe value for 64-byte OOB: sector mode, 1024-byte sector, 7-bit. */
#define ARK_BCH_CR_STOCK	(ARK_BCH_CR_SECTOR_MODE | ARK_BCH_CR_SECTOR_LEN | \
				 ARK_BCH_CR_ENABLE)
#define ARK_NAND_CR_STOCK	0x006fffff	/* stock ark_nand_init */
#define ARK_BCH_INT_MASK_STOCK	0xf		/* stock probe */
/* Stock calculate_ecc waits for the controller FSM: BCH_NAND_STATUS[5:0] == 0. */
#define ARK_BCH_FSM_BUSY	0x3f

#define ARK_DEC_BUSY		BIT(0)
#define ARK_DEC_CLEAN		BIT(1)
#define ARK_DEC_UNCORR		BIT(2)
#define ARK_DEC_RESULT_WORDS	4	/* 7-bit code: 4 words, 2 positions each */
#define ARK_ENC_RESULT_WORDS	4	/* 16 bytes read, 13 used */

#define ARK_NAND_STATUS_RB	BIT(6)	/* chip 0 ready, per the 4.19 driver */

/* The only on-flash format supported: the stock one for 2048+64 pages. */
#define ARK_PAGE_SIZE		2048
#define ARK_OOB_SIZE		64
#define ARK_ECC_SIZE		1024
#define ARK_ECC_BYTES		13
#define ARK_ECC_STRENGTH	7
#define ARK_ECC_OOB_OFFSET	3
#define ARK_FREE_OOB_OFFSET	32
#define ARK_FREE_OOB_LEN	32

/*
 * The one writable area: the first 25 blocks of the unpartitioned tail.
 * The last 4 blocks of the chip (0x7f80000..) hold stock 3.4's flash
 * bad-block table (descriptors "Bbt0"/"1tbB", LASTBLOCK, maxblocks 4) and
 * are never written. research/persistent-state.md section 1.
 */
#define ARK_STATE_NAME		"p2000-state"
#define ARK_STATE_OFFSET	0x7c60000
#define ARK_STATE_SIZE		0x0320000
#define ARK_STOCK_BBT_OFFSET	(ARK_STATE_OFFSET + ARK_STATE_SIZE)	/* 0x7f80000 */

/*
 * The second writable area: the tail of the stock rootfs range, which our
 * root image (634 blocks) never reaches and U-Boot's `filesystem` token
 * scrubs (U-Boot uses its own built-in mtdparts, not this table).
 * research/ota-updates.md, option A3 and "Implementation (offline)".
 */
#define ARK_ROOTFS_OFFSET	0x05a0000
#define ARK_ROOTFS_SIZE		0x6a00000			/* stock: 848 blocks */
#define ARK_ADDON_NAME		"p2000-addon"
#define ARK_ADDON_BLOCKS	160
#define ARK_ADDON_SIZE		(ARK_ADDON_BLOCKS * 0x20000)	/* 0x1400000 */
#define ARK_ADDON_OFFSET	(ARK_ROOTFS_OFFSET + ARK_ROOTFS_SIZE - ARK_ADDON_SIZE)	/* 0x5ba0000 */
#define ARK_ROOTFS_SPLIT_SIZE	(ARK_ROOTFS_SIZE - ARK_ADDON_SIZE)	/* 0x5600000: 688 blocks */
#define ARK_UBI_EC_MAGIC	0x55424923	/* "UBI#" */

#define ARK_DECODE_TIMEOUT_US	20000
#define ARK_ENCODE_TIMEOUT_US	20000
#define ARK_RB_TIMEOUT_US	400000
#define ARK_WAIT_TIMEOUT_US	400000	/* program and erase status, as nand_wait */
#define ARK_STOCK_CHIP_DELAY_US	65	/* stock chip->chip_delay */

static bool register_mtd;
module_param(register_mtd, bool, 0444);
MODULE_PARM_DESC(register_mtd,
		 "0 (default): READID and geometry report only, no scan, no MTD. 1: scan and register the MTD");

static bool rb_poll;
module_param(rb_poll, bool, 0444);
MODULE_PARM_DESC(rb_poll,
		 "0 (default): fixed delay after a read command, as stock 3.4. 1: poll the ready bit (4.19 driver), bounded");

static bool init_regs;
module_param(init_regs, bool, 0444);
MODULE_PARM_DESC(init_regs,
		 "1: write the stock values to NAND_CR and BCH_INT_MASK at probe. 0 (default): keep what the previous kernel left");

static unsigned int chip_delay_us = ARK_STOCK_CHIP_DELAY_US;
module_param(chip_delay_us, uint, 0444);
MODULE_PARM_DESC(chip_delay_us, "delay after a read command when rb_poll=0 (stock: 65)");

static bool nodt;
module_param(nodt, bool, 0444);
MODULE_PARM_DESC(nodt,
		 "1: create the platform device at 0xec000000 from the module (device tree without a NAND node)");

/*
 * The install-nand kernel has the driver built in and its command line is
 * fixed in its configuration (which is part of the kernel id): the default
 * is on there, so that the configuration does not change. As a module the
 * default is off.
 */
static bool state_rw = IS_BUILTIN(CONFIG_MTD_NAND_ARK_RO);
module_param(state_rw, bool, 0444);
MODULE_PARM_DESC(state_rw,
		 "1: the write path for the p2000-state partition exists, switched off until state_write=1 (default: 1 built in, 0 as a module). 0: read-only everywhere, no switch");

static bool state_verify = true;
module_param(state_verify, bool, 0444);
MODULE_PARM_DESC(state_verify,
		 "1 (default): read every programmed page back through the decoder; a mismatch fails the write and stops writing for this boot");

/*
 * The run-time switch: state_write (root only, 0600), see ark_state_write_set.
 * A value given on the kernel command line arrives before the driver has
 * registered its MTD and is refused.
 */
static bool state_write;
struct ark_nfc;
static struct ark_nfc *ark_nfc_live;	/* the registered controller, for the switch */
static DEFINE_MUTEX(ark_state_lock);
static int ark_state_write_set(const char *val, const struct kernel_param *kp);
static const struct kernel_param_ops ark_state_write_ops = {
	.set = ark_state_write_set,
	.get = param_get_bool,
};
module_param_cb(state_write, &ark_state_write_ops, &state_write, 0600);
MODULE_PARM_DESC(state_write,
		 "run time only, root: 1 makes p2000-state (mtd12) writeable and opens the write path, 0 closes it; 0 at every boot");

/* Split the rootfs range at probe to make p2000-addon (mtd14), see above. */
static bool addon_split = true;
module_param(addon_split, bool, 0444);
MODULE_PARM_DESC(addon_split,
		 "1 (default): split the last 160 blocks of rootfs off as p2000-addon (mtd14) unless the root's UBI image reaches into them. 0: stock rootfs, no p2000-addon");

/* The addon's run-time switch: addon_write (root only, 0600), see ark_addon_write_set. */
static bool addon_write;
static int ark_addon_write_set(const char *val, const struct kernel_param *kp);
static const struct kernel_param_ops ark_addon_write_ops = {
	.set = ark_addon_write_set,
	.get = param_get_bool,
};
module_param_cb(addon_write, &ark_addon_write_ops, &addon_write, 0600);
MODULE_PARM_DESC(addon_write,
		 "run time only, root: 1 makes p2000-addon (mtd14) writeable and opens the write path for it alone, 0 closes it; 0 at every boot");

/* ---- write guard (host-tested: nand/write-path-test.sh compiles this block) ---- */
/* ARK-WGUARD-BEGIN */
/*
 * State of the command latch for program and erase. SEQIN and ERASE1 are
 * not sent when the core latches them: they are held with their address
 * bytes until the address phase ends, then sent only if the row lies in the
 * writable area (and, for SEQIN, the column is 0 or the OOB start). PAGEPROG
 * and ERASE2 pass only right after such a command; data-out passes only
 * between a checked SEQIN and its PAGEPROG, whole words, at most one page
 * plus OOB from the column.
 */
struct ark_wguard {
	unsigned int first_page;	/* p2000-state, in pages: [first, end) */
	unsigned int end_page;
	unsigned int addon_first;	/* p2000-addon, in pages: [first, end); empty without the split */
	unsigned int addon_end;
	unsigned int pages_per_block;
	unsigned int page_size, oob_size;
	unsigned int row_cycles;	/* 2 for this 128 MiB chip */
	bool enabled;			/* state_write switched on, not stopped */
	bool addon_enabled;		/* addon_write switched on, not stopped */
	unsigned char pending;		/* held SEQIN or ERASE1, 0: none */
	unsigned char open;		/* checked SEQIN or ERASE1 sent */
	unsigned char open_area;	/* its area: ARK_WG_STATE or ARK_WG_ADDON */
	unsigned int naddr;
	unsigned char addr[5];
	bool overflow;
	unsigned int column;		/* of the open SEQIN */
	unsigned int data_bytes;	/* sent since the open SEQIN */
	unsigned int refused;		/* commands, addresses or data refused */
};

enum { ARK_WG_SEND, ARK_WG_HOLD, ARK_WG_DROP };
enum { ARK_WG_NONE, ARK_WG_STATE, ARK_WG_ADDON };

#define ARK_WG_SEQIN		0x80
#define ARK_WG_PAGEPROG		0x10
#define ARK_WG_ERASE1		0x60
#define ARK_WG_ERASE2		0xd0

/* The read-only allow-list: these opcodes are always sent. */
static bool ark_wg_read_cmd(unsigned char cmd)
{
	switch (cmd) {
	case 0x00:	/* READ0 */
	case 0x30:	/* READSTART */
	case 0x05:	/* RNDOUT */
	case 0xe0:	/* RNDOUTSTART */
	case 0x90:	/* READID */
	case 0x70:	/* STATUS */
	case 0xec:	/* PARAM */
	case 0xee:	/* GET FEATURES */
	case 0xff:	/* RESET */
		return true;
	default:
		return false;
	}
}

/* The area of a row (page) whose switch is on, or ARK_WG_NONE. */
static int ark_wg_row_area(const struct ark_wguard *g, unsigned int row)
{
	if (g->enabled && row >= g->first_page && row < g->end_page)
		return ARK_WG_STATE;
	if (g->addon_enabled && row >= g->addon_first && row < g->addon_end)
		return ARK_WG_ADDON;
	return ARK_WG_NONE;
}

/* The switch of an area is (still) on. */
static bool ark_wg_area_on(const struct ark_wguard *g, int area)
{
	return (area == ARK_WG_STATE && g->enabled) || (area == ARK_WG_ADDON && g->addon_enabled);
}

/* A command byte. */
static int ark_wg_cmd(struct ark_wguard *g, unsigned char cmd)
{
	unsigned char open = g->open;
	int area = g->open_area;

	g->pending = 0;
	g->open_area = ARK_WG_NONE;
	g->naddr = 0;
	g->overflow = false;
	g->open = 0;
	if (ark_wg_read_cmd(cmd))
		return ARK_WG_SEND;
	if (g->enabled || g->addon_enabled) {
		switch (cmd) {
		case ARK_WG_SEQIN:
		case ARK_WG_ERASE1:
			g->pending = cmd;
			return ARK_WG_HOLD;
		case ARK_WG_PAGEPROG:
			if (open == ARK_WG_SEQIN && g->data_bytes > 0 && ark_wg_area_on(g, area))
				return ARK_WG_SEND;
			break;
		case ARK_WG_ERASE2:
			if (open == ARK_WG_ERASE1 && ark_wg_area_on(g, area))
				return ARK_WG_SEND;
			break;
		}
	}
	g->refused++;
	return ARK_WG_DROP;
}

/* An address byte: collected for a held command, else sent unless its command was dropped. */
static int ark_wg_addr(struct ark_wguard *g, unsigned char a, bool cmd_dropped)
{
	if (g->pending) {
		if (g->naddr < sizeof(g->addr))
			g->addr[g->naddr++] = a;
		else
			g->overflow = true;
		return ARK_WG_HOLD;
	}
	return cmd_dropped ? ARK_WG_DROP : ARK_WG_SEND;
}

/*
 * The address phase of a held command ended. Returns the command to send
 * now (followed by g->naddr bytes of g->addr), or 0 if it is refused.
 */
static unsigned char ark_wg_release(struct ark_wguard *g)
{
	unsigned char cmd = g->pending;
	unsigned int ccyc, row = 0, col = 0, i;
	int area;

	g->pending = 0;
	if (!cmd)
		return 0;
	ccyc = cmd == ARK_WG_SEQIN ? 2 : 0;
	if ((!g->enabled && !g->addon_enabled) || g->overflow || g->naddr != ccyc + g->row_cycles)
		goto refuse;
	for (i = 0; i < g->row_cycles; i++)
		row |= (unsigned int)g->addr[ccyc + i] << (8 * i);
	area = ark_wg_row_area(g, row);
	if (area == ARK_WG_NONE)
		goto refuse;
	if (cmd == ARK_WG_SEQIN) {
		col = g->addr[0] | (unsigned int)g->addr[1] << 8;
		if (col != 0 && col != g->page_size)
			goto refuse;
	} else if (row % g->pages_per_block) {
		goto refuse;
	}
	g->open = cmd;
	g->open_area = area;
	g->column = col;
	g->data_bytes = 0;
	return cmd;
refuse:
	g->refused++;
	return 0;
}

/* Data out of len bytes. */
static bool ark_wg_data(struct ark_wguard *g, unsigned int len)
{
	if (g->open != ARK_WG_SEQIN || !ark_wg_area_on(g, g->open_area) || len % 4 ||
	    g->data_bytes + len > g->page_size + g->oob_size - g->column) {
		g->refused++;
		return false;
	}
	g->data_bytes += len;
	return true;
}

/*
 * The OOB of a page programmed with ECC: the caller's OOB (0xff where it
 * gave none) with the two 13-byte codes at 3 and 16, as stock's write path
 * leaves them (it copies 16 bytes per step at 3 + 13 * step, the second
 * copy overwriting the spill of the first). OOB 29..31, where stock spills
 * the unused top of the second step's fourth result word, are set to 0xff:
 * what every page U-Boot or stock wrote on this unit holds there.
 */
static void ark_wg_oob_ecc(unsigned char *oob, const unsigned char ecc[2][16])
{
	unsigned int i, j;

	for (i = 0; i < 2; i++)
		for (j = 0; j < 13; j++)
			oob[3 + 13 * i + j] = ecc[i][j];
	for (i = 29; i < 32; i++)
		oob[i] = 0xff;
}
/* ARK-WGUARD-END */

/* ---- read timing (host-tested: nand/read-timing-test.sh compiles this block) ---- */
/* ARK-RTIMING-BEGIN */
/*
 * NAND_CR bits 19:16 are RD_TRP and 15:12 RD_TREH (names from the chip
 * maker's U-Boot header); stock leaves both at 15. Measured on the unit on
 * 2026-12-17 (research/nand-read-timing-20261217.md): reads were clean down
 * to 4,3, and a page takes 311 us at 5,4 against 597 us at 15,15.
 *
 * The rules this block keeps:
 *  - NAND_CR is written only if it held exactly the stock value at probe and
 *    a timing other than stock was asked for, and then only its two read
 *    fields change (read-modify-write; the write fields, the chip select and
 *    everything else stay as they are at that moment);
 *  - the fast timing is in force only during an ECC page read
 *    (ark_rt_read); at rest NAND_CR holds the read fields found at probe. So
 *    raw reads, OOB reads (the bad-block scan), status, ID, reset, program,
 *    erase and the read-back after a program all run at the stock timing;
 *  - it is switched on only after a self-check: some non-blank pages read at
 *    the stock timing and again at the fast timing must give the same data and
 *    OOB, no uncorrectable step, no timeout and no more corrected bits;
 *  - an ECC page read at the fast timing that ends in an uncorrectable step, a
 *    timeout or any error switches it off for the rest of the boot, and the
 *    page is read again at the stock timing; only that second result reaches
 *    the caller (and the counters);
 *  - a page that looks erased at the fast timing is read again at the stock
 *    timing, whose result is returned: data sampled before the chip drives the
 *    bus could read as all 0xff, which the erased-chunk check would accept. If
 *    the stock read finds fewer erased steps, that is a failed fast read too.
 * What the decoder calls clean or corrects is trusted, as at the stock timing.
 *
 * The read delay (read_delay, "onfi" built in, "stock" as a module): the
 * legacy core waits chip->legacy.chip_delay (stock 65 us) after the read
 * command 30h and then the data is clocked out, with no look at the chip.
 * Inside the fast timing, and only there, the delay may be the chip's own
 * ONFI tR plus 10 us. The danger is not a bad ECC verdict but a GOOD one: a
 * transfer started before the chip has loaded the page into its register
 * returns what the register still holds, normally the PREVIOUS page, with
 * valid ECC. Rules:
 *  - only for the chip this unit has (READID 01 f1 80 1d), only with an ONFI
 *    tR from 1 to 25 us, only with the stock 65 us delay and rb_poll=0;
 *  - the ready bit must have shown itself during the timing self-check: at
 *    1 us after 30h it says busy, and it says ready within ONFI tR + 5 us
 *    (that self-check still transfers the data no earlier than 65 us);
 *  - a second self-check runs the production setting (fast timing, short
 *    delay) on PAIRS of different pages: page A at stock, page B at stock,
 *    then A short and B short, so that each short read follows a read of a
 *    page whose every 1024-byte step differs from it. A transfer that comes
 *    too early returns the other page and differs from the reference. Reading
 *    the same page twice would not show it (the register would already hold
 *    the right data), nor would two pages with an equal step;
 *  - at run time the ready bit is read once after the short delay; busy
 *    means the read failed: wait the stock delay, then the fallback below;
 *  - every failure of a short read ends the fast timing and the short delay
 *    for the rest of the boot (the same fallback as the timing's), the page
 *    is read again at the stock timing and 65 us;
 *  - at rest the delay is the stock 65 us: raw reads, OOB reads (the
 *    bad-block scan), reset, program, erase and the read-back after a program
 *    never see the short delay.
 * What this cannot see: a chip that becomes slower than its ONFI tR + 10 us
 * after the probe (heat, wear) while the ready bit wrongly says ready at the
 * same time; both would have to fail. And the self-check proves the delay at
 * the moment of the probe only; the margin over the rest of the temperature
 * range rests on the chip's own tR, which is its worst case.
 */
#define ARK_CR_RD_MASK		0x000ff000u
#define ARK_CR_RD(trp, treh)	((u32)(trp) << 16 | (u32)(treh) << 12)
#define ARK_RT_STOCK_TRP	15
#define ARK_RT_STOCK_TREH	15
#define ARK_RT_MIN_TRP		4	/* the fastest step measured clean on the unit */
#define ARK_RT_MIN_TREH		3
#define ARK_RT_CHECK_PAGES	4	/* non-blank pages the self-check compares */
#define ARK_RT_STOCK_DELAY_US	65	/* stock chip->chip_delay */
#define ARK_RT_DELAY_MARGIN_US	10	/* short delay = ONFI tR + this */
#define ARK_RT_RB_SLACK_US	5	/* ready seen at most ONFI tR + this after the command */
#define ARK_RT_TR_MAX_US	25	/* the longest ONFI tR accepted */
/* a fast read whose worst step corrected this many bits is read again at stock */
#define ARK_RT_FLIP_RECHECK	2
/* a programmed page may read back with this many corrected bits in its worst step (the code corrects 7) */
#define ARK_RT_VERIFY_FLIPS	3
#define ARK_RT_REQ		0x10000u	/* a run-time read_timing request: | trp << 8 | treh */
static const u8 ark_rt_delay_id[4] = { 0x01, 0xf1, 0x80, 0x1d };	/* Spansion S34ML01G2 */

/* The outcome of one ECC page read; filled by ark_rt_hw_read. */
struct ark_page_res {
	unsigned int failed;		/* uncorrectable 1024-byte steps */
	unsigned int bitflips;		/* sum over the steps of what each corrected */
	unsigned int data_bits;		/* of these, bits corrected in data */
	unsigned int eccflips;		/* of these, flips located in the ECC bytes */
	unsigned int erased_steps;	/* steps accepted as erased */
	unsigned int erased_bitflips;	/* zero bits in such steps */
	unsigned int max_bitflips;	/* worst step */
	bool dirty;			/* any step not clean */
	bool timeout;			/* a wait expired */
	bool not_ready;			/* ARK_RD_SHORT: the ready bit said busy after the delay */
	bool rb_busy;			/* ARK_RD_MEASURE: busy 1 us after the command */
	bool rb_late;			/* ARK_RD_MEASURE: not ready within the stock delay */
	unsigned int ready_us;		/* ARK_RD_MEASURE: command to ready, an upper bound */
};

/* The delay after the read command, as the hardware side applies it. */
enum {
	ARK_RD_STOCK,	/* chip_delay 65 us (at rest) */
	ARK_RD_MEASURE,	/* self-check: look at the ready bit, data no earlier than 65 us */
	ARK_RD_SHORT,	/* ONFI tR + 10 us, then the ready bit must say ready */
};

enum {
	ARK_DL_STOCK,		/* read_delay=stock */
	ARK_DL_CHIP,		/* not the chip with READID 01 f1 80 1d */
	ARK_DL_ONFI,		/* no ONFI tR, or longer than 25 us */
	ARK_DL_SETUP,		/* rb_poll=1 or chip_delay_us not 65 */
	ARK_DL_PENDING,		/* self-checks not run */
	ARK_DL_NO_FAST,		/* the fast timing is not on */
	ARK_DL_RB_UNPROVEN,	/* the ready bit did not behave during the timing self-check */
	ARK_DL_CHECK_FAILED,	/* the pair self-check found a difference */
	ARK_DL_INCONCLUSIVE,	/* too few page pairs */
	ARK_DL_SHORT,		/* short delay for ECC page reads at the fast timing */
	ARK_DL_FELL_BACK,	/* ended with the fast timing's fallback */
};

enum {
	ARK_RT_STOCK,		/* read_timing=stock: NAND_CR is never written */
	ARK_RT_CR_UNEXPECTED,	/* NAND_CR was not the stock value at probe: left alone */
	ARK_RT_PENDING,		/* self-check not run */
	ARK_RT_CHECK_FAILED,	/* the self-check found a difference: stock */
	ARK_RT_INCONCLUSIVE,	/* too few pages to compare: stock */
	ARK_RT_FAST,		/* fast timing for ECC page reads */
	ARK_RT_FELL_BACK,	/* a read at the fast timing failed: stock until reboot */
	ARK_RT_OFF_ASKED,	/* read_timing=stock written at run time: stock, may come back */
};

struct ark_rt {
	unsigned int trp, treh;	/* asked for */
	u32 probe_cr;		/* NAND_CR at probe */
	u32 stock_bits;		/* its read fields */
	u32 fast_bits;		/* the read fields of the fast timing */
	int state;
	bool fast;		/* ECC page reads use fast_bits */
	unsigned int sc_compared, sc_blank, sc_skipped;
	int sc_page;		/* the page that failed the self-check, or -1 */
	const char *sc_why;
	unsigned int fallbacks;	/* 0 or 1: a fallback is final */
	int fallback_page;	/* the page that caused it, or -1 */
	int fallback_ret;	/* the fast read's return value */
	unsigned int fallback_failed;	/* and its uncorrectable steps */
	unsigned long long fast_pages;	/* ECC page reads at the fast timing */
	unsigned int cr_writes;	/* writes to NAND_CR by this block */
	/* the word copy (read_burst) */
	bool burst;		/* asked for: fast reads copy with readsl */
	bool burst_now;		/* in force: set and cleared with the fast read fields */
	unsigned long long burst_pages;	/* ECC page reads copied with readsl */
	bool burst_proven;	/* the passed self-check ran with burst */
	/* run time: requests from the parameters, applied by the next ECC page read */
	unsigned int req_timing;	/* 0, or ARK_RT_REQ | trp << 8 | treh (15,15: stock) */
	unsigned int req_burst;		/* 0, 1 off, 2 on */
	int ok_pages[ARK_RT_CHECK_PAGES];	/* the pages the probe self-check compared */
	unsigned int p_trp, p_treh;	/* the fastest timing a self-check passed this boot */
	u8 *scratch;		/* 2 x (page + OOB) for a run-time self-check, or NULL */
	unsigned int requests, refused, rechecks;	/* run-time requests; flip re-reads at stock */
	const char *fallback_why;	/* what ended the fast timing */
	char note[160];		/* one line for the driver to log after the read, or "" */
	bool note_off;		/* that line says the fast timing ended */
	/* the read delay */
	int dstate;
	int delay_mode;		/* ARK_RD_*, in force in the hardware */
	unsigned int stock_us, short_us, onfi_tr;
	bool short_on;		/* ECC page reads at the fast timing use the short delay */
	unsigned int rb_reads, rb_busy, rb_late, rb_ready_max_us;	/* timing self-check */
	unsigned int dc_compared, dc_blank, dc_skipped, dc_similar;	/* pair self-check */
	int dc_page;		/* the page that failed the pair self-check, or -1 */
	const char *dc_why;
	unsigned long long short_pages;	/* ECC page reads with the short delay */
	unsigned int delay_writes;	/* changes of the delay by this block */
};

/*
 * The self-check candidates: pages that exist on every installed unit and
 * are written in the stock format. mtd5 "kernel" (0x1a0000, page 832) holds
 * the installed zImage (the installer always writes it); mtd1 "U-boot"
 * (0x20000, page 64) the boot loader, never written by Linux. The first pages
 * of the first two blocks of each, alternating; blank pages and pages in bad
 * blocks are skipped. At most 4 are compared, about 1 ms each.
 */
static const int ark_rt_check_pages[] = {
	832, 64, 833, 65, 834, 66, 835, 67,
	896, 128, 897, 129, 898, 130, 899, 131,
};

/* The hardware side: defined by the driver (and by the host test's simulator). */
static u32 ark_rt_hw_cr_read(struct ark_rt *rt);
static void ark_rt_hw_cr_write(struct ark_rt *rt, u32 v);
/* One ECC page read at the timing in force; oob NULL: the caller needs no OOB. */
static int ark_rt_hw_read(struct ark_rt *rt, u8 *buf, u8 *oob, int page, struct ark_page_res *r);
/* The page lies in a block the bad-block table calls good. */
static bool ark_rt_hw_usable(struct ark_rt *rt, int page);
/* The delay after the read command for the reads that follow (ARK_RD_*). */
static void ark_rt_hw_delay(struct ark_rt *rt, int mode);
/* Read a request slot and clear it, atomically against the parameter's writer. */
static unsigned int ark_rt_hw_take(unsigned int *slot);

static int ark_rt_parse_uint(const char **p, unsigned int *v)
{
	unsigned int n = 0, d = 0;

	while (**p >= '0' && **p <= '9' && d < 3) {
		n = n * 10 + (unsigned int)(**p - '0');
		(*p)++;
		d++;
	}
	if (!d || (**p >= '0' && **p <= '9'))
		return -EINVAL;
	*v = n;
	return 0;
}

/*
 * The read_timing parameter: "stock" (15,15) or "TRP,TREH", each from the
 * measured floor 4,3 up to 15; one trailing newline is accepted.
 */
static int ark_rt_parse(const char *s, unsigned int *trp, unsigned int *treh)
{
	const char *p = s;
	unsigned int a, b;

	if (!strcmp(s, "stock") || !strcmp(s, "stock\n")) {
		*trp = ARK_RT_STOCK_TRP;
		*treh = ARK_RT_STOCK_TREH;
		return 0;
	}
	if (ark_rt_parse_uint(&p, &a) || *p++ != ',' || ark_rt_parse_uint(&p, &b))
		return -EINVAL;
	if (*p == '\n')
		p++;
	if (*p || a > ARK_RT_STOCK_TRP || b > ARK_RT_STOCK_TREH || a < ARK_RT_MIN_TRP ||
	    b < ARK_RT_MIN_TREH)
		return -EINVAL;
	*trp = a;
	*treh = b;
	return 0;
}

/* At probe, with NAND_CR as read then. Writes nothing. */
static void ark_rt_init(struct ark_rt *rt, u32 cr, unsigned int trp, unsigned int treh)
{
	rt->trp = trp;
	rt->treh = treh;
	rt->probe_cr = cr;
	rt->stock_bits = cr & ARK_CR_RD_MASK;
	rt->fast_bits = ARK_CR_RD(trp, treh) & ARK_CR_RD_MASK;
	rt->fast = false;
	rt->sc_page = -1;
	rt->sc_why = NULL;
	rt->fallback_page = -1;
	rt->dstate = ARK_DL_STOCK;
	rt->delay_mode = ARK_RD_STOCK;
	rt->stock_us = ARK_RT_STOCK_DELAY_US;
	rt->dc_page = -1;
	if (trp == ARK_RT_STOCK_TRP && treh == ARK_RT_STOCK_TREH)
		rt->state = ARK_RT_STOCK;
	else if (cr != ARK_NAND_CR_STOCK)
		rt->state = ARK_RT_CR_UNEXPECTED;
	else
		rt->state = ARK_RT_PENDING;
}

/*
 * The read delay, after nand_scan (ONFI parameters known) and before the
 * self-checks. asked: read_delay=onfi. Decides only whether the self-checks
 * may try it; changes nothing in the hardware.
 */
static void ark_rt_delay_init(struct ark_rt *rt, bool asked, const u8 *id, unsigned int onfi_tr,
			      unsigned int stock_us, bool rb_poll)
{
	rt->stock_us = stock_us;
	rt->onfi_tr = onfi_tr;
	rt->short_us = 0;
	if (!asked)
		rt->dstate = ARK_DL_STOCK;
	else if (memcmp(id, ark_rt_delay_id, sizeof(ark_rt_delay_id)))
		rt->dstate = ARK_DL_CHIP;
	else if (!onfi_tr || onfi_tr > ARK_RT_TR_MAX_US)
		rt->dstate = ARK_DL_ONFI;
	else if (rb_poll || stock_us != ARK_RT_STOCK_DELAY_US)
		rt->dstate = ARK_DL_SETUP;
	else
		rt->dstate = ARK_DL_PENDING;
	if (rt->dstate == ARK_DL_PENDING)
		rt->short_us = onfi_tr + ARK_RT_DELAY_MARGIN_US;
}

static void ark_rt_delay(struct ark_rt *rt, int mode)
{
	if (mode == rt->delay_mode)
		return;
	ark_rt_hw_delay(rt, mode);
	rt->delay_mode = mode;
	rt->delay_writes++;
}

/* NAND_CR may be written at all (exact stock value at probe, a fast timing asked for). */
static bool ark_rt_may_write(const struct ark_rt *rt)
{
	return rt->state != ARK_RT_STOCK && rt->state != ARK_RT_CR_UNEXPECTED;
}

/*
 * The fast or the stock read fields into NAND_CR; nothing else changes. The
 * delay follows: short only with the fast fields and the short delay on.
 */
static void ark_rt_set(struct ark_rt *rt, bool fast)
{
	u32 v, w;

	ark_rt_delay(rt, fast && rt->short_on ? ARK_RD_SHORT : ARK_RD_STOCK);
	rt->burst_now = fast && rt->burst && ark_rt_may_write(rt);
	if (!ark_rt_may_write(rt))
		return;
	v = ark_rt_hw_cr_read(rt);
	w = (v & ~ARK_CR_RD_MASK) | (fast ? rt->fast_bits : rt->stock_bits);
	if (w != v) {
		ark_rt_hw_cr_write(rt, w);
		rt->cr_writes++;
	}
}

static bool ark_rt_blank(const u8 *data)
{
	unsigned int i;

	for (i = 0; i < ARK_PAGE_SIZE; i++)
		if (data[i] != 0xff)
			return false;
	return true;
}

/*
 * The self-check, once, before the fast timing is used: up to n candidate
 * pages; for each usable, non-blank page that reads at the stock timing
 * without an uncorrectable step, read it again at the fast timing and
 * compare. ARK_RT_CHECK_PAGES equal pages switch the fast timing on; one
 * difference, or too few pages, leave the stock timing. a and b: page + OOB.
 */
static void ark_rt_selfcheck(struct ark_rt *rt, const int *pages, unsigned int n, u8 *a, u8 *b)
{
	struct ark_page_res ra, rb;
	const char *why;
	unsigned int i;
	int ret, page;

	if (rt->state != ARK_RT_PENDING)
		return;
	for (i = 0; i < n && rt->sc_compared < ARK_RT_CHECK_PAGES; i++) {
		page = pages[i];
		if (!ark_rt_hw_usable(rt, page)) {
			rt->sc_skipped++;
			continue;
		}
		ark_rt_set(rt, false);
		ret = ark_rt_hw_read(rt, a, a + ARK_PAGE_SIZE, page, &ra);
		if (ret < 0 || ra.failed || ra.timeout) {
			rt->sc_skipped++;
			continue;
		}
		if (ark_rt_blank(a)) {
			rt->sc_blank++;
			continue;
		}
		ark_rt_set(rt, true);
		if (rt->dstate == ARK_DL_PENDING)
			ark_rt_delay(rt, ARK_RD_MEASURE);
		ret = ark_rt_hw_read(rt, b, b + ARK_PAGE_SIZE, page, &rb);
		ark_rt_set(rt, false);
		if (rt->dstate == ARK_DL_PENDING && ret >= 0 && !rb.timeout) {
			rt->rb_reads++;
			rt->rb_busy += rb.rb_busy;
			rt->rb_late += rb.rb_late;
			if (rb.ready_us > rt->rb_ready_max_us)
				rt->rb_ready_max_us = rb.ready_us;
		}
		why = NULL;
		if (ret < 0 || rb.timeout)
			why = "read error or timeout";
		else if (rb.failed)
			why = "uncorrectable step";
		else if (rb.bitflips > ra.bitflips)
			why = "more corrected bits";
		else if (memcmp(a, b, ARK_PAGE_SIZE + ARK_OOB_SIZE))
			why = "different data";
		if (why) {
			rt->state = ARK_RT_CHECK_FAILED;
			rt->sc_page = page;
			rt->sc_why = why;
			return;
		}
		rt->ok_pages[rt->sc_compared++] = page;
	}
	if (rt->sc_compared < ARK_RT_CHECK_PAGES) {
		rt->state = ARK_RT_INCONCLUSIVE;
		rt->sc_why = "too few non-blank pages";
		return;
	}
	rt->state = ARK_RT_FAST;
	rt->fast = true;
	rt->p_trp = rt->trp;
	rt->p_treh = rt->treh;
	rt->burst_proven = rt->burst;
}

/* Every 1024-byte data step of a differs from the same step of b. */
static bool ark_rt_steps_differ(const u8 *a, const u8 *b)
{
	return memcmp(a, b, ARK_PAGE_SIZE / 2) && memcmp(a + ARK_PAGE_SIZE / 2, b + ARK_PAGE_SIZE / 2,
							ARK_PAGE_SIZE / 2);
}

/* One read with the short delay for the pair self-check; NULL or why it failed. */
static const char *ark_rt_delay_try(struct ark_rt *rt, int page, const u8 *ref,
				    const struct ark_page_res *rref, u8 *c)
{
	struct ark_page_res r;
	int ret;

	ark_rt_set(rt, true);
	ret = ark_rt_hw_read(rt, c, c + ARK_PAGE_SIZE, page, &r);
	ark_rt_set(rt, false);
	if (ret < 0 || r.timeout || r.not_ready)
		return "read error, timeout or not ready";
	if (r.failed)
		return "uncorrectable step";
	if (r.bitflips > rref->bitflips)
		return "more corrected bits";
	if (memcmp(ref, c, ARK_PAGE_SIZE + ARK_OOB_SIZE))
		return "different data";
	return NULL;
}

/*
 * The read delay's self-check, after the timing's: the ready bit must have
 * shown busy and then ready in every fast read of that check; then pairs of
 * usable, non-blank pages A, B whose data steps all differ are read at the
 * stock timing (A, then B) and with the production setting (A, then B), and
 * must be equal. ARK_RT_CHECK_PAGES pages (two pairs) switch the short delay
 * on. Failing leaves the delay at stock and the fast timing as it is.
 * a, b, c: page + OOB.
 */
static void ark_rt_delaycheck(struct ark_rt *rt, const int *pages, unsigned int n, u8 *a, u8 *b, u8 *c)
{
	struct ark_page_res ra = { 0 }, rb = { 0 }, r;
	const char *why;
	unsigned int i;
	int ret, page, pa = -1;

	if (rt->dstate != ARK_DL_PENDING)
		return;
	if (rt->state != ARK_RT_FAST) {
		rt->dstate = ARK_DL_NO_FAST;
		return;
	}
	if (rt->rb_reads < ARK_RT_CHECK_PAGES || rt->rb_busy != rt->rb_reads || rt->rb_late ||
	    rt->rb_ready_max_us > rt->onfi_tr + ARK_RT_RB_SLACK_US) {
		rt->dstate = ARK_DL_RB_UNPROVEN;
		return;
	}
	rt->short_on = true;	/* in force only between ark_rt_set(rt, true) and (rt, false) */
	for (i = 0; i < n && rt->dc_compared < ARK_RT_CHECK_PAGES; i++) {
		page = pages[i];
		if (!ark_rt_hw_usable(rt, page)) {
			rt->dc_skipped++;
			continue;
		}
		ark_rt_set(rt, false);
		ret = ark_rt_hw_read(rt, pa < 0 ? a : b, (pa < 0 ? a : b) + ARK_PAGE_SIZE, page, &r);
		if (ret < 0 || r.failed || r.timeout) {
			rt->dc_skipped++;
			continue;
		}
		if (ark_rt_blank(pa < 0 ? a : b)) {
			rt->dc_blank++;
			continue;
		}
		if (pa < 0) {
			pa = page;
			ra = r;
			continue;
		}
		if (!ark_rt_steps_differ(a, b)) {
			rt->dc_similar++;
			continue;
		}
		rb = r;
		/* the register holds page; A now must not come back as B, then B not as A */
		why = ark_rt_delay_try(rt, pa, a, &ra, c);
		if (why) {
			page = pa;
		} else {
			rt->dc_compared++;
			why = ark_rt_delay_try(rt, page, b, &rb, c);
		}
		if (why) {
			rt->short_on = false;
			rt->dstate = ARK_DL_CHECK_FAILED;
			rt->dc_page = page;
			rt->dc_why = why;
			return;
		}
		rt->dc_compared++;
		pa = -1;
	}
	if (rt->dc_compared < ARK_RT_CHECK_PAGES) {
		rt->short_on = false;
		rt->dstate = ARK_DL_INCONCLUSIVE;
		rt->dc_why = "too few page pairs";
		return;
	}
	rt->dstate = ARK_DL_SHORT;
}

/* The fast timing ends for the rest of the boot; the driver logs rt->note once. */
static void ark_rt_end(struct ark_rt *rt, int state, const char *why)
{
	rt->fast = false;
	rt->state = state;
	rt->fallback_why = why;
	if (rt->short_on) {
		rt->short_on = false;
		rt->dstate = ARK_DL_FELL_BACK;
	}
}

/*
 * A run-time self-check of the timing trp,treh on the pages the probe's
 * self-check compared (their blocks were good then; mtd5 and mtd1 are never
 * written by Linux), with the stock delay; the word copy as asked. NULL, or
 * why it failed (*page names the page).
 */
static const char *ark_rt_recheck(struct ark_rt *rt, int *page)
{
	u8 *a = rt->scratch, *b = rt->scratch + ARK_PAGE_SIZE + ARK_OOB_SIZE;
	struct ark_page_res ra, rb;
	bool short_on = rt->short_on;
	const char *why = NULL;
	unsigned int i;
	int ret;

	rt->short_on = false;
	for (i = 0; i < ARK_RT_CHECK_PAGES && !why; i++) {
		*page = rt->ok_pages[i];
		ark_rt_set(rt, false);
		ret = ark_rt_hw_read(rt, a, a + ARK_PAGE_SIZE, *page, &ra);
		if (ret < 0 || ra.failed || ra.timeout) {
			why = "the page no longer reads at stock";
			break;
		}
		ark_rt_set(rt, true);
		ret = ark_rt_hw_read(rt, b, b + ARK_PAGE_SIZE, *page, &rb);
		ark_rt_set(rt, false);
		if (ret < 0 || rb.timeout)
			why = "read error or timeout";
		else if (rb.failed)
			why = "uncorrectable step";
		else if (rb.bitflips > ra.bitflips)
			why = "more corrected bits";
		else if (memcmp(a, b, ARK_PAGE_SIZE + ARK_OOB_SIZE))
			why = "different data";
	}
	rt->short_on = short_on;
	return why;
}

/*
 * A read_timing written at run time (req: ARK_RT_REQ | trp << 8 | treh), for
 * an A/B on the unit and as an instant way back. Applied here, by the next
 * ECC page read, which holds the chip. "stock": the fast timing off (it may
 * be switched on again). A timing at least as slow in both fields as one a
 * self-check passed this boot: on at once. A faster one: on only after a
 * self-check on the probe's pages; a failure there is a fallback, stock until
 * reboot. Refused after a fallback or a failed or missing probe self-check.
 */
static void ark_rt_take_timing(struct ark_rt *rt, unsigned int req)
{
	unsigned int trp = (req >> 8) & 0xff, treh = req & 0xff;
	const char *why;
	int page = -1;

	rt->requests++;
	if (trp == ARK_RT_STOCK_TRP && treh == ARK_RT_STOCK_TREH) {
		if (rt->state == ARK_RT_FAST) {
			rt->fast = false;
			rt->state = ARK_RT_OFF_ASKED;
			rt->fallback_why = "asked (read_timing=stock)";
			snprintf(rt->note, sizeof(rt->note), "asked (read_timing=stock); stock 15,15 until asked again");
			rt->note_off = true;
		}
		return;
	}
	if (rt->state != ARK_RT_FAST && rt->state != ARK_RT_OFF_ASKED) {
		rt->refused++;
		snprintf(rt->note, sizeof(rt->note), "read_timing %u,%u refused at run time: the fast timing is out for this boot",
			 trp, treh);
		rt->note_off = false;
		return;
	}
	rt->trp = trp;
	rt->treh = treh;
	rt->fast_bits = ARK_CR_RD(trp, treh) & ARK_CR_RD_MASK;
	if (trp >= rt->p_trp && treh >= rt->p_treh) {
		rt->fast = true;
		rt->state = ARK_RT_FAST;
		snprintf(rt->note, sizeof(rt->note), "read timing %u,%u from now (run time; a self-check passed at %u,%u)",
			 trp, treh, rt->p_trp, rt->p_treh);
		rt->note_off = false;
		return;
	}
	why = rt->scratch ? ark_rt_recheck(rt, &page) : "no buffer for the self-check";
	if (why) {
		rt->sc_page = page;
		rt->sc_why = why;
		ark_rt_end(rt, ARK_RT_CHECK_FAILED, why);
		snprintf(rt->note, sizeof(rt->note), "self-check at %u,%u (run time): %s, page %d; stock 15,15 until reboot",
			 trp, treh, why, page);
		rt->note_off = true;
		return;
	}
	rt->p_trp = trp;
	rt->p_treh = treh;
	rt->burst_proven = rt->burst_proven || rt->burst;
	rt->fast = true;
	rt->state = ARK_RT_FAST;
	snprintf(rt->note, sizeof(rt->note), "read timing %u,%u from now (run time; self-check: %u pages equal)",
		 trp, treh, ARK_RT_CHECK_PAGES);
	rt->note_off = false;
}

/* read_burst written at run time (1 off, 2 on): on only if a self-check passed with it. */
static void ark_rt_take_burst(struct ark_rt *rt, unsigned int req)
{
	rt->requests++;
	if (req == 1) {
		rt->burst = false;
		return;
	}
	if (rt->burst_proven) {
		rt->burst = true;
		return;
	}
	rt->refused++;
	snprintf(rt->note, sizeof(rt->note), "read_burst=1 refused at run time: no self-check passed with it this boot");
	rt->note_off = false;
}

/*
 * An ECC page read for the MTD core. At the fast timing: an uncorrectable
 * step, a timeout or any error ends the fast timing for this boot, and the
 * page is read again at the stock timing; *fell_back says so. A page with an
 * erased step, or whose worst step corrected ARK_RT_FLIP_RECHECK or more bits,
 * is read again at stock too, and ends the fast timing only if the stock read
 * finds fewer erased steps or fewer corrected bits. With the short delay, the
 * ready bit seen busy after it is a failed read too. *r always describes the
 * read whose result is returned. Run-time requests are taken first.
 */
static int ark_rt_read(struct ark_rt *rt, u8 *buf, u8 *oob, int page, struct ark_page_res *r,
		       bool *fell_back)
{
	unsigned int erased, failed, flips, worst, req;
	const char *why;
	int ret, fast_ret;

	*fell_back = false;
	req = ark_rt_hw_take(&rt->req_burst);
	if (req)
		ark_rt_take_burst(rt, req);
	req = ark_rt_hw_take(&rt->req_timing);
	if (req)
		ark_rt_take_timing(rt, req);
	if (!rt->fast)
		return ark_rt_hw_read(rt, buf, oob, page, r);
	ark_rt_set(rt, true);
	fast_ret = ark_rt_hw_read(rt, buf, oob, page, r);
	ark_rt_set(rt, false);
	rt->fast_pages++;
	if (rt->short_on)
		rt->short_pages++;
	if (rt->burst)
		rt->burst_pages++;
	erased = r->erased_steps;
	failed = r->failed;
	flips = r->bitflips;
	worst = r->max_bitflips;
	if (fast_ret >= 0 && !failed && !r->timeout && !r->not_ready) {
		if (!erased && worst < ARK_RT_FLIP_RECHECK)
			return fast_ret;
		if (worst >= ARK_RT_FLIP_RECHECK)
			rt->rechecks++;
		ret = ark_rt_hw_read(rt, buf, oob, page, r);
		if (ret < 0)
			return ret;
		if (erased && r->erased_steps < erased)
			why = "erased only at the fast timing";
		else if (worst >= ARK_RT_FLIP_RECHECK && r->bitflips < flips)
			why = "more corrected bits than at stock";
		else
			return ret;
	} else {
		why = r->not_ready ? "not ready after the short delay" :
		      r->timeout || fast_ret == -ETIMEDOUT ? "decoder timeout" :
		      failed ? "uncorrectable step" : "read error";
		ret = ark_rt_hw_read(rt, buf, oob, page, r);
	}
	ark_rt_end(rt, ARK_RT_FELL_BACK, why);
	rt->fallbacks++;
	rt->fallback_page = page;
	rt->fallback_ret = fast_ret;
	rt->fallback_failed = failed;
	snprintf(rt->note, sizeof(rt->note), "page %d: %s at %u,%u (ret %d, %u uncorrectable, %u corrected); stock 15,15 until reboot",
		 page, why, rt->trp, rt->treh, fast_ret, failed, flips);
	rt->note_off = true;
	*fell_back = true;
	return ret;
}

/* A read at the stock timing whatever is in force otherwise (the read-back after a program). */
static int ark_rt_read_stock(struct ark_rt *rt, u8 *buf, u8 *oob, int page, struct ark_page_res *r)
{
	ark_rt_set(rt, false);
	return ark_rt_hw_read(rt, buf, oob, page, r);
}

/*
 * The verdict on a programmed page read back (ark_rt_read_stock): it decodes
 * (no uncorrectable step, at most ARK_RT_VERIFY_FLIPS corrected bits in one)
 * and equals what was sent. A wrong format does not get that far; a few weak
 * bits are wear, which the code is there for, and UBI moves such data in time.
 */
static bool ark_rt_verify_ok(int ret, const struct ark_page_res *r, const u8 *got, const u8 *sent)
{
	return ret >= 0 && !r->failed && !r->timeout && r->max_bitflips <= ARK_RT_VERIFY_FLIPS &&
	       !memcmp(got, sent, ARK_PAGE_SIZE);
}

/*
 * 4.19 ark_nfc_read_buf with USE_DATA_INTERFACE: 32-bit words from NAND_DATA,
 * little-endian in memory; a trailing partial word costs one more word read
 * (a 13-byte ECC read clocks 16 bytes out of the chip, as stock does). The
 * same reads in the same order whatever the destination; an aligned
 * destination gets one word store per word instead of four byte stores.
 */
static void ark_read_words(const void __iomem *data, u8 *buf, int len)
{
	u32 w;
	int i;

	if (IS_ALIGNED((unsigned long)buf, 4)) {
		for (; len >= 4; len -= 4, buf += 4)
			*(__le32 *)buf = cpu_to_le32(readl(data));
	} else {
		for (; len >= 4; len -= 4, buf += 4) {
			w = readl(data);
			buf[0] = w;
			buf[1] = w >> 8;
			buf[2] = w >> 16;
			buf[3] = w >> 24;
		}
	}
	if (len > 0) {
		w = readl(data);
		for (i = 0; i < len; i++, w >>= 8)
			buf[i] = w;
	}
}

/*
 * The word copy of a fast ECC page read (read_burst): the same register reads,
 * in the same order and number, as ark_read_words, but through readsl
 * (__raw_readsl), without the read barrier readl puts after every word. On
 * this kernel (ARMv7, ARM_DMA_MEM_BUFFERABLE) that barrier is a DSB: 520 per
 * page. Loads from one Device register keep their program order and count
 * without it; the barrier exists to order device reads before later reads of
 * DMA buffers in normal memory, and nothing here uses DMA. One barrier after
 * the copy keeps readl's guarantee for what follows. In force only between
 * ark_rt_set(rt, true) and ark_rt_set(rt, false), so the self-checks compare
 * it with ark_read_words at the stock timing. Little-endian words, as
 * ark_read_words; readsl takes any alignment of buf.
 */
static void ark_read_words_burst(const void __iomem *data, u8 *buf, int len)
{
	if (len >= 4) {
		readsl(data, buf, (unsigned int)len / 4);
		rmb();
		buf += len & ~3;
		len &= 3;
	}
	if (len > 0)
		ark_read_words(data, buf, len);
}

/* The copy of an ECC page read: burst inside a fast read with read_burst, else word by word. */
static void ark_rt_copy(const struct ark_rt *rt, const void __iomem *data, u8 *buf, int len)
{
	if (rt->burst_now)
		ark_read_words_burst(data, buf, len);
	else
		ark_read_words(data, buf, len);
}
/* ARK-RTIMING-END */

static int ark_read_timing_runtime(const char *val);
static int ark_read_burst_runtime(bool on);

/*
 * read_timing: the read timing for ECC page reads, "TRP,TREH" or "stock".
 * The install-nand kernel has the driver built in and a fixed command line:
 * the default is 5,4 there (a step above the fastest one measured clean,
 * 4,3), stock as a module, as state_rw does it. A refused value means stock.
 */
static unsigned int rt_trp = IS_BUILTIN(CONFIG_MTD_NAND_ARK_RO) ? 5 : ARK_RT_STOCK_TRP;
static unsigned int rt_treh = IS_BUILTIN(CONFIG_MTD_NAND_ARK_RO) ? 4 : ARK_RT_STOCK_TREH;

static struct ark_nfc *ark_nfc_live_get(void);

static int ark_read_timing_set(const char *val, const struct kernel_param *kp)
{
	unsigned int trp, treh;

	if (ark_nfc_live_get())
		return ark_read_timing_runtime(val);
	if (ark_rt_parse(val, &trp, &treh)) {
		rt_trp = ARK_RT_STOCK_TRP;
		rt_treh = ARK_RT_STOCK_TREH;
		pr_warn(DRV_NAME ": read_timing=%s refused (stock, or TRP,TREH from 4,3 to 15,15): stock timing\n",
			val);
		return -EINVAL;
	}
	rt_trp = trp;
	rt_treh = treh;
	return 0;
}

static int ark_read_timing_get(char *buf, const struct kernel_param *kp)
{
	if (rt_trp == ARK_RT_STOCK_TRP && rt_treh == ARK_RT_STOCK_TREH)
		return sysfs_emit(buf, "stock\n");
	return sysfs_emit(buf, "%u,%u\n", rt_trp, rt_treh);
}

static const struct kernel_param_ops ark_read_timing_ops = {
	.set = ark_read_timing_set,
	.get = ark_read_timing_get,
};
module_param_cb(read_timing, &ark_read_timing_ops, NULL, 0644);
MODULE_PARM_DESC(read_timing,
		 "read timing RD_TRP,RD_TREH for ECC page reads, 4,3 to 15,15, or stock (15,15); default 5,4 built in, stock as a module. Used only after a self-check at probe; stock for the rest of the boot after any uncorrectable or timed-out read at it. Writable by root at run time (A/B, instant stock): taken by the next ECC page read; a timing faster than one checked this boot is checked first");

/*
 * read_delay: "onfi" (ONFI tR + 10 us after the read command, inside the fast
 * timing only, after its own self-check) or "stock" (65 us). Default onfi
 * built in, stock as a module, as read_timing. A refused value means stock.
 */
static bool rt_delay_onfi = IS_BUILTIN(CONFIG_MTD_NAND_ARK_RO);

static int ark_read_delay_set(const char *val, const struct kernel_param *kp)
{
	if (!strcmp(val, "onfi") || !strcmp(val, "onfi\n")) {
		rt_delay_onfi = true;
		return 0;
	}
	rt_delay_onfi = false;
	if (!strcmp(val, "stock") || !strcmp(val, "stock\n"))
		return 0;
	pr_warn(DRV_NAME ": read_delay=%s refused (onfi or stock): stock delay\n", val);
	return -EINVAL;
}

static int ark_read_delay_get(char *buf, const struct kernel_param *kp)
{
	return sysfs_emit(buf, "%s\n", rt_delay_onfi ? "onfi" : "stock");
}

static const struct kernel_param_ops ark_read_delay_ops = {
	.set = ark_read_delay_set,
	.get = ark_read_delay_get,
};
module_param_cb(read_delay, &ark_read_delay_ops, NULL, 0444);
MODULE_PARM_DESC(read_delay,
		 "delay after the read command for ECC page reads at the fast read timing: onfi (the chip's ONFI tR + 10 us, only for READID 01 f1 80 1d with tR <= 25 us, after a self-check on pairs of different pages, with the ready bit checked after it) or stock (65 us); default onfi built in, stock as a module");

/*
 * read_burst: inside a fast ECC page read (and only there), copy the data
 * with readsl instead of readl per word (see ark_read_words_burst). Off by
 * default: on the car it gained nothing measurable. Switched on by the
 * parameter at boot, it is part of what the read timing's self-check
 * compares, and ends with the fast timing.
 */
static bool rt_burst;

static int ark_read_burst_set(const char *val, const struct kernel_param *kp)
{
	bool on;
	int ret = kstrtobool(val, &on);

	if (ret)
		return ret;
	if (ark_nfc_live_get())
		return ark_read_burst_runtime(on);
	rt_burst = on;
	return 0;
}

static const struct kernel_param_ops ark_read_burst_ops = {
	.set = ark_read_burst_set,
	.get = param_get_bool,
};
module_param_cb(read_burst, &ark_read_burst_ops, &rt_burst, 0644);
MODULE_PARM_DESC(read_burst, "copy fast ECC page reads with readsl (no barrier per word); default off; only with the fast read timing, after its self-check. Writable by root at run time: off at once, on only if a self-check passed with it this boot");

struct ark_nfc_stats {
	u64 pages_read;		/* pages read with ECC */
	u64 corrected_bits;	/* bit flips corrected in data */
	u64 ecc_area_flips;	/* bit flips the decoder located in ECC bytes */
	u64 failed_steps;	/* uncorrectable 1024-byte steps */
	u64 erased_steps;	/* steps accepted as erased */
	u64 erased_bitflips;	/* zero bits found in such steps */
	u64 dirty_pages;	/* pages with at least one non-clean step */
	u64 read_calls;		/* ECC page reads asked for by the MTD core */
	u64 read_ns;		/* time spent in them, fallback re-reads included */
	u32 max_bitflips;	/* worst single step seen */
	u32 timeouts;		/* waits that expired */
	u32 blocked_cmds;	/* opcodes refused by the allow-list or the write guard */
	u32 blocked_data_out;	/* data-out attempts dropped */
	int last_failed_page;
	/* write path (p2000-state only) */
	u64 pages_written;	/* pages programmed with ECC, status OK */
	u64 oob_writes;		/* OOB-only programs (bad-block markers) */
	u64 raw_writes;		/* raw page programs */
	u64 blocks_erased;	/* erase commands with status OK */
	u64 verify_ok;		/* programmed pages read back equal */
	u32 verify_failed;	/* programmed pages that read back different */
	u32 prog_failed;	/* program status FAIL */
	u32 erase_failed;	/* erase status FAIL */
	u32 range_refused;	/* MTD calls outside p2000-state refused */
	u32 enc_tail_nonff;	/* encoder bytes 13..15 that were not ff ff ff */
	u32 last_enc_tail;	/* the last such bytes (step 1), for the record */
	u32 markbad_calls;
	/* of the above, inside p2000-addon */
	u64 addon_pages_written;
	u64 addon_blocks_erased;
	u32 addon_range_refused;	/* MTD calls refused while addon_write was on */
	/* the split decision at probe */
	u32 split_tail_root_blocks;	/* tail blocks with the root image's sequence number */
	u32 split_tail_ubi_blocks;	/* tail blocks with any valid UBI EC header */
	u32 split_tail_unreadable;	/* tail blocks whose first page did not read */
	u32 split_root_seq;		/* image_seq of mtd6's UBI image (0: none found) */
};

struct ark_nfc {
	struct nand_controller controller;
	struct nand_chip chip;
	struct device *dev;
	void __iomem *regs;
	void __iomem *latch;	/* CLE or ALE register, or NULL */
	bool latch_is_cle;
	bool cmd_blocked;
	bool op_refused;	/* something of the current program/erase was refused */
	bool scanned;
	bool registered;
	bool state_off;		/* writing switched off for this boot (verify failure) */
	struct ark_wguard wg;
	int (*core_erase)(struct mtd_info *mtd, struct erase_info *instr);
	int (*core_write_oob)(struct mtd_info *mtd, loff_t to, struct mtd_oob_ops *ops);
	int (*core_markbad)(struct mtd_info *mtd, loff_t ofs);
	struct mtd_info *state_mtd;	/* the p2000-state partition */
	struct mtd_info *addon_mtd;	/* the p2000-addon partition, NULL without the split */
	bool split;			/* rootfs split, p2000-addon registered */
	struct mtd_partition parts[16];	/* the table registered (stock + ours) */
	unsigned int nparts;
	u8 *vbuf;		/* verify read-back: page + OOB */
	struct dentry *dfs;
	struct ark_nfc_stats st;
	struct ark_rt rt;	/* read timing (ARK-RTIMING block) */
	unsigned int rt_check_us;	/* duration of its self-check */
	unsigned int dl_check_us;	/* duration of the read delay's pair self-check */
	u8 id[8];
	u8 onfi_sig[4];
	u32 reg_cr, reg_bch_cr, reg_status, reg_int_mask;	/* at probe */
};

static struct ark_nfc *to_ark_nfc(struct nand_chip *chip)
{
	return container_of(chip, struct ark_nfc, chip);
}

/* ---- command path: read-only allow-list plus the write guard ------------ */

static void ark_nfc_refuse(struct ark_nfc *nfc, const char *what, unsigned int v)
{
	nfc->st.blocked_cmds++;
	nfc->op_refused = true;
	dev_warn_ratelimited(nfc->dev, "refused %s 0x%02x\n", what, v);
}

/* The end of an address phase: send a held SEQIN/ERASE1 with its address, or nothing. */
static void ark_nfc_release(struct ark_nfc *nfc)
{
	struct ark_wguard *g = &nfc->wg;
	unsigned char held = g->pending;
	unsigned char cmd = ark_wg_release(g);
	unsigned int i;

	if (!cmd) {
		ark_nfc_refuse(nfc, "program/erase outside the switched-on area, opcode", held);
		return;
	}
	writeb(cmd, nfc->regs + ARK_NAND_CLE_WR);
	for (i = 0; i < g->naddr; i++)
		writeb(g->addr[i], nfc->regs + ARK_NAND_ALE_WR);
}

/*
 * 4.19 ark_nfc_cmd_ctrl: commands go to CLE_WR, addresses to ALE_WR, one
 * byte each. Added: the allow-list and the write guard. A refused opcode is
 * not sent and the address bytes that follow it are dropped too.
 */
static void ark_nfc_cmd_ctrl(struct nand_chip *chip, int dat, unsigned int ctrl)
{
	struct ark_nfc *nfc = to_ark_nfc(chip);
	int act;

	if (ctrl & NAND_CTRL_CHANGE) {
		if (ctrl & NAND_CLE) {
			nfc->latch = nfc->regs + ARK_NAND_CLE_WR;
			nfc->latch_is_cle = true;
		} else if (ctrl & NAND_ALE) {
			nfc->latch = nfc->regs + ARK_NAND_ALE_WR;
			nfc->latch_is_cle = false;
		} else {
			if (nfc->wg.pending)
				ark_nfc_release(nfc);
			nfc->latch = NULL;
		}
	}

	if (dat == NAND_CMD_NONE)
		return;

	if (!nfc->latch) {
		nfc->st.blocked_data_out++;
		return;
	}

	if (nfc->latch_is_cle) {
		if (dat == NAND_CMD_SEQIN || dat == NAND_CMD_ERASE1)
			nfc->op_refused = false;	/* a new program/erase starts */
		act = ark_wg_cmd(&nfc->wg, dat & 0xff);
		nfc->cmd_blocked = act == ARK_WG_DROP;
		if (act == ARK_WG_DROP) {
			ark_nfc_refuse(nfc, nfc->wg.enabled || nfc->wg.addon_enabled ? "out-of-sequence NAND opcode" :
				       "NAND opcode (read-only)", dat & 0xff);
			return;
		}
		if (act == ARK_WG_HOLD)
			return;
	} else {
		act = ark_wg_addr(&nfc->wg, dat & 0xff, nfc->cmd_blocked);
		if (act != ARK_WG_SEND)
			return;
	}

	writeb(dat, nfc->latch);
}

/* 4.19 ark_nfc_select_chip, one chip only; NAND_CR written only on change. */
static void ark_nfc_select_chip(struct nand_chip *chip, int cs)
{
	struct ark_nfc *nfc = to_ark_nfc(chip);
	u32 cr;

	if (cs < 0) {
		ark_nfc_cmd_ctrl(chip, NAND_CMD_NONE, NAND_CTRL_CHANGE);
		return;
	}
	if (cs != 0)
		return;

	cr = readl(nfc->regs + ARK_NAND_CR);
	if (cr & ARK_NAND_CR_CS_MASK)
		writel(cr & ~ARK_NAND_CR_CS_MASK, nfc->regs + ARK_NAND_CR);
}

static int ark_nfc_dev_ready(struct nand_chip *chip)
{
	struct ark_nfc *nfc = to_ark_nfc(chip);

	return !!(readl(nfc->regs + ARK_BCH_NAND_STATUS) & ARK_NAND_STATUS_RB);
}

/*
 * Bounded wait for the ready bit after a read command, only with rb_poll=1.
 * The core's own wait (nand_wait_ready, 400 ms) only warns; this one fails.
 * The caller counts the timeout.
 */
static int ark_nfc_wait_ready(struct ark_nfc *nfc)
{
	u32 v;
	int ret;

	if (!rb_poll)
		return 0;

	ret = readl_poll_timeout_atomic(nfc->regs + ARK_BCH_NAND_STATUS, v,
					v & ARK_NAND_STATUS_RB, 1,
					ARK_RB_TIMEOUT_US);
	if (ret)
		dev_err_ratelimited(nfc->dev, "chip not ready (status 0x%08x)\n", v);
	return ret;
}

/*
 * The status wait after PAGEPROG or ERASE2 (legacy waitfunc): as the core's
 * nand_wait (tWB, STATUS, poll bit 6 of the status byte, 400 ms) but a
 * timeout fails (-ETIMEDOUT) instead of warning, and a program or erase of
 * which anything was refused fails (-EPERM) without waiting.
 */
static int ark_nfc_waitfunc(struct nand_chip *chip)
{
	struct ark_nfc *nfc = to_ark_nfc(chip);
	u8 st;
	int ret;

	if (nfc->op_refused) {
		nfc->op_refused = false;
		return -EPERM;
	}
	ndelay(100);
	ret = nand_status_op(chip, NULL);
	if (ret)
		return ret;
	ret = readx_poll_timeout(readb, nfc->regs + ARK_NAND_STATUS_RD, st,
				 st & NAND_STATUS_READY, 10, ARK_WAIT_TIMEOUT_US);
	if (ret) {
		nfc->st.timeouts++;
		dev_err_ratelimited(nfc->dev, "program/erase: chip not ready (status 0x%02x)\n", st);
		return -ETIMEDOUT;
	}
	return st;
}

/* The legacy read_buf: ark_read_words (ARK-RTIMING block). */
static void ark_nfc_read_buf(struct nand_chip *chip, u8 *buf, int len)
{
	struct ark_nfc *nfc = to_ark_nfc(chip);

	ark_read_words(nfc->regs + ARK_NAND_DATA, buf, len);
}

/*
 * Stock ark_nand_write_buf (0x80321970): 32-bit words to NAND_DATA, never
 * the TX FIFO, little-endian. Only whole words, and only between a checked
 * SEQIN and its PAGEPROG (write guard); anything else is dropped and fails
 * the program at its status wait.
 */
static void ark_nfc_write_buf(struct nand_chip *chip, const u8 *buf, int len)
{
	struct ark_nfc *nfc = to_ark_nfc(chip);
	u32 w;

	if (len < 0 || !ark_wg_data(&nfc->wg, len)) {
		nfc->st.blocked_data_out++;
		nfc->op_refused = true;
		dev_warn_ratelimited(nfc->dev, "refused data-out of %d bytes\n", len);
		return;
	}
	for (; len >= 4; len -= 4, buf += 4) {
		w = buf[0] | (u32)buf[1] << 8 | (u32)buf[2] << 16 | (u32)buf[3] << 24;
		writel(w, nfc->regs + ARK_NAND_DATA);
	}
}

/* Single bytes out are never needed (no SET FEATURES): not implemented. */
static void ark_nfc_write_byte_refused(struct nand_chip *chip, u8 byte)
{
	struct ark_nfc *nfc = to_ark_nfc(chip);

	nfc->st.blocked_data_out++;
	nfc->op_refused = true;
}

/* ---- BCH ---------------------------------------------------------------- */

/* 4.19 ark_nand_enable_hwecc(NAND_ECC_READ), USE_DATA_INTERFACE variant. */
static void ark_bch_decode_start(struct ark_nfc *nfc)
{
	void __iomem *cr = nfc->regs + ARK_BCH_CR;

	writel(readl(cr) | ARK_BCH_CR_SECTOR_MODE, cr);
	writel(readl(cr) | ARK_BCH_CR_DEC_RESET, cr);
	writel(readl(cr) & ~ARK_BCH_CR_DEC_RESET, cr);
	writel(readl(cr) | ARK_BCH_CR_SOFT_ECC | ARK_BCH_CR_ENABLE, cr);
}

/*
 * Stock ark_nand_enable_hwecc(NAND_ECC_WRITE) (0x80321cfc; 4.19 lines
 * 147-155 without WRBLK_START): sector mode, pulse the encoder reset, enable.
 */
static void ark_bch_encode_start(struct ark_nfc *nfc)
{
	void __iomem *cr = nfc->regs + ARK_BCH_CR;

	writel(readl(cr) | ARK_BCH_CR_SECTOR_MODE, cr);
	writel(readl(cr) | ARK_BCH_CR_ENC_RESET, cr);
	writel(readl(cr) & ~ARK_BCH_CR_ENC_RESET, cr);
	writel(readl(cr) | ARK_BCH_CR_SOFT_ECC | ARK_BCH_CR_ENABLE, cr);
}

static void ark_bch_disable(struct ark_nfc *nfc)
{
	void __iomem *cr = nfc->regs + ARK_BCH_CR;

	writel(readl(cr) & ~ARK_BCH_CR_ENABLE, cr);
}

/*
 * Stock ark_nand_calculate_ecc (0x80321ea4), USE_DATA_INTERFACE: disable
 * BCH, wait for the controller FSM to go idle (stock: unbounded; here 20 ms,
 * then -ETIMEDOUT), read the 4 result words little-endian.
 */
static int ark_bch_encode_finish(struct ark_nfc *nfc, u8 code[16])
{
	u32 v;
	int i, ret;

	ark_bch_disable(nfc);
	ret = readl_poll_timeout_atomic(nfc->regs + ARK_BCH_NAND_STATUS, v,
					!(v & ARK_BCH_FSM_BUSY), 0,
					ARK_ENCODE_TIMEOUT_US);
	if (ret) {
		nfc->st.timeouts++;
		dev_err_ratelimited(nfc->dev, "BCH encoder timeout (status 0x%08x)\n", v);
		return -ETIMEDOUT;
	}
	for (i = 0; i < ARK_ENC_RESULT_WORDS; i++) {
		v = readl(nfc->regs + ARK_EX_BCH_ENCODE_RESULT + 4 * i);
		code[4 * i] = v;
		code[4 * i + 1] = v >> 8;
		code[4 * i + 2] = v >> 16;
		code[4 * i + 3] = v >> 24;
	}
	return 0;
}

/*
 * The state stock leaves behind after every page read (BCH_CR 0x182); raw
 * and OOB reads start from it.
 */
static void ark_bch_idle(struct ark_nfc *nfc)
{
	void __iomem *cr = nfc->regs + ARK_BCH_CR;

	writel((readl(cr) | ARK_BCH_CR_SOFT_ECC) & ~ARK_BCH_CR_ENABLE, cr);
}

/*
 * 4.19 ark_nand_correct_data for the 7-bit code, with: a bounded wait, an
 * erased-chunk check before any decoder result is applied, the positions
 * collected before they are applied, and a result the caller counts.
 *
 * Returns the number of bit flips (data and ECC area), -EBADMSG for an
 * uncorrectable step, -ETIMEDOUT if the decoder never finished. What it finds
 * goes into *r; the caller decides whether that read counts.
 */
static int ark_bch_correct(struct ark_nfc *nfc, u8 *data, u8 *ecc, struct ark_page_res *r)
{
	unsigned int pos[2 * ARK_DEC_RESULT_WORDS];
	unsigned int n = 0, eccflips = 0, i, j;
	u32 st, val;
	int ret;

	ret = readl_poll_timeout_atomic(nfc->regs + ARK_EX_BCH_DECODE_STATUS, st,
					!(st & ARK_DEC_BUSY), 0,
					ARK_DECODE_TIMEOUT_US);
	if (ret) {
		r->timeout = true;
		ark_bch_disable(nfc);
		dev_err_ratelimited(nfc->dev, "BCH decoder timeout (status 0x%08x)\n", st);
		return -ETIMEDOUT;
	}

	st = readl(nfc->regs + ARK_EX_BCH_DECODE_STATUS);
	if (st & ARK_DEC_CLEAN)
		return 0;

	if (st & ARK_DEC_UNCORR)
		ark_bch_disable(nfc);	/* as stock and 4.19 */

	/*
	 * Not clean. What the decoder says about an erased (all 0xff) step is
	 * not known, so decide that first, on the bytes as read.
	 */
	ret = nand_check_erased_ecc_chunk(data, ARK_ECC_SIZE, ecc, ARK_ECC_BYTES,
					  NULL, 0, ARK_ECC_STRENGTH);
	if (ret >= 0) {
		r->erased_steps++;
		r->erased_bitflips += ret;
		return ret;
	}

	if (st & ARK_DEC_UNCORR)
		return -EBADMSG;

	for (i = 0; i < ARK_DEC_RESULT_WORDS; i++) {
		val = readl(nfc->regs + ARK_EX_BCH_DECODE_RESULT + 4 * i);
		for (j = 0; j < 2; j++, val >>= 14) {
			unsigned int byte = (val & 0x3ff8) >> 3;

			if (byte < ARK_ECC_SIZE)
				pos[n++] = val & 0x3fff;
			else if (byte < ARK_ECC_SIZE + ARK_ECC_BYTES)
				eccflips++;
		}
	}

	/* More positions than the code can correct: do not trust any. */
	if (n + eccflips > ARK_ECC_STRENGTH)
		return -EBADMSG;

	for (i = 0; i < n; i++)
		data[pos[i] >> 3] ^= BIT(pos[i] & 7);

	r->data_bits += n;
	r->eccflips += eccflips;
	return n + eccflips;
}

/* ---- page access --------------------------------------------------------- */

/*
 * The read delay's look at the ready bit, after the core's delay
 * (ARK-RTIMING block). ARK_RD_MEASURE (the core waited 0 us): the bit 1 us
 * after the command, then polled in 1 us steps up to the stock delay; then
 * the rest of the stock delay is waited, counted in those steps (each at
 * least 1 us) and not by the clock, so the data is transferred no earlier
 * than at ARK_RD_STOCK, whatever the bit said. ready_us: the larger of the
 * clock (from before the command, an upper bound) and the step count.
 * ARK_RD_SHORT: one look; busy fails the read (-EBUSY) after a wait of the
 * stock delay, so that the next command never meets a busy chip.
 */
static int ark_rt_hw_ready(struct ark_nfc *nfc, struct ark_page_res *r, ktime_t t0)
{
	const void __iomem *st = nfc->regs + ARK_BCH_NAND_STATUS;
	unsigned int i, waited, stock = nfc->rt.stock_us;
	s64 us;

	switch (nfc->rt.delay_mode) {
	case ARK_RD_MEASURE:
		udelay(1);
		r->rb_busy = !(readl(st) & ARK_NAND_STATUS_RB);
		for (i = 0; i < stock && !(readl(st) & ARK_NAND_STATUS_RB); i++)
			udelay(1);
		us = ktime_us_delta(ktime_get(), t0);
		waited = 1 + i;
		r->rb_late = i >= stock;
		r->ready_us = us > 999999 ? 999999 : max_t(unsigned int, us < 0 ? 0 : (unsigned int)us, waited);
		if (waited < stock)
			udelay(stock - waited);
		return 0;
	case ARK_RD_SHORT:
		if (readl(st) & ARK_NAND_STATUS_RB)
			return 0;
		r->not_ready = true;
		udelay(stock);
		return -EBUSY;
	}
	return 0;
}

/*
 * 4.19 ark_nand_read_page_syndrome (same order as stock 0x80321fdc): per
 * 1024-byte step, start the decoder, read the data, jump to the step's 13
 * ECC bytes in OOB, read them, collect the verdict, jump back. Then the
 * whole OOB is read again without ECC, into oob.
 *
 * Changed: the verdict is used. Uncorrectable steps, corrected bits and the
 * rest go into *r (the caller counts them, ark_read_commit, when this is the
 * read it returns), and the worst step is returned. A timeout fails the read.
 * With oob NULL (the MTD core asked for no OOB: nand_do_read_ops passes
 * oob_required = 0 and then never looks at chip->oob_poi) the second OOB read
 * is skipped. This is ark_rt_hw_read: it runs at whatever timing is in force.
 */
static int ark_read_page_ecc(struct ark_nfc *nfc, u8 *buf, u8 *oob, int page,
			     struct ark_page_res *r)
{
	struct nand_chip *chip = &nfc->chip;
	struct mtd_info *mtd = nand_to_mtd(chip);
	u8 ecc[ARK_ECC_BYTES];
	ktime_t t0 = 0;
	u8 *p = buf;
	int i, ret, stat;

	memset(r, 0, sizeof(*r));
	if (nfc->rt.delay_mode == ARK_RD_MEASURE)
		t0 = ktime_get();
	ret = nand_read_page_op(chip, page, 0, NULL, 0);
	if (ret)
		return ret;
	ret = ark_nfc_wait_ready(nfc);
	if (ret) {
		r->timeout = true;
		return ret;
	}
	ret = ark_rt_hw_ready(nfc, r, t0);
	if (ret)
		return ret;

	for (i = 0; i < chip->ecc.steps; i++, p += ARK_ECC_SIZE) {
		ark_bch_decode_start(nfc);
		ark_rt_copy(&nfc->rt, nfc->regs + ARK_NAND_DATA, p, ARK_ECC_SIZE);

		ret = nand_change_read_column_op(chip, mtd->writesize + ARK_ECC_OOB_OFFSET +
						 i * ARK_ECC_BYTES, NULL, 0, false);
		if (ret)
			goto out;
		ark_rt_copy(&nfc->rt, nfc->regs + ARK_NAND_DATA, ecc, ARK_ECC_BYTES);

		stat = ark_bch_correct(nfc, p, ecc, r);
		if (stat == -ETIMEDOUT) {
			ret = stat;
			goto out;
		}
		if (stat < 0) {
			r->failed++;
			r->dirty = true;
		} else if (stat > 0) {
			r->bitflips += stat;
			r->max_bitflips = max_t(unsigned int, r->max_bitflips, stat);
			r->dirty = true;
		}

		if (i + 1 < chip->ecc.steps) {
			ret = nand_change_read_column_op(chip, (i + 1) * ARK_ECC_SIZE,
							 NULL, 0, false);
			if (ret)
				goto out;
		}
	}

	writel(1, nfc->regs + ARK_BCH_INT);
	ark_bch_idle(nfc);

	if (oob) {
		ret = nand_change_read_column_op(chip, mtd->writesize, NULL, 0, false);
		if (ret)
			return ret;
		ark_rt_copy(&nfc->rt, nfc->regs + ARK_NAND_DATA, oob, mtd->oobsize);
	}
	return r->max_bitflips;

out:
	writel(1, nfc->regs + ARK_BCH_INT);
	ark_bch_idle(nfc);
	return ret;
}

/* The counters of the read that is returned (never of a discarded fast attempt). */
static void ark_read_commit(struct ark_nfc *nfc, const struct ark_page_res *r, int page, int ret)
{
	struct ark_nfc_stats *st = &nfc->st;

	st->corrected_bits += r->data_bits;
	st->ecc_area_flips += r->eccflips;
	st->erased_steps += r->erased_steps;
	st->erased_bitflips += r->erased_bitflips;
	st->failed_steps += r->failed;
	if (r->failed)
		st->last_failed_page = page;
	if (r->timeout)
		st->timeouts++;
	if (ret < 0)
		return;
	st->pages_read++;
	if (r->dirty)
		st->dirty_pages++;
	if (r->max_bitflips > st->max_bitflips)
		st->max_bitflips = r->max_bitflips;
}

/* The hardware side of the ARK-RTIMING block. */
static struct ark_nfc *rt_to_nfc(struct ark_rt *rt)
{
	return container_of(rt, struct ark_nfc, rt);
}

static u32 ark_rt_hw_cr_read(struct ark_rt *rt)
{
	return readl(rt_to_nfc(rt)->regs + ARK_NAND_CR);
}

static void ark_rt_hw_cr_write(struct ark_rt *rt, u32 v)
{
	writel(v, rt_to_nfc(rt)->regs + ARK_NAND_CR);
}

static int ark_rt_hw_read(struct ark_rt *rt, u8 *buf, u8 *oob, int page, struct ark_page_res *r)
{
	return ark_read_page_ecc(rt_to_nfc(rt), buf, oob, page, r);
}

static unsigned int ark_rt_hw_take(unsigned int *slot)
{
	return xchg(slot, 0);
}

/* Registered yet (a parameter written at run time, not from the command line)? No lock: early too. */
static struct ark_nfc *ark_nfc_live_get(void)
{
	return READ_ONCE(ark_nfc_live);
}

/*
 * read_timing written at run time: parsed here, applied by the next ECC page
 * read (ark_rt_take_timing, under the core's lock). A refused value changes
 * nothing at run time. rt_trp/rt_treh keep what was asked last.
 */
static int ark_read_timing_runtime(const char *val)
{
	unsigned int trp, treh;
	struct ark_nfc *nfc;

	if (ark_rt_parse(val, &trp, &treh)) {
		pr_warn("ark_nand: read_timing=%s refused (stock, or TRP,TREH from 4,3 to 15,15): nothing changed\n", val);
		return -EINVAL;
	}
	mutex_lock(&ark_state_lock);
	nfc = ark_nfc_live;
	if (nfc) {
		WRITE_ONCE(nfc->rt.req_timing, ARK_RT_REQ | trp << 8 | treh);
		rt_trp = trp;
		rt_treh = treh;
		pr_info("ark_nand: read_timing %u,%u asked by %s[%d]: taken by the next page read\n", trp, treh,
			current->comm, task_pid_nr(current));
	}
	mutex_unlock(&ark_state_lock);
	return nfc ? 0 : -ENODEV;
}

static int ark_read_burst_runtime(bool on)
{
	struct ark_nfc *nfc;

	mutex_lock(&ark_state_lock);
	nfc = ark_nfc_live;
	if (nfc) {
		WRITE_ONCE(nfc->rt.req_burst, on ? 2 : 1);
		rt_burst = on;
		pr_info("ark_nand: read_burst %s asked by %s[%d]: taken by the next page read\n", on ? "on" : "off",
			current->comm, task_pid_nr(current));
	}
	mutex_unlock(&ark_state_lock);
	return nfc ? 0 : -ENODEV;
}

/* The core waits chip_delay after 30h (rb_poll=0); ark_rt_hw_ready looks at the bit. */
static void ark_rt_hw_delay(struct ark_rt *rt, int mode)
{
	rt_to_nfc(rt)->chip.legacy.chip_delay = mode == ARK_RD_SHORT ? rt->short_us :
						mode == ARK_RD_MEASURE ? 0 : rt->stock_us;
}

/*
 * Only for the self-check, at probe. The query takes and releases the core's
 * lock and deselects the chip; it is selected again for the reads that
 * follow, as the core does around its own page reads.
 */
static bool ark_rt_hw_usable(struct ark_rt *rt, int page)
{
	struct nand_chip *chip = &rt_to_nfc(rt)->chip;
	struct mtd_info *mtd = nand_to_mtd(chip);
	bool good = page >= 0 && mtd_block_isbad(mtd, (loff_t)page * mtd->writesize) == 0;

	nand_select_target(chip, 0);
	return good;
}

static const char * const ark_rt_state_names[] = {
	[ARK_RT_STOCK] = "stock (read_timing=stock)",
	[ARK_RT_CR_UNEXPECTED] = "stock (NAND_CR not the stock value at probe, left as found)",
	[ARK_RT_PENDING] = "stock (self-check not run)",
	[ARK_RT_CHECK_FAILED] = "stock (self-check failed)",
	[ARK_RT_INCONCLUSIVE] = "stock (self-check inconclusive)",
	[ARK_RT_FAST] = "fast",
	[ARK_RT_FELL_BACK] = "stock (fell back after a failed read at the fast timing)",
	[ARK_RT_OFF_ASKED] = "stock (read_timing=stock at run time)",
};

static const char * const ark_dl_state_names[] = {
	[ARK_DL_STOCK] = "stock (read_delay=stock)",
	[ARK_DL_CHIP] = "stock (not the chip 01 f1 80 1d)",
	[ARK_DL_ONFI] = "stock (no ONFI tR from 1 to 25 us)",
	[ARK_DL_SETUP] = "stock (rb_poll=1 or chip_delay_us not 65)",
	[ARK_DL_PENDING] = "stock (self-check not run)",
	[ARK_DL_NO_FAST] = "stock (the fast read timing is not on)",
	[ARK_DL_RB_UNPROVEN] = "stock (the ready bit did not behave in the timing self-check)",
	[ARK_DL_CHECK_FAILED] = "stock (pair self-check failed)",
	[ARK_DL_INCONCLUSIVE] = "stock (pair self-check inconclusive)",
	[ARK_DL_SHORT] = "short",
	[ARK_DL_FELL_BACK] = "stock (fell back with the read timing)",
};

static int ark_dl_describe(struct ark_nfc *nfc, char *b, size_t n)
{
	const struct ark_rt *rt = &nfc->rt;
	int k;

	if (rt->dstate == ARK_DL_SHORT)
		k = scnprintf(b, n, "%u us (ONFI tR %u + %u) for ECC page reads at the fast timing", rt->short_us,
			      rt->onfi_tr, ARK_RT_DELAY_MARGIN_US);
	else
		k = scnprintf(b, n, "%u us, %s", rt->stock_us, ark_dl_state_names[rt->dstate]);
	if (rt->rb_reads)
		k += scnprintf(b + k, n - k, "; ready bit: busy %u/%u, late %u, ready <= %u us", rt->rb_busy,
			       rt->rb_reads, rt->rb_late, rt->rb_ready_max_us);
	if (rt->dc_compared || rt->dc_why)
		k += scnprintf(b + k, n - k, "; pairs: %u pages equal%s%s%s", rt->dc_compared,
			       rt->dc_why ? ", " : "", rt->dc_why ? rt->dc_why : "",
			       rt->dc_page >= 0 ? " at page" : "");
	if (rt->dc_page >= 0)
		k += scnprintf(b + k, n - k, " %d", rt->dc_page);
	return k;
}

/* One line for the kernel log, the same text in debugfs. */
static int ark_rt_describe(struct ark_nfc *nfc, char *b, size_t n)
{
	const struct ark_rt *rt = &nfc->rt;

	switch (rt->state) {
	case ARK_RT_STOCK:
		return scnprintf(b, n, "stock 15,15 (read_timing=stock)");
	case ARK_RT_CR_UNEXPECTED:
		return scnprintf(b, n, "stock: NAND_CR 0x%08x is not 0x%08x, left as found (read_timing %u,%u not used)",
				 rt->probe_cr, ARK_NAND_CR_STOCK, rt->trp, rt->treh);
	case ARK_RT_PENDING:
		return scnprintf(b, n, "stock 15,15 (self-check not run)");
	case ARK_RT_CHECK_FAILED:
		return scnprintf(b, n, "stock 15,15: self-check FAILED at %u,%u, page %d: %s (%u pages equal before it)",
				 rt->trp, rt->treh, rt->sc_page, rt->sc_why, rt->sc_compared);
	case ARK_RT_INCONCLUSIVE:
		return scnprintf(b, n, "stock 15,15: self-check inconclusive, %u of %u pages compared (%u blank, %u skipped)",
				 rt->sc_compared, ARK_RT_CHECK_PAGES, rt->sc_blank, rt->sc_skipped);
	case ARK_RT_FAST:
		return scnprintf(b, n, "%u,%u for ECC page reads (self-check: %u pages equal, %u blank, %u skipped, %u us); stock 15,15 for everything else and after any failed read; word copy %s",
				 rt->trp, rt->treh, rt->sc_compared, rt->sc_blank, rt->sc_skipped,
				 nfc->rt_check_us, rt->burst ? "burst" : "per word");
	case ARK_RT_FELL_BACK:
		return scnprintf(b, n, "stock 15,15 since page %d failed at %u,%u: %s (ret %d, %u uncorrectable steps); stock until reboot",
				 rt->fallback_page, rt->trp, rt->treh, rt->fallback_why ? rt->fallback_why : "?",
				 rt->fallback_ret, rt->fallback_failed);
	case ARK_RT_OFF_ASKED:
		return scnprintf(b, n, "stock 15,15: read_timing=stock written at run time (a self-check passed at %u,%u)",
				 rt->p_trp, rt->p_treh);
	}
	return scnprintf(b, n, "unknown");
}

/* After nand_scan (bad-block table built) and before anything else reads pages. */
static void ark_rt_probe(struct ark_nfc *nfc)
{
	struct ark_rt *rt = &nfc->rt;
	const struct onfi_params *onfi = nfc->chip.parameters.onfi;
	const size_t pg = ARK_PAGE_SIZE + ARK_OOB_SIZE;
	char line[240];
	ktime_t t0;
	u8 *buf;

	ark_rt_delay_init(rt, rt_delay_onfi && rt->state == ARK_RT_PENDING, nfc->id, onfi ? onfi->tR : 0,
			  chip_delay_us, rb_poll);
	if (rt->state == ARK_RT_PENDING) {
		buf = kmalloc(3 * pg, GFP_KERNEL);
		if (buf) {
			t0 = ktime_get();
			nand_select_target(&nfc->chip, 0);
			ark_rt_selfcheck(rt, ark_rt_check_pages, ARRAY_SIZE(ark_rt_check_pages),
					 buf, buf + pg);
			nfc->rt_check_us = ktime_us_delta(ktime_get(), t0);
			t0 = ktime_get();
			ark_rt_delaycheck(rt, ark_rt_check_pages, ARRAY_SIZE(ark_rt_check_pages),
					  buf, buf + pg, buf + 2 * pg);
			nand_deselect_target(&nfc->chip);
			nfc->dl_check_us = ktime_us_delta(ktime_get(), t0);
			kfree(buf);
		} else {
			rt->state = ARK_RT_INCONCLUSIVE;
		}
	}
	if (rt->dstate == ARK_DL_PENDING)
		rt->dstate = ARK_DL_NO_FAST;	/* the self-checks did not run */
	ark_rt_describe(nfc, line, sizeof(line));
	if (rt->state == ARK_RT_CHECK_FAILED || rt->state == ARK_RT_CR_UNEXPECTED)
		dev_warn(nfc->dev, "read timing: %s\n", line);
	else
		dev_info(nfc->dev, "read timing: %s\n", line);
	if (rt->state == ARK_RT_CHECK_FAILED)
		pr_warn("ark_nand: fast read off: self-check at probe, %u,%u: %s, page %d\n", rt->trp, rt->treh,
			rt->sc_why, rt->sc_page);
	/* for a run-time self-check (read_timing written after boot) */
	if (rt->state == ARK_RT_FAST)
		rt->scratch = devm_kmalloc(nfc->dev, 2 * pg, GFP_KERNEL);
	ark_dl_describe(nfc, line, sizeof(line));
	if (rt->dstate == ARK_DL_CHECK_FAILED || rt->dstate == ARK_DL_RB_UNPROVEN)
		dev_warn(nfc->dev, "read delay: %s (%u us)\n", line, nfc->dl_check_us);
	else
		dev_info(nfc->dev, "read delay: %s (%u us)\n", line, nfc->dl_check_us);
}

static int ark_nand_read_page(struct nand_chip *chip, u8 *buf, int oob_required, int page)
{
	struct ark_nfc *nfc = to_ark_nfc(chip);
	struct mtd_info *mtd = nand_to_mtd(chip);
	struct ark_page_res r;
	bool fell_back;
	u64 t0 = ktime_get_ns();
	int ret;

	ret = ark_rt_read(&nfc->rt, buf, oob_required ? chip->oob_poi : NULL, page, &r, &fell_back);
	nfc->st.read_calls++;
	nfc->st.read_ns += ktime_get_ns() - t0;
	if (nfc->rt.note[0]) {
		/* one line per event; a fallback names what the stock re-read returned */
		if (fell_back)
			pr_warn("ark_nand: fast read off: %s; read again at stock: ret %d, %u uncorrectable, %u corrected\n",
				nfc->rt.note, ret, r.failed, r.bitflips);
		else if (nfc->rt.note_off)
			pr_warn("ark_nand: fast read off: %s\n", nfc->rt.note);
		else
			pr_info("ark_nand: %s\n", nfc->rt.note);
		nfc->rt.note[0] = '\0';
	}
	ark_read_commit(nfc, &r, page, ret);
	mtd->ecc_stats.failed += r.failed;
	mtd->ecc_stats.corrected += r.bitflips;
	return ret;
}

/*
 * Stock ark_nand_read_page_raw_syndrome: 2048 data bytes, then 64 OOB bytes.
 * No ECC: always at the stock timing (NAND_CR at rest).
 */
static int ark_nand_read_page_raw(struct nand_chip *chip, u8 *buf, int oob_required, int page)
{
	struct ark_nfc *nfc = to_ark_nfc(chip);
	struct mtd_info *mtd = nand_to_mtd(chip);
	int ret;

	ark_bch_idle(nfc);
	ret = nand_read_page_op(chip, page, 0, NULL, 0);
	if (ret)
		return ret;
	ret = ark_nfc_wait_ready(nfc);
	if (ret) {
		nfc->st.timeouts++;
		return ret;
	}

	ark_nfc_read_buf(chip, buf, mtd->writesize);
	ark_nfc_read_buf(chip, chip->oob_poi, mtd->oobsize);
	return 0;
}

/*
 * Stock ark_nand_read_oob_syndrome: READOOB (READ0 at column writesize on a
 * large-page chip), then 64 bytes. No ECC covers the OOB, so it is always
 * read at the stock timing (NAND_CR at rest): the bad-block markers the
 * core's scan reads here are never read at the fast timing.
 */
static int ark_nand_read_oob(struct nand_chip *chip, int page)
{
	struct ark_nfc *nfc = to_ark_nfc(chip);
	struct mtd_info *mtd = nand_to_mtd(chip);
	int ret;

	ark_bch_idle(nfc);
	ret = nand_read_oob_op(chip, page, 0, NULL, 0);
	if (ret)
		return ret;
	ret = ark_nfc_wait_ready(nfc);
	if (ret) {
		nfc->st.timeouts++;
		return ret;
	}

	ark_nfc_read_buf(chip, chip->oob_poi, mtd->oobsize);
	return 0;
}

/* ---- program (p2000-state and p2000-addon only) -------------------------- */

/* page lies in an area whose switch is on, and writing was not stopped */
static bool ark_state_page(struct ark_nfc *nfc, int page)
{
	return !nfc->state_off && page >= 0 && ark_wg_row_area(&nfc->wg, page) != ARK_WG_NONE;
}

static bool ark_addon_page(struct ark_nfc *nfc, int page)
{
	return page >= 0 && (unsigned int)page >= nfc->wg.addon_first &&
	       (unsigned int)page < nfc->wg.addon_end;
}

/* Writing (both areas) is switched off for the rest of this boot. */
static void ark_state_switch_off(struct ark_nfc *nfc, const char *why, int page)
{
	nfc->state_off = true;
	nfc->wg.enabled = false;
	nfc->wg.addon_enabled = false;
	dev_err(nfc->dev, "%s (page %d): writing to %s and %s switched off until the next boot\n",
		why, page, ARK_STATE_NAME, ARK_ADDON_NAME);
}

/*
 * Read the page just programmed back through the decoder: it must decode
 * (no uncorrectable step, at most ARK_RT_VERIFY_FLIPS corrected bits in one)
 * and equal what was sent. Anything else points at the write path itself (wrong format),
 * not at a worn block: the write fails and writing stops for this boot, so
 * that UBI cannot go on to mark good blocks bad. The read-back always runs
 * at the stock timing (ark_rt_read_stock), so that the read timing can
 * neither fail a write nor switch writing off; it needs no OOB.
 */
static int ark_state_verify(struct ark_nfc *nfc, const u8 *buf, int page)
{
	struct ark_page_res r;
	int ret;

	ret = ark_rt_read_stock(&nfc->rt, nfc->vbuf, NULL, page, &r);
	ark_read_commit(nfc, &r, page, ret);
	if (ark_rt_verify_ok(ret, &r, nfc->vbuf, buf)) {
		nfc->st.verify_ok++;
		return 0;
	}
	nfc->st.verify_failed++;
	dev_err(nfc->dev, "read-back of page %d: ret %d, %u uncorrectable, %u corrected, data %s\n",
		page, ret, r.failed, r.bitflips,
		ret >= 0 && !memcmp(nfc->vbuf, buf, ARK_PAGE_SIZE) ? "equal" : "DIFFERENT");
	ark_state_switch_off(nfc, "programmed page does not read back", page);
	return -EIO;
}

/*
 * Stock ark_nand_write_page_syndrome (0x803222b8) with the core's
 * nand_write_page around it (SEQIN at column 0; PAGEPROG; status): per
 * 1024-byte step, encoder on, 256 words to NAND_DATA, encoder result; then
 * the 64 OOB bytes with the codes at 3..15 and 16..28 (ark_wg_oob_ecc);
 * then PAGEPROG and the status; then the read-back.
 */
static int ark_nand_write_page(struct nand_chip *chip, const u8 *buf, int oob_required, int page)
{
	struct ark_nfc *nfc = to_ark_nfc(chip);
	struct mtd_info *mtd = nand_to_mtd(chip);
	u8 code[2][16];
	u32 tail;
	int i, ret;

	if (!ark_state_page(nfc, page)) {
		nfc->st.range_refused++;
		return -EROFS;
	}
	ret = nand_prog_page_begin_op(chip, page, 0, NULL, 0);
	if (ret)
		return ret;
	for (i = 0; i < 2; i++) {
		ark_bch_encode_start(nfc);
		ark_nfc_write_buf(chip, buf + i * ARK_ECC_SIZE, ARK_ECC_SIZE);
		ret = ark_bch_encode_finish(nfc, code[i]);
		if (ret)
			goto abort;
	}
	tail = code[1][13] | (u32)code[1][14] << 8 | (u32)code[1][15] << 16;
	if (tail != 0xffffff) {
		nfc->st.enc_tail_nonff++;
		nfc->st.last_enc_tail = tail;
	}
	ark_wg_oob_ecc(chip->oob_poi, (const unsigned char (*)[16])code);
	ark_nfc_write_buf(chip, chip->oob_poi, mtd->oobsize);
	ret = nand_prog_page_end_op(chip);
	ark_bch_idle(nfc);
	if (ret) {
		if (ret == -EIO)
			nfc->st.prog_failed++;
		return ret;
	}
	nfc->st.pages_written++;
	if (ark_addon_page(nfc, page))
		nfc->st.addon_pages_written++;
	return state_verify ? ark_state_verify(nfc, buf, page) : 0;

abort:
	/* No PAGEPROG: a RESET drops the page register's contents. */
	ark_bch_idle(nfc);
	nand_reset_op(chip);
	return ret;
}

/* Stock ark_nand_write_page_raw_syndrome (0x80322284): data then OOB, no ECC. */
static int ark_nand_write_page_raw(struct nand_chip *chip, const u8 *buf, int oob_required, int page)
{
	struct ark_nfc *nfc = to_ark_nfc(chip);
	struct mtd_info *mtd = nand_to_mtd(chip);
	int ret;

	if (!ark_state_page(nfc, page)) {
		nfc->st.range_refused++;
		return -EROFS;
	}
	ark_bch_idle(nfc);
	ret = nand_prog_page_begin_op(chip, page, 0, NULL, 0);
	if (ret)
		return ret;
	ark_nfc_write_buf(chip, buf, mtd->writesize);
	ark_nfc_write_buf(chip, chip->oob_poi, mtd->oobsize);
	ret = nand_prog_page_end_op(chip);
	if (!ret)
		nfc->st.raw_writes++;
	else if (ret == -EIO)
		nfc->st.prog_failed++;
	return ret;
}

/*
 * Stock ark_nand_write_oob_syndrome (0x80322210): SEQIN at column 2048, the
 * 64 OOB bytes, PAGEPROG, status. The core uses it for bad-block markers.
 */
static int ark_nand_write_oob(struct nand_chip *chip, int page)
{
	struct ark_nfc *nfc = to_ark_nfc(chip);
	struct mtd_info *mtd = nand_to_mtd(chip);
	int ret;

	if (!ark_state_page(nfc, page)) {
		nfc->st.range_refused++;
		return -EROFS;
	}
	ark_bch_idle(nfc);
	ret = nand_prog_page_op(chip, page, mtd->writesize, chip->oob_poi, mtd->oobsize);
	if (!ret)
		nfc->st.oob_writes++;
	else if (ret == -EIO)
		nfc->st.prog_failed++;
	return ret;
}

/* The read-only mode (state_rw=0): these issue no command and touch no register. */
static int ark_nand_write_page_refused(struct nand_chip *chip, const u8 *buf,
				       int oob_required, int page)
{
	return -EROFS;
}

static int ark_nand_write_oob_refused(struct nand_chip *chip, int page)
{
	return -EROFS;
}

/* OOB layout of the stock format: 4.19 ark_nand_ooblayout_2seg13b_ops. */
static int ark_nand_ooblayout_ecc(struct mtd_info *mtd, int section,
				  struct mtd_oob_region *oobregion)
{
	struct nand_chip *chip = mtd_to_nand(mtd);

	if (section >= chip->ecc.steps)
		return -ERANGE;

	oobregion->offset = ARK_ECC_OOB_OFFSET + section * ARK_ECC_BYTES;
	oobregion->length = ARK_ECC_BYTES;
	return 0;
}

static int ark_nand_ooblayout_free(struct mtd_info *mtd, int section,
				   struct mtd_oob_region *oobregion)
{
	if (section)
		return -ERANGE;

	oobregion->offset = ARK_FREE_OOB_OFFSET;
	oobregion->length = ARK_FREE_OOB_LEN;
	return 0;
}

static const struct mtd_ooblayout_ops ark_nand_ooblayout_ops = {
	.ecc = ark_nand_ooblayout_ecc,
	.free = ark_nand_ooblayout_free,
};

static int ark_nand_attach_chip(struct nand_chip *chip)
{
	struct ark_nfc *nfc = to_ark_nfc(chip);
	struct mtd_info *mtd = nand_to_mtd(chip);
	struct nand_ecc_ctrl *ecc = &chip->ecc;

	if (mtd->writesize != ARK_PAGE_SIZE || mtd->oobsize != ARK_OOB_SIZE) {
		dev_err(nfc->dev,
			"page %u + OOB %u is not the 2048+64 format this driver knows; refusing\n",
			mtd->writesize, mtd->oobsize);
		return -EINVAL;
	}

	/* RAM bad-block table from the factory markers; never a flash table. */
	chip->bbt_options &= ~NAND_BBT_USE_FLASH;
	chip->bbt_td = NULL;
	chip->bbt_md = NULL;
	/* As stock (options |= 0x300): UBI then uses VID offset 2048. */
	chip->options |= NAND_NO_SUBPAGE_WRITE;

	ecc->engine_type = NAND_ECC_ENGINE_TYPE_ON_HOST;
	ecc->placement = NAND_ECC_PLACEMENT_OOB;
	ecc->size = ARK_ECC_SIZE;
	ecc->bytes = ARK_ECC_BYTES;
	ecc->strength = ARK_ECC_STRENGTH;
	ecc->read_page = ark_nand_read_page;
	ecc->read_page_raw = ark_nand_read_page_raw;
	ecc->read_oob = ark_nand_read_oob;
	ecc->read_oob_raw = ark_nand_read_oob;
	if (state_rw) {
		ecc->write_page = ark_nand_write_page;
		ecc->write_page_raw = ark_nand_write_page_raw;
		ecc->write_oob = ark_nand_write_oob;
		ecc->write_oob_raw = ark_nand_write_oob;
	} else {
		ecc->write_page = ark_nand_write_page_refused;
		ecc->write_page_raw = ark_nand_write_page_refused;
		ecc->write_oob = ark_nand_write_oob_refused;
		ecc->write_oob_raw = ark_nand_write_oob_refused;
	}
	mtd_set_ooblayout(mtd, &ark_nand_ooblayout_ops);

	/* Stock probe: BCH_CR = 0x181. Then the idle state of ark_bch_idle. */
	writel(ARK_BCH_CR_STOCK, nfc->regs + ARK_BCH_CR);
	ark_bch_idle(nfc);
	return 0;
}

static const struct nand_controller_ops ark_nand_controller_ops = {
	.attach_chip = ark_nand_attach_chip,
};

/* ---- READID-only report (no NAND core involved) -------------------------- */

static void ark_nfc_snapshot_regs(struct ark_nfc *nfc)
{
	nfc->reg_cr = readl(nfc->regs + ARK_NAND_CR);
	nfc->reg_bch_cr = readl(nfc->regs + ARK_BCH_CR);
	nfc->reg_status = readl(nfc->regs + ARK_BCH_NAND_STATUS);
	nfc->reg_int_mask = readl(nfc->regs + ARK_BCH_INT_MASK);
}

static unsigned int ark_id_size_mib(u8 dev)
{
	switch (dev) {
	case 0xf1: case 0xd1: case 0xa1:
		return 128;
	case 0xda: case 0xaa:
		return 256;
	case 0xdc: case 0xac:
		return 512;
	case 0xd3: case 0xa3:
		return 1024;
	default:
		return 0;
	}
}

/*
 * READID (0x90, address 0x00) and the ONFI signature (0x90, address 0x20),
 * bytes taken from STATUS_RD as the legacy core does. Two opcodes, two
 * address bytes, twelve byte reads; nothing else is sent to the chip and
 * only NAND_CR's chip-select field may be written.
 */
static void ark_nfc_read_id(struct ark_nfc *nfc)
{
	int i;

	ark_nfc_select_chip(&nfc->chip, 0);

	writeb(NAND_CMD_READID, nfc->regs + ARK_NAND_CLE_WR);
	writeb(0x00, nfc->regs + ARK_NAND_ALE_WR);
	udelay(10);
	for (i = 0; i < ARRAY_SIZE(nfc->id); i++)
		nfc->id[i] = readb(nfc->regs + ARK_NAND_STATUS_RD);

	writeb(NAND_CMD_READID, nfc->regs + ARK_NAND_CLE_WR);
	writeb(0x20, nfc->regs + ARK_NAND_ALE_WR);
	udelay(10);
	for (i = 0; i < ARRAY_SIZE(nfc->onfi_sig); i++)
		nfc->onfi_sig[i] = readb(nfc->regs + ARK_NAND_STATUS_RD);
}

static void ark_nfc_report_id(struct ark_nfc *nfc, struct seq_file *s)
{
	const u8 *id = nfc->id;
	unsigned int page = 1024U << (id[3] & 3);
	unsigned int oob = (8U << ((id[3] >> 2) & 1)) * (page >> 9);
	unsigned int block = 65536U << ((id[3] >> 4) & 3);
	bool onfi = !memcmp(nfc->onfi_sig, "ONFI", 4);
	bool dead = (id[0] == 0x00 || id[0] == 0xff) && id[0] == id[1];

	if (s) {
		seq_printf(s, "id=%*ph\n", (int)sizeof(nfc->id), id);
		seq_printf(s, "onfi_signature=%*ph%s\n", (int)sizeof(nfc->onfi_sig),
			   nfc->onfi_sig, onfi ? " (ONFI)" : "");
		seq_printf(s, "id_decode=manufacturer 0x%02x device 0x%02x size_mib %u page %u oob %u block %u bus %u%s\n",
			   id[0], id[1], ark_id_size_mib(id[1]), page, oob, block,
			   (id[3] & 0x40) ? 16 : 8, dead ? " (NO ANSWER)" : "");
		return;
	}

	dev_info(nfc->dev, "READID %*ph, ONFI signature %*ph%s\n",
		 (int)sizeof(nfc->id), id, (int)sizeof(nfc->onfi_sig), nfc->onfi_sig,
		 onfi ? " (ONFI)" : "");
	if (dead) {
		dev_warn(nfc->dev, "no answer from the chip (ID all 0x%02x)\n", id[0]);
		return;
	}
	dev_info(nfc->dev,
		 "ID decode (classic byte 3, a hint only): manufacturer 0x%02x device 0x%02x, %u MiB, page %u, OOB %u, block %u, %u-bit\n",
		 id[0], id[1], ark_id_size_mib(id[1]), page, oob, block,
		 (id[3] & 0x40) ? 16 : 8);
	if (page != ARK_PAGE_SIZE || oob != ARK_OOB_SIZE || block != 131072)
		dev_warn(nfc->dev, "ID decode differs from stock's 2048/64/131072\n");
}

/*
 * stats (read-only, 0444): one line for the diagnostic dump (install/diag.sh,
 * flash-reads.txt), also without debugfs. ECC page reads since boot: those
 * asked for and the time spent in them (us, fallback re-reads included, so
 * us_per_read is what the MTD core waited per page), pages returned, how many
 * ran at the fast timing and with the short delay, corrected bits, failed
 * steps, timeouts, fallbacks, and what is in force now. The counters are read
 * without the core's lock: a value can be one read behind.
 */
static int ark_stats_get(char *buf, const struct kernel_param *kp)
{
	const struct ark_nfc_stats *st;
	const struct ark_rt *rt;
	struct ark_nfc *nfc;
	u64 calls, us;
	int n;

	mutex_lock(&ark_state_lock);
	nfc = ark_nfc_live;
	if (!nfc) {
		mutex_unlock(&ark_state_lock);
		return sysfs_emit(buf, "none (no NAND registered)\n");
	}
	st = &nfc->st;
	rt = &nfc->rt;
	calls = st->read_calls;
	us = div_u64(st->read_ns, 1000);
	n = sysfs_emit(buf,
		       "reads=%llu read_us=%llu us_per_read=%llu pages=%llu fast_pages=%llu short_pages=%llu burst_pages=%llu corrected_bits=%llu failed_steps=%llu timeouts=%u fallbacks=%u timing=%s(%u,%u) delay_us=%u burst=%s\n",
		       calls, us, calls ? div64_u64(us, calls) : 0, st->pages_read, rt->fast_pages,
		       rt->short_pages, rt->burst_pages, st->corrected_bits, st->failed_steps, st->timeouts,
		       rt->fallbacks, rt->fast ? "fast" : rt->state == ARK_RT_OFF_ASKED ? "stock-asked" :
		       rt->state == ARK_RT_FELL_BACK || rt->state == ARK_RT_CHECK_FAILED ? "stock-off" : "stock",
		       rt->trp, rt->treh,
		       rt->fast && rt->short_on ? rt->short_us : rt->stock_us,
		       rt->fast && rt->burst ? "on" : "off");
	mutex_unlock(&ark_state_lock);
	return n;
}

static const struct kernel_param_ops ark_stats_ops = {
	.get = ark_stats_get,
};
module_param_cb(stats, &ark_stats_ops, NULL, 0444);
MODULE_PARM_DESC(stats, "read-only: one line of ECC page read counters (reads, time, fast/short pages, corrected bits, fallbacks) for the diagnostic dump");

/* ---- debugfs ------------------------------------------------------------- */

static int ark_nfc_status_show(struct seq_file *s, void *unused)
{
	struct ark_nfc *nfc = s->private;
	struct mtd_info *mtd = nand_to_mtd(&nfc->chip);
	const struct ark_nfc_stats *st = &nfc->st;

	seq_printf(s, "mode=%s\n", !nfc->registered ? "id-only" :
		   !state_rw ? "mtd-read-only" : state_write ? "mtd-read-only-except-" ARK_STATE_NAME :
		   "mtd-read-only (" ARK_STATE_NAME " switch off)");
	ark_nfc_report_id(nfc, s);
	seq_printf(s, "probe_regs=NAND_CR 0x%08x BCH_CR 0x%08x BCH_NAND_STATUS 0x%08x BCH_INT_MASK 0x%08x\n",
		   nfc->reg_cr, nfc->reg_bch_cr, nfc->reg_status, nfc->reg_int_mask);
	seq_printf(s, "now_regs=NAND_CR 0x%08x BCH_CR 0x%08x BCH_NAND_STATUS 0x%08x BCH_INT_MASK 0x%08x\n",
		   readl(nfc->regs + ARK_NAND_CR), readl(nfc->regs + ARK_BCH_CR),
		   readl(nfc->regs + ARK_BCH_NAND_STATUS),
		   readl(nfc->regs + ARK_BCH_INT_MASK));
	if (nfc->scanned) {
		seq_printf(s, "geometry=size %llu page %u oob %u block %u\n",
			   (unsigned long long)mtd->size, mtd->writesize, mtd->oobsize,
			   mtd->erasesize);
		seq_printf(s, "mtd_ecc_stats=corrected %u failed %u badblocks %u bbtblocks %u\n",
			   mtd->ecc_stats.corrected, mtd->ecc_stats.failed,
			   mtd->ecc_stats.badblocks, mtd->ecc_stats.bbtblocks);
	}
	{
		char line[200];

		ark_rt_describe(nfc, line, sizeof(line));
		seq_printf(s, "read_timing=%s\n", line);
	}
	seq_printf(s, "read_timing_asked=%u,%u\n", nfc->rt.trp, nfc->rt.treh);
	seq_printf(s, "read_timing_in_force=%s\n", nfc->rt.fast ? "fast" : "stock");
	seq_printf(s, "read_timing_state=%s\n", ark_rt_state_names[nfc->rt.state]);
	seq_printf(s, "read_timing_selfcheck=compared %u blank %u skipped %u failed_page %d%s%s us %u\n",
		   nfc->rt.sc_compared, nfc->rt.sc_blank, nfc->rt.sc_skipped, nfc->rt.sc_page,
		   nfc->rt.sc_why ? " why " : "", nfc->rt.sc_why ? nfc->rt.sc_why : "",
		   nfc->rt_check_us);
	seq_printf(s, "read_timing_fallbacks=%u page %d ret %d failed_steps %u\n",
		   nfc->rt.fallbacks, nfc->rt.fallback_page, nfc->rt.fallback_ret,
		   nfc->rt.fallback_failed);
	seq_printf(s, "read_timing_fast_pages=%llu\n", nfc->rt.fast_pages);
	seq_printf(s, "read_timing_cr_writes=%u\n", nfc->rt.cr_writes);
	seq_printf(s, "read_burst=asked %d in_force %d pages %llu proven %d\n", nfc->rt.burst,
		   nfc->rt.fast && nfc->rt.burst, nfc->rt.burst_pages, nfc->rt.burst_proven);
	seq_printf(s, "read_timing_runtime=requests %u refused %u proven %u,%u flip_rechecks %u why_off %s\n",
		   nfc->rt.requests, nfc->rt.refused, nfc->rt.p_trp, nfc->rt.p_treh, nfc->rt.rechecks,
		   nfc->rt.fallback_why ? nfc->rt.fallback_why : "-");
	{
		char line[240];

		ark_dl_describe(nfc, line, sizeof(line));
		seq_printf(s, "read_delay=%s\n", line);
	}
	seq_printf(s, "read_delay_asked=%s\n", rt_delay_onfi ? "onfi" : "stock");
	seq_printf(s, "read_delay_state=%s\n", ark_dl_state_names[nfc->rt.dstate]);
	seq_printf(s, "read_delay_us=short %u stock %u onfi_tR %u in_force %u\n", nfc->rt.short_us,
		   nfc->rt.stock_us, nfc->rt.onfi_tr, nfc->chip.legacy.chip_delay);
	seq_printf(s, "read_delay_ready_bit=reads %u busy %u late %u ready_max_us %u\n", nfc->rt.rb_reads,
		   nfc->rt.rb_busy, nfc->rt.rb_late, nfc->rt.rb_ready_max_us);
	seq_printf(s, "read_delay_selfcheck=compared %u blank %u skipped %u similar %u failed_page %d%s%s us %u\n",
		   nfc->rt.dc_compared, nfc->rt.dc_blank, nfc->rt.dc_skipped, nfc->rt.dc_similar,
		   nfc->rt.dc_page, nfc->rt.dc_why ? " why " : "", nfc->rt.dc_why ? nfc->rt.dc_why : "",
		   nfc->dl_check_us);
	seq_printf(s, "read_delay_short_pages=%llu\n", nfc->rt.short_pages);
	seq_printf(s, "read_delay_writes=%u\n", nfc->rt.delay_writes);
	seq_printf(s, "pages_read=%llu\n", st->pages_read);
	seq_printf(s, "read_calls=%llu\n", st->read_calls);
	seq_printf(s, "read_us=%llu\n", div_u64(st->read_ns, 1000));
	seq_printf(s, "dirty_pages=%llu\n", st->dirty_pages);
	seq_printf(s, "corrected_bits=%llu\n", st->corrected_bits);
	seq_printf(s, "ecc_area_flips=%llu\n", st->ecc_area_flips);
	seq_printf(s, "failed_steps=%llu\n", st->failed_steps);
	seq_printf(s, "last_failed_page=%d\n", st->last_failed_page);
	seq_printf(s, "erased_steps=%llu\n", st->erased_steps);
	seq_printf(s, "erased_bitflips=%llu\n", st->erased_bitflips);
	seq_printf(s, "max_bitflips=%u\n", st->max_bitflips);
	seq_printf(s, "timeouts=%u\n", st->timeouts);
	seq_printf(s, "blocked_cmds=%u\n", st->blocked_cmds);
	seq_printf(s, "blocked_data_out=%u\n", st->blocked_data_out);
	seq_printf(s, "state_rw=%d\n", state_rw);
	seq_printf(s, "state_write=%d\n", state_write);
	seq_printf(s, "state_area=0x%08x-0x%08x pages %u-%u\n", ARK_STATE_OFFSET,
		   ARK_STATE_OFFSET + ARK_STATE_SIZE, nfc->wg.first_page, nfc->wg.end_page);
	seq_printf(s, "state_writing=%s\n", nfc->state_off ? "switched-off" :
		   nfc->wg.enabled ? "on" : "off");
	seq_printf(s, "pages_written=%llu\n", st->pages_written);
	seq_printf(s, "oob_writes=%llu\n", st->oob_writes);
	seq_printf(s, "raw_writes=%llu\n", st->raw_writes);
	seq_printf(s, "blocks_erased=%llu\n", st->blocks_erased);
	seq_printf(s, "verify_ok=%llu\n", st->verify_ok);
	seq_printf(s, "verify_failed=%u\n", st->verify_failed);
	seq_printf(s, "prog_failed=%u\n", st->prog_failed);
	seq_printf(s, "erase_failed=%u\n", st->erase_failed);
	seq_printf(s, "range_refused=%u\n", st->range_refused);
	seq_printf(s, "guard_refused=%u\n", nfc->wg.refused);
	seq_printf(s, "markbad_calls=%u\n", st->markbad_calls);
	seq_printf(s, "enc_tail_nonff=%u last 0x%06x\n", st->enc_tail_nonff, st->last_enc_tail);
	seq_printf(s, "addon_split=%d\n", addon_split);
	seq_printf(s, "addon=%s\n", nfc->split ? "mtd14 " ARK_ADDON_NAME " 0x05ba0000-0x06fa0000 (rootfs 688 blocks)" :
		   "none (rootfs 848 blocks)");
	seq_printf(s, "addon_area=pages %u-%u\n", nfc->wg.addon_first, nfc->wg.addon_end);
	seq_printf(s, "addon_write=%d\n", addon_write);
	seq_printf(s, "addon_writing=%s\n", !nfc->split ? "none" : nfc->state_off ? "switched-off" :
		   nfc->wg.addon_enabled ? "on" : "off");
	seq_printf(s, "addon_pages_written=%llu\n", st->addon_pages_written);
	seq_printf(s, "addon_blocks_erased=%llu\n", st->addon_blocks_erased);
	seq_printf(s, "addon_range_refused=%u\n", st->addon_range_refused);
	seq_printf(s, "split_probe=root image_seq 0x%08x, tail blocks: %u with it, %u UBI, %u unreadable\n",
		   st->split_root_seq, st->split_tail_root_blocks, st->split_tail_ubi_blocks,
		   st->split_tail_unreadable);
	return 0;
}
DEFINE_SHOW_ATTRIBUTE(ark_nfc_status);

/* ---- registration -------------------------------------------------------- */

/*
 * The stock table (U-Boot's mtdparts, /proc/mtd of the unit) plus the
 * unpartitioned tail split in two: p2000-state (mtd12) and the last 4
 * blocks with stock's flash bad-block table (stock-bbt, mtd13). mtd0..mtd11
 * keep their stock numbers. With the split (ark_addon_decide), rootfs ends
 * at 0x5ba0000 and p2000-addon (mtd14) is appended after stock-bbt, so no
 * number changes. Every entry masks MTD_WRITEABLE (the master has it
 * cleared as well); only the run-time switches state_write and addon_write
 * add it, each to its own partition.
 */
#define ARK_PART(_name, _offset, _size) \
	{ .name = _name, .offset = _offset, .size = _size, .mask_flags = MTD_WRITEABLE }

static const struct mtd_partition ark_stock_parts[] = {
	ARK_PART("S-Loader",       0x0000000, 0x0020000),
	ARK_PART("U-boot",         0x0020000, 0x0080000),
	ARK_PART("U-boot_back",    0x00a0000, 0x0080000),
	ARK_PART("U-boot-Env",     0x0120000, 0x0040000),
	ARK_PART("arkdata",        0x0160000, 0x0040000),
	ARK_PART("kernel",         0x01a0000, 0x0400000),
	ARK_PART("rootfs",         ARK_ROOTFS_OFFSET, ARK_ROOTFS_SIZE),	/* index 6 */
	ARK_PART("userdata",       0x6fa0000, 0x0600000),
	ARK_PART("bootlogo",       0x75a0000, 0x0080000),
	ARK_PART("bootanimation",  0x7620000, 0x0300000),
	ARK_PART("reversingtrack", 0x7920000, 0x0300000),
	ARK_PART("Unicode",        0x7c20000, 0x0040000),
	ARK_PART(ARK_STATE_NAME,   ARK_STATE_OFFSET, ARK_STATE_SIZE),
	ARK_PART("stock-bbt",      ARK_STOCK_BBT_OFFSET, MTDPART_SIZ_FULL),
};
#define ARK_ROOTFS_INDEX	6
static const struct mtd_partition ark_addon_part =
	ARK_PART(ARK_ADDON_NAME, ARK_ADDON_OFFSET, ARK_ADDON_SIZE);

/*
 * Whether to split: read the first page of every good block of the rootfs
 * range. The image sequence number of mtd6's UBI image is taken from the
 * first block (from the start) with a valid erase-counter header. If any
 * good block of the tail (the last 160) carries a valid header with that
 * number, the root's UBI image reaches into the tail: no split. Anything
 * else in the tail (erased, our addon's own UBI image, garbage, a block
 * whose first page does not read) does not prevent the split; p2000-ota
 * refuses to format a tail that is neither empty nor ours. Reads only.
 */
static bool ark_ubi_ec_valid(const u8 *ec, u32 *seq)
{
	if (get_unaligned_be32(ec) != ARK_UBI_EC_MAGIC || ec[4] != 1)
		return false;
	if (crc32_le(~0u, ec, 60) != get_unaligned_be32(ec + 60))	/* UBI_CRC32_INIT, no inversion */
		return false;
	*seq = get_unaligned_be32(ec + 24);
	return true;
}

static int ark_ubi_ec_read(struct mtd_info *mtd, u64 ofs, u8 *buf, u32 *seq)
{
	size_t got = 0;
	int ret;

	if (mtd_block_isbad(mtd, ofs))
		return -EIO;
	ret = mtd_read(mtd, ofs, 64, &got, buf);
	if ((ret && ret != -EUCLEAN) || got != 64)
		return -EBADMSG;
	return ark_ubi_ec_valid(buf, seq) ? 1 : 0;
}

static bool ark_addon_decide(struct ark_nfc *nfc)
{
	struct mtd_info *mtd = nand_to_mtd(&nfc->chip);
	u64 ofs, tail = ARK_ADDON_OFFSET, end = ARK_ROOTFS_OFFSET + ARK_ROOTFS_SIZE;
	bool have_seq = false;
	u32 seq, root_seq = 0;
	u8 *buf;
	int r;

	if (!addon_split)
		return false;
	buf = kmalloc(64, GFP_KERNEL);
	if (!buf)
		return false;
	for (ofs = ARK_ROOTFS_OFFSET; ofs < tail && !have_seq; ofs += mtd->erasesize) {
		if (ark_ubi_ec_read(mtd, ofs, buf, &seq) == 1) {
			root_seq = seq;
			have_seq = true;
		}
	}
	nfc->st.split_root_seq = root_seq;
	for (ofs = tail; ofs < end; ofs += mtd->erasesize) {
		r = ark_ubi_ec_read(mtd, ofs, buf, &seq);
		if (r == -EBADMSG)
			nfc->st.split_tail_unreadable++;
		if (r != 1)
			continue;
		nfc->st.split_tail_ubi_blocks++;
		if (have_seq && seq == root_seq)
			nfc->st.split_tail_root_blocks++;
	}
	kfree(buf);
	if (nfc->st.split_tail_root_blocks) {
		dev_warn(nfc->dev,
			 "rootfs NOT split: %u of its last %u blocks belong to the root's UBI image (image_seq 0x%08x): rootfs keeps 848 blocks, no %s\n",
			 nfc->st.split_tail_root_blocks, ARK_ADDON_BLOCKS, root_seq, ARK_ADDON_NAME);
		return false;
	}
	return true;
}

/* The table to register: the stock one, with or without the split. */
static void ark_build_parts(struct ark_nfc *nfc)
{
	BUILD_BUG_ON(ARRAY_SIZE(ark_stock_parts) + 1 > ARRAY_SIZE(nfc->parts));
	BUILD_BUG_ON(ARK_ADDON_OFFSET != 0x5ba0000 || ARK_ADDON_SIZE != 0x1400000);
	BUILD_BUG_ON(ARK_ROOTFS_OFFSET + ARK_ROOTFS_SPLIT_SIZE != ARK_ADDON_OFFSET);
	memcpy(nfc->parts, ark_stock_parts, sizeof(ark_stock_parts));
	nfc->nparts = ARRAY_SIZE(ark_stock_parts);
	if (!nfc->split)
		return;
	nfc->parts[ARK_ROOTFS_INDEX].size = ARK_ROOTFS_SPLIT_SIZE;
	nfc->parts[nfc->nparts++] = ark_addon_part;
}

/* Replaces the core's erase entry point in the read-only mode; issues nothing. */
static int ark_mtd_erase_refused(struct mtd_info *mtd, struct erase_info *instr)
{
	return -EROFS;
}

/* [ofs, ofs + len) of the master lies inside [base, base + size). */
static bool ark_in_range(u64 ofs, u64 len, u64 base, u64 size)
{
	return ofs >= base && len <= size && ofs - base <= size - len;
}

/* [ofs, ofs + len) of the master lies inside p2000-state. */
static bool ark_state_range(u64 ofs, u64 len)
{
	return ark_in_range(ofs, len, ARK_STATE_OFFSET, ARK_STATE_SIZE);
}

/*
 * [ofs, ofs + len) lies entirely inside one area whose switch is on, and
 * writing was not stopped. *addon is set when that area is p2000-addon.
 */
static bool ark_write_range(struct ark_nfc *nfc, u64 ofs, u64 len, bool *addon)
{
	*addon = false;
	if (nfc->state_off)
		return false;
	if (nfc->wg.enabled && ark_state_range(ofs, len))
		return true;
	if (nfc->split && nfc->wg.addon_enabled &&
	    ark_in_range(ofs, len, ARK_ADDON_OFFSET, ARK_ADDON_SIZE)) {
		*addon = true;
		return true;
	}
	return false;
}

static void ark_range_refused(struct ark_nfc *nfc)
{
	nfc->st.range_refused++;
	if (nfc->wg.addon_enabled)
		nfc->st.addon_range_refused++;
}

/* The master's entry points with state_rw=1: outside the switched-on areas, nothing. */
static int ark_mtd_erase_state(struct mtd_info *mtd, struct erase_info *instr)
{
	struct ark_nfc *nfc = to_ark_nfc(mtd_to_nand(mtd));
	bool addon;
	int ret;

	if (!ark_write_range(nfc, instr->addr, instr->len, &addon)) {
		ark_range_refused(nfc);
		return -EROFS;
	}
	ret = nfc->core_erase(mtd, instr);
	if (!ret) {
		nfc->st.blocks_erased += div_u64(instr->len, mtd->erasesize);
		if (addon)
			nfc->st.addon_blocks_erased += div_u64(instr->len, mtd->erasesize);
	} else if (ret == -EIO) {
		nfc->st.erase_failed++;
	}
	return ret;
}

static int ark_mtd_write_oob_state(struct mtd_info *mtd, loff_t to, struct mtd_oob_ops *ops)
{
	struct ark_nfc *nfc = to_ark_nfc(mtd_to_nand(mtd));
	u64 len = ops->datbuf ? max_t(u64, ops->len, 1) : 1;
	bool addon;

	if (to < 0 || !ark_write_range(nfc, to, len, &addon)) {
		ark_range_refused(nfc);
		return -EROFS;
	}
	return nfc->core_write_oob(mtd, to, ops);
}

static int ark_mtd_markbad_state(struct mtd_info *mtd, loff_t ofs)
{
	struct ark_nfc *nfc = to_ark_nfc(mtd_to_nand(mtd));
	bool addon;

	nfc->st.markbad_calls++;
	if (ofs < 0 || !ark_write_range(nfc, ofs, mtd->erasesize, &addon)) {
		ark_range_refused(nfc);
		return -EROFS;
	}
	dev_warn(nfc->dev, "marking block at 0x%08llx bad\n", (unsigned long long)ofs);
	return nfc->core_markbad(mtd, ofs);
}

/* No partition parser may override the table above. */
static const char * const ark_no_parsers[] = { NULL };

/*
 * At registration neither the master nor any partition is writeable,
 * p2000-state included; the p2000-state partition (name, offset, size) is
 * remembered for the run-time switch.
 */
static int ark_nfc_check_flags(struct ark_nfc *nfc)
{
	struct mtd_info *mtd = nand_to_mtd(&nfc->chip);
	struct mtd_info *child;
	int ret = 0;

	if (mtd->flags & MTD_WRITEABLE)
		ret = -EPERM;

	nfc->state_mtd = NULL;
	nfc->addon_mtd = NULL;
	mutex_lock(&mtd->master.partitions_lock);
	list_for_each_entry(child, &mtd->partitions, part.node) {
		if (!strcmp(child->name, ARK_STATE_NAME) &&
		    child->part.offset == ARK_STATE_OFFSET && child->size == ARK_STATE_SIZE)
			nfc->state_mtd = child;
		if (!strcmp(child->name, ARK_ADDON_NAME) &&
		    child->part.offset == ARK_ADDON_OFFSET && child->size == ARK_ADDON_SIZE)
			nfc->addon_mtd = child;
		if (!strcmp(child->name, "rootfs") && child->part.offset == ARK_ROOTFS_OFFSET &&
		    child->size != (nfc->split ? ARK_ROOTFS_SPLIT_SIZE : ARK_ROOTFS_SIZE)) {
			dev_err(nfc->dev, "partition rootfs has size 0x%llx\n", (unsigned long long)child->size);
			ret = -EINVAL;
		}
		if (child->flags & MTD_WRITEABLE) {
			dev_err(nfc->dev, "partition %s is writeable\n", child->name);
			ret = -EPERM;
		}
	}
	mutex_unlock(&mtd->master.partitions_lock);
	if (!nfc->state_mtd) {
		dev_err(nfc->dev, "no %s partition\n", ARK_STATE_NAME);
		ret = -EINVAL;
	}
	if (nfc->split != !!nfc->addon_mtd) {
		dev_err(nfc->dev, "%s partition %s\n", ARK_ADDON_NAME, nfc->split ? "missing" : "without the split");
		ret = -EINVAL;
	}
	return ret;
}

/*
 * state_write: the only way to make p2000-state writeable. Refused before
 * the driver has registered its MTD (that is, from the kernel command line),
 * without the write path (state_rw=0), and switching on after a failed
 * read-back (state_off). Logged whenever it changes.
 */
static int ark_state_write_set(const char *val, const struct kernel_param *kp)
{
	struct ark_nfc *nfc;
	bool on;
	int ret;

	ret = kstrtobool(val, &on);
	if (ret)
		return ret;
	mutex_lock(&ark_state_lock);
	nfc = ark_nfc_live;
	if (!nfc || !nfc->state_mtd) {
		pr_warn(DRV_NAME ": state_write=%s refused: only at run time, after the NAND is registered\n", val);
		ret = -EPERM;
	} else if (on && !state_rw) {
		dev_warn(nfc->dev, "state_write=1 refused: the write path is not built (state_rw=0)\n");
		ret = -EPERM;
	} else if (on && nfc->state_off) {
		dev_warn(nfc->dev, "state_write=1 refused: writing was stopped after a failed read-back (until reboot)\n");
		ret = -EIO;
	} else if (on != state_write) {
		if (on) {
			nfc->state_mtd->flags |= MTD_WRITEABLE;
			nfc->wg.enabled = true;
		} else {
			nfc->wg.enabled = false;
			nfc->state_mtd->flags &= ~MTD_WRITEABLE;
		}
		state_write = on;
		dev_info(nfc->dev, "%s: writing switched %s by %s[%d]\n", ARK_STATE_NAME,
			 on ? "ON" : "off", current->comm, task_pid_nr(current));
	}
	mutex_unlock(&ark_state_lock);
	return ret;
}

/*
 * addon_write: the only way to make p2000-addon writeable, with the same
 * refusals as state_write, and refused without the split (no p2000-addon).
 */
static int ark_addon_write_set(const char *val, const struct kernel_param *kp)
{
	struct ark_nfc *nfc;
	bool on;
	int ret;

	ret = kstrtobool(val, &on);
	if (ret)
		return ret;
	mutex_lock(&ark_state_lock);
	nfc = ark_nfc_live;
	if (!nfc || !nfc->state_mtd) {
		pr_warn(DRV_NAME ": addon_write=%s refused: only at run time, after the NAND is registered\n", val);
		ret = -EPERM;
	} else if (on && !nfc->addon_mtd) {
		dev_warn(nfc->dev, "addon_write=1 refused: no %s partition (rootfs not split)\n", ARK_ADDON_NAME);
		ret = -ENODEV;
	} else if (on && !state_rw) {
		dev_warn(nfc->dev, "addon_write=1 refused: the write path is not built (state_rw=0)\n");
		ret = -EPERM;
	} else if (on && nfc->state_off) {
		dev_warn(nfc->dev, "addon_write=1 refused: writing was stopped after a failed read-back (until reboot)\n");
		ret = -EIO;
	} else if (on != addon_write) {
		if (on) {
			nfc->addon_mtd->flags |= MTD_WRITEABLE;
			nfc->wg.addon_enabled = true;
		} else {
			nfc->wg.addon_enabled = false;
			if (nfc->addon_mtd)
				nfc->addon_mtd->flags &= ~MTD_WRITEABLE;
		}
		addon_write = on;
		dev_info(nfc->dev, "%s: writing switched %s by %s[%d]\n", ARK_ADDON_NAME,
			 on ? "ON" : "off", current->comm, task_pid_nr(current));
	}
	mutex_unlock(&ark_state_lock);
	return ret;
}

static int ark_nfc_register_mtd(struct ark_nfc *nfc)
{
	struct nand_chip *chip = &nfc->chip;
	struct mtd_info *mtd = nand_to_mtd(chip);
	int ret;

	chip->controller = &nfc->controller;
	chip->legacy.IO_ADDR_R = nfc->regs + ARK_NAND_STATUS_RD;
	chip->legacy.select_chip = ark_nfc_select_chip;
	chip->legacy.cmd_ctrl = ark_nfc_cmd_ctrl;
	chip->legacy.read_buf = ark_nfc_read_buf;
	chip->legacy.write_buf = ark_nfc_write_buf;
	chip->legacy.write_byte = ark_nfc_write_byte_refused;
	chip->legacy.waitfunc = ark_nfc_waitfunc;
	if (rb_poll)
		chip->legacy.dev_ready = ark_nfc_dev_ready;
	chip->legacy.chip_delay = chip_delay_us;

	/*
	 * No flash node is attached on purpose: no device tree property
	 * (nand-on-flash-bbt, nand-ecc-*) can change what attach_chip sets.
	 */
	mtd->name = ARK_MTD_NAME;
	mtd->owner = THIS_MODULE;
	mtd->dev.parent = nfc->dev;

	ret = nand_scan(chip, 1);
	if (ret)
		return ret;
	nfc->scanned = true;

	/* The write guard's view of the chip and of the writable area. */
	nfc->wg.page_size = mtd->writesize;
	nfc->wg.oob_size = mtd->oobsize;
	nfc->wg.pages_per_block = mtd->erasesize / mtd->writesize;
	nfc->wg.first_page = ARK_STATE_OFFSET / mtd->writesize;
	nfc->wg.end_page = (ARK_STATE_OFFSET + ARK_STATE_SIZE) / mtd->writesize;
	nfc->wg.addon_first = 0;	/* empty until the split is decided */
	nfc->wg.addon_end = 0;
	nfc->wg.addon_enabled = false;
	nfc->wg.row_cycles = chip->options & NAND_ROW_ADDR_3 ? 3 : 2;
	if (mtd->size != 0x8000000 || mtd->erasesize != 131072) {
		dev_err(nfc->dev, "chip is %llu bytes, block %u: not the 128 MiB chip the partition table is for\n",
			(unsigned long long)mtd->size, mtd->erasesize);
		ret = -EINVAL;
		goto err_cleanup;
	}

	/*
	 * The read timing: self-check and switch-on now, after the core's
	 * bad-block scan (OOB reads, which stay at the stock timing anyway) and
	 * before the split decision and UBI read pages. Never fails the probe.
	 */
	ark_rt_probe(nfc);

	/* The master is never writeable; the partitions get their flags below. */
	mtd->flags &= ~MTD_WRITEABLE;
	mtd->_panic_write = NULL;
	mtd->_lock = NULL;
	mtd->_unlock = NULL;
	if (state_rw) {
		nfc->core_erase = mtd->_erase;
		nfc->core_write_oob = mtd->_write_oob;
		nfc->core_markbad = mtd->_block_markbad;
		if (!nfc->core_erase || !nfc->core_write_oob || !nfc->core_markbad) {
			ret = -EINVAL;
			goto err_cleanup;
		}
		mtd->_erase = ark_mtd_erase_state;
		mtd->_write_oob = ark_mtd_write_oob_state;
		mtd->_block_markbad = ark_mtd_markbad_state;
		nfc->wg.enabled = false;	/* until state_write=1 at run time */
	} else {
		mtd->_erase = ark_mtd_erase_refused;	/* the core insists on one */
		mtd->_write_oob = NULL;
		mtd->_block_markbad = NULL;
	}

	/* The split (reads only) and the table; the guard's addon range only with the split. */
	nfc->split = ark_addon_decide(nfc);
	ark_build_parts(nfc);
	if (nfc->split) {
		nfc->wg.addon_first = ARK_ADDON_OFFSET / mtd->writesize;
		nfc->wg.addon_end = (ARK_ADDON_OFFSET + ARK_ADDON_SIZE) / mtd->writesize;
	}

	ret = mtd_device_parse_register(mtd, ark_no_parsers, NULL, nfc->parts, nfc->nparts);
	if (ret)
		goto err_cleanup;

	ret = ark_nfc_check_flags(nfc);
	if (ret) {
		nfc->wg.enabled = false;
		nfc->wg.addon_enabled = false;
		WARN_ON(mtd_device_unregister(mtd));
		goto err_cleanup;
	}

	nfc->registered = true;
	mutex_lock(&ark_state_lock);
	ark_nfc_live = nfc;
	mutex_unlock(&ark_state_lock);
	dev_info(nfc->dev,
		 "MTD %s: %llu bytes, page %u, OOB %u, block %u, %u bad blocks (RAM table); every partition read-only%s\n",
		 mtd->name, (unsigned long long)mtd->size, mtd->writesize, mtd->oobsize,
		 mtd->erasesize, mtd->ecc_stats.badblocks,
		 state_rw ? "; " ARK_STATE_NAME " (0x7c60000, 25 blocks) writable only after state_write=1 at run time" : "");
	if (nfc->split)
		dev_info(nfc->dev, "rootfs split: rootfs (mtd6) 688 blocks, %s (mtd14, 0x5ba0000, 160 blocks)%s\n",
			 ARK_ADDON_NAME, state_rw ? " writable only after addon_write=1 at run time" : " read-only");
	return 0;

err_cleanup:
	nfc->wg.enabled = false;
	nfc->wg.addon_enabled = false;
	nand_cleanup(chip);
	nfc->scanned = false;
	return ret;
}

static int ark_nfc_probe(struct platform_device *pdev)
{
	struct device *dev = &pdev->dev;
	struct ark_nfc *nfc;
	int ret;

	nfc = devm_kzalloc(dev, sizeof(*nfc), GFP_KERNEL);
	if (!nfc)
		return -ENOMEM;
	nfc->vbuf = devm_kmalloc(dev, ARK_PAGE_SIZE + ARK_OOB_SIZE, GFP_KERNEL);
	if (!nfc->vbuf)
		return -ENOMEM;

	nfc->dev = dev;
	nfc->st.last_failed_page = -1;
	nand_controller_init(&nfc->controller);
	nfc->controller.ops = &ark_nand_controller_ops;

	nfc->regs = devm_platform_ioremap_resource(pdev, 0);
	if (IS_ERR(nfc->regs))
		return PTR_ERR(nfc->regs);
	platform_set_drvdata(pdev, nfc);

	/* The interrupt is not requested: stock and 4.19 poll. */
	ark_nfc_snapshot_regs(nfc);
	dev_info(dev, "NAND_CR 0x%08x BCH_CR 0x%08x BCH_NAND_STATUS 0x%08x BCH_INT_MASK 0x%08x\n",
		 nfc->reg_cr, nfc->reg_bch_cr, nfc->reg_status, nfc->reg_int_mask);
	if ((nfc->reg_cr & ~ARK_NAND_CR_CS_MASK) != ARK_NAND_CR_STOCK)
		dev_warn(dev, "NAND_CR is not the stock value 0x%08x\n", ARK_NAND_CR_STOCK);

	if (init_regs) {
		writel(ARK_NAND_CR_STOCK, nfc->regs + ARK_NAND_CR);
		writel(ARK_BCH_INT_MASK_STOCK, nfc->regs + ARK_BCH_INT_MASK);
	}
	/* The read timing's view of NAND_CR (it writes nothing yet). */
	ark_rt_init(&nfc->rt, readl(nfc->regs + ARK_NAND_CR), rt_trp, rt_treh);
	nfc->rt.burst = rt_burst;

	ark_nfc_read_id(nfc);
	ark_nfc_report_id(nfc, NULL);

	if (register_mtd) {
		ret = ark_nfc_register_mtd(nfc);
		if (ret)
			return dev_err_probe(dev, ret, "MTD not registered\n");
	} else {
		dev_info(dev, "register_mtd=0: READID only, no scan, no MTD\n");
	}

	nfc->dfs = debugfs_create_dir(DRV_NAME, NULL);
	debugfs_create_file("status", 0444, nfc->dfs, nfc, &ark_nfc_status_fops);
	return 0;
}

static void ark_nfc_remove(struct platform_device *pdev)
{
	struct ark_nfc *nfc = platform_get_drvdata(pdev);

	debugfs_remove_recursive(nfc->dfs);
	mutex_lock(&ark_state_lock);
	if (ark_nfc_live == nfc)
		ark_nfc_live = NULL;
	state_write = false;
	addon_write = false;
	mutex_unlock(&ark_state_lock);
	if (nfc->registered) {
		nfc->wg.enabled = false;
		nfc->wg.addon_enabled = false;
		WARN_ON(mtd_device_unregister(nand_to_mtd(&nfc->chip)));
		nand_cleanup(&nfc->chip);
	}
}

static const struct of_device_id ark_nfc_ids[] = {
	{ .compatible = "arkmicro,ark-nand-ro" },
	{ /* sentinel */ }
};
MODULE_DEVICE_TABLE(of, ark_nfc_ids);

static struct platform_driver ark_nfc_driver = {
	.driver = {
		.name = DRV_NAME,
		.of_match_table = ark_nfc_ids,
	},
	.probe = ark_nfc_probe,
	.remove = ark_nfc_remove,
};

static struct platform_device *ark_nfc_pdev;

static int __init ark_nfc_init(void)
{
	static const struct resource res[] = {
		DEFINE_RES_MEM(ARK_NFC_BASE, ARK_NFC_SIZE),
	};
	int ret;

	ret = platform_driver_register(&ark_nfc_driver);
	if (ret || !nodt)
		return ret;

	ark_nfc_pdev = platform_device_register_simple(DRV_NAME, PLATFORM_DEVID_NONE,
						       res, ARRAY_SIZE(res));
	if (IS_ERR(ark_nfc_pdev)) {
		platform_driver_unregister(&ark_nfc_driver);
		return PTR_ERR(ark_nfc_pdev);
	}
	return 0;
}
module_init(ark_nfc_init);

static void __exit ark_nfc_exit(void)
{
	platform_device_unregister(ark_nfc_pdev);	/* NULL is fine */
	platform_driver_unregister(&ark_nfc_driver);
}
module_exit(ark_nfc_exit);

MODULE_AUTHOR("Sim (4.19 driver); Yoni Gozman (6.12 port, p2000-state and p2000-addon write paths)");
MODULE_DESCRIPTION("ArkMicro ARK1668 NAND flash controller, read-only except the p2000-state and p2000-addon partitions");
MODULE_LICENSE("GPL");
