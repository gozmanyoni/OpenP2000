// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Yoni Gozman
/*
 * Host test of ark_nand_ro.c's read timing: the block between
 * ARK-RTIMING-BEGIN and ARK-RTIMING-END is extracted from the driver source
 * unchanged (read-timing-test.sh, install/inner.sh) and compiled here against
 * a simulated controller: NAND_CR, and ECC page reads whose outcome depends
 * on the read timing in force when they run.
 *
 *   read-timing-test     prints "ok ..."/"FAIL ...", then "N ok, M failed"; exit 1 on any failure
 *
 * The simulator enforces, on every call: a write to NAND_CR changes nothing
 * but bits 19:12, and only to the stock or the asked-for read fields; after
 * every call into the block NAND_CR holds the stock read fields again (the
 * fast timing is never left in force), and the read delay is the stock one.
 *
 * The read delay: the simulated chip has a page register and a load time tR
 * (sim_tr). A read whose delay after the command is shorter than tR returns
 * what the register held, the page read before it, with a clean ECC verdict,
 * as the real chip would. The ready bit follows a model (sim_rb): correct,
 * stuck at ready, stuck at busy, or ready too early (at tR / 2).
 */
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef uint8_t u8;
typedef uint32_t u32;
typedef uint32_t __le32;
#define __iomem
#define cpu_to_le32(x) ((u32)(x))
#define IS_ALIGNED(x, a) (((x) & ((a) - 1)) == 0)
#define EBUSY_SIM 16
#ifndef EBUSY
#define EBUSY EBUSY_SIM
#endif

static u32 sim_data_read(const void *reg);
#define readl(p) sim_data_read(p)
/* readsl: n words from one register into any buffer, CPU (little-endian) order; rmb: counted */
static unsigned int sim_rmbs, sim_readsl_calls;
static void sim_readsl(const void *reg, void *buf, unsigned int n)
{
	unsigned char *d = buf;

	sim_readsl_calls++;
	for (; n; n--, d += 4) {
		u32 w = sim_data_read(reg);

		memcpy(d, &w, 4);
	}
}
#define readsl(p, d, n) sim_readsl(p, d, n)
#define rmb() (sim_rmbs++)

#include "rtiming-defs.inc"	/* ARK_PAGE_SIZE, ARK_OOB_SIZE, ARK_NAND_CR_STOCK from the driver */
#include "rtiming.inc"

#define PAGE_ALL (ARK_PAGE_SIZE + ARK_OOB_SIZE)
#define NPAGES 8192

static int fails, oks;

static void check(bool ok, const char *what)
{
	printf("%s %s\n", ok ? "ok" : "FAIL", what);
	if (ok)
		oks++;
	else
		fails++;
}

/* ---- the simulated controller ---- */
enum { F_NONE, F_DATA, F_OOB, F_UNCORR, F_FLIPS, F_TIMEOUT, F_ERR, F_FF, F_FF1 };

static u32 sim_cr;
static u32 sim_allowed_bits[3];		/* the read fields a write may set ([2]: a run-time request) */
static unsigned int sim_writes, sim_rule_broken;
static unsigned int reads_fast, reads_stock, reads_oob_null;
static int fault_fast[NPAGES], fault_stock[NPAGES], base_flips[NPAGES];
static int fault_fast_all;
static bool blank[NPAGES], bad_block[NPAGES / 64];
static int log_page[256];
static bool log_fast[256];
static int log_mode[256];
static unsigned int nlog;
/* the read delay */
enum { RB_OK, RB_STUCK_READY, RB_STUCK_BUSY, RB_EARLY };
static unsigned int sim_tr;		/* the chip's real load time, us */
static int sim_rb;			/* the ready bit's model */
static int sim_reg;			/* the page in the chip's register */
static int sim_delay_mode;		/* ARK_RD_* in force */
static unsigned int sim_delay_writes, reads_short, reads_measure, reads_early, sim_delay_broken;
static unsigned int reads_burst, sim_burst_broken;	/* the word copy */
static int src0[NPAGES], src1[NPAGES];	/* the page whose content each step copies */

static bool sim_is_fast(void)
{
	return (sim_cr & ARK_CR_RD_MASK) != (ARK_NAND_CR_STOCK & ARK_CR_RD_MASK);
}

static void sim_reset(u32 cr, unsigned int trp, unsigned int treh)
{
	sim_cr = cr;
	sim_allowed_bits[0] = cr & ARK_CR_RD_MASK;
	sim_allowed_bits[1] = ARK_CR_RD(trp, treh);
	sim_allowed_bits[2] = sim_allowed_bits[1];
	sim_writes = sim_rule_broken = 0;
	reads_fast = reads_stock = reads_oob_null = 0;
	memset(fault_fast, 0, sizeof(fault_fast));
	memset(fault_stock, 0, sizeof(fault_stock));
	memset(base_flips, 0, sizeof(base_flips));
	memset(blank, 0, sizeof(blank));
	memset(bad_block, 0, sizeof(bad_block));
	fault_fast_all = F_NONE;
	nlog = 0;
	sim_tr = 22;
	sim_rb = RB_OK;
	sim_reg = 0;
	sim_delay_mode = ARK_RD_STOCK;
	sim_delay_writes = reads_short = reads_measure = reads_early = sim_delay_broken = 0;
	reads_burst = sim_burst_broken = 0;
	for (int i = 0; i < NPAGES; i++)
		src0[i] = src1[i] = i;
}

static u32 ark_rt_hw_cr_read(struct ark_rt *rt)
{
	(void)rt;
	return sim_cr;
}

static void ark_rt_hw_cr_write(struct ark_rt *rt, u32 v)
{
	u32 rd = v & ARK_CR_RD_MASK;

	(void)rt;
	sim_writes++;
	if ((v & ~ARK_CR_RD_MASK) != (sim_cr & ~ARK_CR_RD_MASK)) {
		printf("     sim: write 0x%08x changes fields outside 19:12 of 0x%08x\n", v, sim_cr);
		sim_rule_broken++;
	}
	if (rd != sim_allowed_bits[0] && rd != sim_allowed_bits[1] && rd != sim_allowed_bits[2]) {
		printf("     sim: write 0x%08x sets read fields that were not asked for\n", v);
		sim_rule_broken++;
	}
	sim_cr = v;
}

static void content(u8 *buf, int page, unsigned int len)
{
	unsigned int i, src;

	for (i = 0; i < len; i++) {
		src = (unsigned int)(i < ARK_PAGE_SIZE / 2 ? src0[page] : src1[page]);
		buf[i] = blank[page] ? 0xff : (u8)((src * PAGE_ALL + i) * 2654435761u >> 24);
	}
}

static void ark_rt_hw_delay(struct ark_rt *rt, int mode)
{
	(void)rt;
	sim_delay_writes++;
	if (mode != ARK_RD_STOCK && mode != ARK_RD_MEASURE && mode != ARK_RD_SHORT)
		sim_delay_broken++;
	sim_delay_mode = mode;
}

/* when the ready bit first says ready, us after the command (large: never) */
static unsigned int sim_ready_at(void)
{
	switch (sim_rb) {
	case RB_STUCK_READY:
		return 0;
	case RB_STUCK_BUSY:
		return 1000000;
	case RB_EARLY:
		return sim_tr / 2;
	}
	return sim_tr;
}

static int ark_rt_hw_read(struct ark_rt *rt, u8 *buf, u8 *oob, int page, struct ark_page_res *r)
{
	bool fast = sim_is_fast();
	int f = fast ? (fault_fast[page] ? fault_fast[page] : fault_fast_all) : fault_stock[page];
	unsigned int delay = rt->stock_us, ready = sim_ready_at();
	int from = page;
	u8 tmp[PAGE_ALL];

	memset(r, 0, sizeof(*r));
	/* burst exactly inside the fast reads asked for (the fast fields written by the block) */
	if (rt->burst_now != (rt->burst && ark_rt_may_write(rt) && (sim_cr & ARK_CR_RD_MASK) == rt->fast_bits)) {
		printf("     sim: burst_now %d with fast %d, burst %d\n", rt->burst_now, fast, rt->burst);
		sim_burst_broken++;
	}
	reads_burst += rt->burst_now;
	if (sim_delay_mode != ARK_RD_STOCK && !fast) {
		printf("     sim: delay mode %d with the stock read timing\n", sim_delay_mode);
		sim_delay_broken++;
	}
	if (sim_delay_mode == ARK_RD_MEASURE) {	/* the driver: busy at 1 us, poll, data at >= stock */
		reads_measure++;
		r->rb_busy = ready > 1;
		r->rb_late = ready > rt->stock_us;
		r->ready_us = (r->rb_late ? rt->stock_us : ready > 1 ? ready : 1) + 1;
	} else if (sim_delay_mode == ARK_RD_SHORT) {
		reads_short++;
		delay = rt->short_us;
		if (ready > delay) {	/* the driver waits the stock delay and fails the read */
			r->not_ready = true;
			sim_reg = page;
			if (nlog < 256) {
				log_page[nlog] = page;
				log_mode[nlog] = sim_delay_mode;
				log_fast[nlog++] = fast;
			}
			return -EBUSY;
		}
	}
	if (delay < sim_tr) {	/* too early: the register still holds the page before */
		from = sim_reg;
		reads_early++;
	}
	sim_reg = page;
	if (fast)
		reads_fast++;
	else
		reads_stock++;
	if (!oob)
		reads_oob_null++;
	if (nlog < 256) {
		log_page[nlog] = page;
		log_mode[nlog] = sim_delay_mode;
		log_fast[nlog++] = fast;
	}
	content(tmp, from, PAGE_ALL);
	memcpy(buf, tmp, ARK_PAGE_SIZE);
	if (oob)
		memcpy(oob, tmp + ARK_PAGE_SIZE, ARK_OOB_SIZE);
	if (blank[from]) {
		r->erased_steps = 2;
		r->dirty = true;
	}
	if (base_flips[page]) {
		r->bitflips = r->data_bits = r->max_bitflips = base_flips[page];
		r->dirty = true;
	}
	switch (f) {
	case F_DATA:	/* a misread the decoder does not see */
		buf[100] ^= 0x10;
		break;
	case F_OOB:	/* a misread in the unprotected OOB */
		if (oob)
			oob[5] ^= 0x01;
		break;
	case F_UNCORR:
		r->failed++;
		r->dirty = true;
		break;
	case F_FLIPS:
		r->bitflips += 2;
		r->data_bits += 2;
		r->max_bitflips += 2;
		r->dirty = true;
		break;
	case F_FF:	/* sampled too early: the page reads as erased */
		memset(buf, 0xff, ARK_PAGE_SIZE);
		r->erased_steps = 2;
		r->dirty = true;
		break;
	case F_FF1:	/* only its second step does */
		memset(buf + ARK_PAGE_SIZE / 2, 0xff, ARK_PAGE_SIZE / 2);
		r->erased_steps = 1;
		r->dirty = true;
		break;
	case F_TIMEOUT:
		r->timeout = true;
		return -ETIMEDOUT;
	case F_ERR:
		return -EIO;
	}
	return r->max_bitflips;
}

static unsigned int sim_takes;

static unsigned int ark_rt_hw_take(unsigned int *slot)
{
	unsigned int v = *slot;

	sim_takes++;
	*slot = 0;
	return v;
}

static bool ark_rt_hw_usable(struct ark_rt *rt, int page)
{
	(void)rt;
	return !bad_block[page / 64];
}

/* data register stream for ark_read_words */
static u32 data_next, data_reads;

static u32 sim_data_read(const void *reg)
{
	(void)reg;
	data_reads++;
	return data_next++ * 0x01010101u + 0x03020100u;
}

/* ---- helpers ---- */
static struct ark_rt rt;
static u8 a[PAGE_ALL], b[PAGE_ALL], want[PAGE_ALL] __attribute__((aligned(4)));

static bool at_rest(void)
{
	return (sim_cr & ARK_CR_RD_MASK) == sim_allowed_bits[0] && sim_delay_mode == ARK_RD_STOCK &&
	       rt.delay_mode == ARK_RD_STOCK && !sim_delay_broken && !rt.burst_now && !sim_burst_broken;
}

static void setup(u32 cr, unsigned int trp, unsigned int treh)
{
	memset(&rt, 0, sizeof(rt));
	sim_reset(cr, trp, treh);
	ark_rt_init(&rt, cr, trp, treh);
}

/* with the driver's own candidate list (inside the block) */
static void selfcheck(void)
{
	ark_rt_selfcheck(&rt, ark_rt_check_pages, sizeof(ark_rt_check_pages) / sizeof(int), a, b);
}

static bool page_ok(int page, const u8 *buf, bool with_oob)
{
	u8 tmp[PAGE_ALL];

	content(tmp, page, PAGE_ALL);
	return !memcmp(buf, tmp, with_oob ? PAGE_ALL : ARK_PAGE_SIZE);
}

static void enable_fast(void)
{
	setup(ARK_NAND_CR_STOCK, 5, 4);
	selfcheck();
}

static void test_parse(void)
{
	static const struct { const char *s; int ok; unsigned int trp, treh; } t[] = {
		{ "stock", 1, 15, 15 }, { "stock\n", 1, 15, 15 }, { "5,4", 1, 5, 4 }, { "5,4\n", 1, 5, 4 },
		{ "4,3", 1, 4, 3 }, { "15,15", 1, 15, 15 }, { "12,12", 1, 12, 12 }, { "4,15", 1, 4, 15 },
		{ "3,3", 0, 0, 0 }, { "4,2", 0, 0, 0 }, { "2,1", 0, 0, 0 }, { "16,4", 0, 0, 0 },
		{ "5,16", 0, 0, 0 }, { "", 0, 0, 0 }, { "5", 0, 0, 0 }, { "5,", 0, 0, 0 }, { ",4", 0, 0, 0 },
		{ "a,b", 0, 0, 0 }, { "5,4,3", 0, 0, 0 }, { "5;4", 0, 0, 0 }, { " 5,4", 0, 0, 0 },
		{ "5,4\n\n", 0, 0, 0 }, { "0005,4", 0, 0, 0 }, { "-5,4", 0, 0, 0 }, { "stockx", 0, 0, 0 },
		{ "Stock", 0, 0, 0 }, { "4294967301,4", 0, 0, 0 },
	};
	unsigned int i, trp, treh;
	char what[80];

	for (i = 0; i < sizeof(t) / sizeof(t[0]); i++) {
		int ret;

		trp = treh = 99;
		ret = ark_rt_parse(t[i].s, &trp, &treh);
		snprintf(what, sizeof(what), "parse \"%s\" %s", t[i].s[0] == '\n' ? "\\n" : t[i].s,
			 t[i].ok ? "accepted" : "refused");
		for (char *c = what; *c; c++)
			if (*c == '\n')
				*c = '|';
		check(t[i].ok ? (ret == 0 && trp == t[i].trp && treh == t[i].treh) : (ret == -EINVAL && trp == 99),
		      what);
	}
}

static void test_enable(void)
{
	struct ark_page_res r;
	bool fell, order = true;
	unsigned int i;
	u8 *page = a;
	int ret;

	enable_fast();
	check(rt.state == ARK_RT_FAST && rt.fast, "normal: self-check passes, fast timing on");
	check(rt.sc_compared == ARK_RT_CHECK_PAGES && !rt.sc_blank && !rt.sc_skipped, "normal: 4 pages compared");
	check(reads_stock == 4 && reads_fast == 4, "normal: self-check costs 4 stock + 4 fast page reads");
	for (i = 0; i + 1 < nlog; i += 2)
		order = order && !log_fast[i] && log_fast[i + 1] && log_page[i] == log_page[i + 1];
	check(order && nlog == 8, "normal: each page read at stock directly before it is read fast");
	check(log_page[0] == 832 && log_page[1] == 832 && log_page[2] == 64, "normal: candidates kernel/U-Boot alternating");
	check(rt.fast_bits == 0x00054000 && rt.stock_bits == 0x000ff000, "normal: fields 5,4 and stock 15,15");
	check(sim_writes == 8 && rt.cr_writes == 8, "normal: 8 NAND_CR writes (fast, stock per page)");
	check(at_rest() && sim_cr == ARK_NAND_CR_STOCK, "normal: NAND_CR back at 0x006fffff after the self-check");
	sim_writes = 0;
	reads_fast = reads_stock = 0;
	ret = ark_rt_read(&rt, page, NULL, 2000, &r, &fell);
	check(ret == 0 && !fell && page_ok(2000, page, false), "normal: ECC page read returns the data");
	check(reads_fast == 1 && reads_stock == 0, "normal: the read ran at the fast timing");
	check(sim_writes == 2 && at_rest(), "normal: fast during the read, stock right after");
	check(reads_oob_null == 1, "normal: no OOB asked, none passed down (second OOB read skipped)");
	ret = ark_rt_read(&rt, a, a + ARK_PAGE_SIZE, 2001, &r, &fell);
	check(ret == 0 && page_ok(2001, a, true), "normal: with OOB asked, data and OOB returned");
	check(rt.fast_pages == 2 && rt.fallbacks == 0, "normal: counters");
	check(!sim_rule_broken, "normal: no NAND_CR write touched other fields");
}

static void test_wrong_start(void)
{
	static const u32 vals[] = { 0x00643334, 0x00ffffff, 0x006fffff | (1u << 23), 0x006ffffe, 0 };
	struct ark_page_res r;
	bool fell, all = true;
	unsigned int i;

	for (i = 0; i < sizeof(vals) / sizeof(vals[0]); i++) {
		setup(vals[i], 5, 4);
		selfcheck();
		ark_rt_read(&rt, a, NULL, 2000, &r, &fell);
		ark_rt_read_stock(&rt, a, NULL, 2000, &r);
		/* (the simulator calls any read field other than 15,15 "fast": not used here) */
		all = all && rt.state == ARK_RT_CR_UNEXPECTED && !rt.fast && sim_writes == 0 && sim_cr == vals[i] &&
		      reads_fast + reads_stock == 2 && !rt.cr_writes && !rt.fast_pages;
	}
	check(all, "wrong start value (5 values, incl. a chip select bit): NAND_CR never written, self-check not run");
	setup(ARK_NAND_CR_STOCK, 15, 15);
	selfcheck();
	ark_rt_read(&rt, a, NULL, 2000, &r, &fell);
	check(rt.state == ARK_RT_STOCK && sim_writes == 0 && reads_stock == 1 && reads_fast == 0,
	      "read_timing=stock: NAND_CR never written, no self-check reads");
}

static void test_selfcheck_fail(void)
{
	struct ark_page_res r;
	bool fell;

	setup(ARK_NAND_CR_STOCK, 5, 4);
	fault_fast[64] = F_DATA;
	selfcheck();
	check(rt.state == ARK_RT_CHECK_FAILED && !rt.fast && rt.sc_page == 64 && rt.sc_compared == 1 &&
	      !strcmp(rt.sc_why, "different data"), "self-check: different data at fast -> stock, page named");
	check(at_rest() && reads_fast == 2, "self-check: stops at the first difference, NAND_CR at stock");
	sim_writes = reads_fast = 0;
	ark_rt_read(&rt, a, NULL, 64, &r, &fell);
	check(reads_fast == 0 && sim_writes == 0 && !fell && page_ok(64, a, false),
	      "self-check failed: later reads at stock, no NAND_CR write");

	setup(ARK_NAND_CR_STOCK, 5, 4);
	fault_fast[833] = F_FLIPS;
	selfcheck();
	check(rt.state == ARK_RT_CHECK_FAILED && rt.sc_page == 833 && !strcmp(rt.sc_why, "more corrected bits"),
	      "self-check: extra corrected bits at fast -> stock");

	setup(ARK_NAND_CR_STOCK, 5, 4);
	fault_fast[65] = F_OOB;
	selfcheck();
	check(rt.state == ARK_RT_CHECK_FAILED && rt.sc_page == 65 && !strcmp(rt.sc_why, "different data"),
	      "self-check: a difference in the OOB alone at fast -> stock");

	setup(ARK_NAND_CR_STOCK, 5, 4);
	base_flips[832] = 1;
	base_flips[64] = 2;
	selfcheck();
	check(rt.state == ARK_RT_FAST, "self-check: worn pages with the same corrected bits at both timings pass");

	setup(ARK_NAND_CR_STOCK, 5, 4);
	fault_fast[832] = F_UNCORR;
	selfcheck();
	check(rt.state == ARK_RT_CHECK_FAILED && !strcmp(rt.sc_why, "uncorrectable step"),
	      "self-check: uncorrectable at fast -> stock");

	setup(ARK_NAND_CR_STOCK, 5, 4);
	fault_fast[65] = F_TIMEOUT;
	selfcheck();
	check(rt.state == ARK_RT_CHECK_FAILED && rt.sc_page == 65 && !strcmp(rt.sc_why, "read error or timeout"),
	      "self-check: decoder timeout at fast -> stock");

	setup(ARK_NAND_CR_STOCK, 5, 4);
	fault_fast[832] = F_ERR;
	selfcheck();
	check(rt.state == ARK_RT_CHECK_FAILED, "self-check: read error at fast -> stock");
	check(!sim_rule_broken && at_rest(), "self-check failures: no write touched other fields, NAND_CR at stock");
}

static void test_blank(void)
{
	int p;

	setup(ARK_NAND_CR_STOCK, 5, 4);
	for (p = 832; p < 836; p++)
		blank[p] = true;
	selfcheck();
	check(rt.state == ARK_RT_FAST && rt.sc_blank == 4 && rt.sc_compared == 4,
	      "blank: 4 blank kernel pages skipped, U-Boot pages compared, fast on");
	check(reads_fast == 4, "blank: blank pages are never read fast");

	setup(ARK_NAND_CR_STOCK, 5, 4);
	for (p = 0; p < NPAGES; p++)
		blank[p] = true;
	selfcheck();
	check(rt.state == ARK_RT_INCONCLUSIVE && !rt.fast && rt.sc_blank == 16 && reads_fast == 0 &&
	      reads_stock == 16 && sim_writes == 0, "blank: all candidates blank -> inconclusive, stock, no NAND_CR write");

	setup(ARK_NAND_CR_STOCK, 5, 4);
	bad_block[832 / 64] = true;
	selfcheck();
	check(rt.state == ARK_RT_FAST && rt.sc_skipped == 4 && reads_stock == 4,
	      "bad block: the kernel's first block is bad -> skipped unread, fast on with the next block and U-Boot");

	setup(ARK_NAND_CR_STOCK, 5, 4);
	fault_stock[832] = F_UNCORR;
	fault_stock[64] = F_TIMEOUT;
	selfcheck();
	check(rt.state == ARK_RT_FAST && rt.sc_skipped == 2 && reads_fast == 4,
	      "unreadable at stock: skipped (not a timing question), never read fast");

	setup(ARK_NAND_CR_STOCK, 5, 4);
	for (p = 0; p < NPAGES; p++)
		if (p != 832)
			blank[p] = true;
	selfcheck();
	check(rt.state == ARK_RT_INCONCLUSIVE && rt.sc_compared == 1, "one non-blank page only -> inconclusive, stock");
	check(!sim_rule_broken && at_rest(), "blank/bad: NAND_CR rules kept");
}

static void test_fallback(void)
{
	struct ark_page_res r;
	bool fell;
	unsigned int i, w;
	int ret;

	enable_fast();
	fault_fast[2000] = F_UNCORR;
	reads_fast = reads_stock = 0;
	ret = ark_rt_read(&rt, a, NULL, 2000, &r, &fell);
	check(fell && ret == 0 && r.failed == 0 && !r.timeout && page_ok(2000, a, false),
	      "run time: uncorrectable at fast, clean at stock -> the stock result is returned");
	check(reads_fast == 1 && reads_stock == 1 && log_page[nlog - 1] == 2000 && !log_fast[nlog - 1],
	      "run time: the same page read again at stock");
	check(rt.state == ARK_RT_FELL_BACK && !rt.fast && rt.fallbacks == 1 && rt.fallback_page == 2000 &&
	      rt.fallback_failed == 1, "run time: fallback recorded with its page");
	check(at_rest(), "run time: NAND_CR at stock after the fallback");

	/* permanent */
	w = sim_writes;
	reads_fast = 0;
	fault_fast[2000] = F_NONE;
	for (i = 0; i < 100; i++)
		ark_rt_read(&rt, a, NULL, 2100 + i, &r, &fell);
	selfcheck();
	ark_rt_read(&rt, a, NULL, 2000, &r, &fell);
	check(reads_fast == 0 && sim_writes == w && rt.fallbacks == 1 && rt.state == ARK_RT_FELL_BACK && !fell,
	      "fallback is permanent: 101 more reads at stock, no NAND_CR write, the self-check cannot re-enable");

	enable_fast();
	fault_fast[2001] = F_UNCORR;
	fault_stock[2001] = F_UNCORR;
	ret = ark_rt_read(&rt, a, NULL, 2001, &r, &fell);
	check(fell && ret == 0 && r.failed == 1 && rt.fallback_failed == 1,
	      "uncorrectable at both timings: the stock read's uncorrectable step is returned (counted once)");

	enable_fast();
	fault_fast[2002] = F_TIMEOUT;
	ret = ark_rt_read(&rt, a, NULL, 2002, &r, &fell);
	check(fell && ret == 0 && !r.timeout && rt.fallback_ret == -ETIMEDOUT && page_ok(2002, a, false),
	      "decoder timeout at fast: fallback, the stock result returned without the timeout");

	enable_fast();
	fault_fast[2003] = F_TIMEOUT;
	fault_stock[2003] = F_TIMEOUT;
	ret = ark_rt_read(&rt, a, NULL, 2003, &r, &fell);
	check(fell && ret == -ETIMEDOUT && r.timeout, "timeout at both timings: the stock timeout is returned");

	enable_fast();
	fault_fast[2004] = F_ERR;
	ret = ark_rt_read(&rt, a, a + ARK_PAGE_SIZE, 2004, &r, &fell);
	check(fell && ret == 0 && page_ok(2004, a, true), "any read error at fast: fallback, data and OOB from stock");

	enable_fast();
	fault_fast[2005] = F_FLIPS;
	reads_fast = reads_stock = 0;
	ret = ark_rt_read(&rt, a, NULL, 2005, &r, &fell);
	check(fell && ret == 0 && !rt.fast && rt.rechecks == 1 && reads_stock == 1 && page_ok(2005, a, false) &&
	      !strcmp(rt.fallback_why, "more corrected bits than at stock") && rt.note_off,
	      "two corrected bits at fast that stock does not have: read again at stock, fallback");
	enable_fast();
	base_flips[2010] = 2;
	reads_fast = reads_stock = 0;
	ret = ark_rt_read(&rt, a, NULL, 2010, &r, &fell);
	check(!fell && ret == 2 && rt.fast && rt.rechecks == 1 && reads_stock == 1 && !rt.note[0],
	      "two corrected bits at both timings (wear): read again at stock, its result returned, fast stays on");
	base_flips[2011] = 1;
	reads_stock = 0;
	ret = ark_rt_read(&rt, a, NULL, 2011, &r, &fell);
	check(!fell && ret == 1 && rt.fast && rt.rechecks == 1 && reads_stock == 0,
	      "one corrected bit at fast: returned as it is, no re-read");

	enable_fast();
	fault_fast[2007] = F_FF;
	ret = ark_rt_read(&rt, a, NULL, 2007, &r, &fell);
	check(fell && ret == 0 && !r.erased_steps && rt.fallbacks == 1 && page_ok(2007, a, false),
	      "a written page that reads as erased at fast: fallback, the stock data returned");
	enable_fast();
	fault_fast[2008] = F_FF1;
	ret = ark_rt_read(&rt, a, NULL, 2008, &r, &fell);
	check(fell && ret == 0 && rt.fallback_page == 2008 && page_ok(2008, a, false),
	      "the same with one step of the two");
	enable_fast();
	blank[2009] = true;
	reads_fast = reads_stock = 0;
	ret = ark_rt_read(&rt, a, NULL, 2009, &r, &fell);
	check(!fell && ret == 0 && rt.fast && r.erased_steps == 2 && reads_fast == 1 && reads_stock == 1 &&
	      page_ok(2009, a, false), "a page that is erased: confirmed at stock, the fast timing stays on");

	enable_fast();
	fault_fast[2006] = F_DATA;
	ark_rt_read(&rt, a, NULL, 2006, &r, &fell);
	check(!fell && !page_ok(2006, a, false),
	      "limit: a misread the decoder does not flag is not caught at run time (the self-check's job)");
	check(!sim_rule_broken && at_rest(), "fallback: NAND_CR rules kept");
}

static void test_verify(void)
{
	struct ark_page_res r;
	bool fell;
	int ret;

	enable_fast();
	content(want, 7000, ARK_PAGE_SIZE);
	fault_fast_all = F_FLIPS;	/* at fast every page has two extra corrected bits */
	fault_fast[7000] = F_UNCORR;
	reads_fast = reads_stock = 0;
	sim_writes = 0;
	ret = ark_rt_read_stock(&rt, a, NULL, 7000, &r);
	check(ark_rt_verify_ok(ret, &r, a, want) && reads_fast == 0 && reads_stock == 1 && sim_writes == 0,
	      "write read-back with fast on and faults at fast: read at stock, verify passes, no NAND_CR write");
	check(rt.fast && rt.fallbacks == 0, "write read-back: does not touch the fast timing or the fallback");
	want[5] ^= 1;
	ret = ark_rt_read_stock(&rt, a, NULL, 7000, &r);
	check(!ark_rt_verify_ok(ret, &r, a, want), "write read-back: a real difference still fails the verify");
	want[5] ^= 1;
	base_flips[7000] = ARK_RT_VERIFY_FLIPS + 1;
	ret = ark_rt_read_stock(&rt, a, NULL, 7000, &r);
	check(!ark_rt_verify_ok(ret, &r, a, want), "write read-back: four corrected bits in a step at stock fail it");
	base_flips[7000] = ARK_RT_VERIFY_FLIPS;
	ret = ark_rt_read_stock(&rt, a, NULL, 7000, &r);
	check(ark_rt_verify_ok(ret, &r, a, want), "write read-back: three corrected bits at stock pass");
	want[5] ^= 1;
	check(!ark_rt_verify_ok(ret, &r, a, want), "write read-back: three corrected bits and other data fail it");
	want[5] ^= 1;
	base_flips[7000] = 0;
	fault_stock[7000] = F_TIMEOUT;
	ret = ark_rt_read_stock(&rt, a, NULL, 7000, &r);
	check(!ark_rt_verify_ok(ret, &r, a, want), "write read-back: a timeout at stock fails it");
	fault_stock[7000] = F_NONE;

	/* NAND_CR somehow at the fast timing: the read-back forces stock first */
	sim_cr = (sim_cr & ~ARK_CR_RD_MASK) | rt.fast_bits;
	reads_fast = 0;
	ret = ark_rt_read_stock(&rt, a, NULL, 7000, &r);
	check(ark_rt_verify_ok(ret, &r, a, want) && reads_fast == 0 && at_rest(),
	      "write read-back: forces the stock timing if the fast one were left in force");

	/* fallback during a write sequence: fast read fails, then the read-back */
	fault_fast_all = F_NONE;
	fault_fast[7001] = F_UNCORR;
	ark_rt_read(&rt, a, NULL, 7001, &r, &fell);
	ret = ark_rt_read_stock(&rt, a, NULL, 7000, &r);
	check(fell && rt.fallbacks == 1 && ark_rt_verify_ok(ret, &r, a, want),
	      "fallback during writing: the read-back after it is at stock and passes");
	check(!sim_rule_broken, "verify: NAND_CR rules kept");
}

static void test_other_fields(void)
{
	struct ark_page_res r;
	bool fell;

	enable_fast();
	sim_cr |= 1u << 23;	/* a chip select bit set by someone between reads */
	sim_rule_broken = 0;
	ark_rt_read(&rt, a, NULL, 2000, &r, &fell);
	check(!sim_rule_broken && (sim_cr & (1u << 23)) && at_rest(),
	      "other fields: a chip select bit set between reads survives the timing writes");
	sim_cr = (sim_cr & ~((1u << 23) | 0xfffu)) | 0x00000123;	/* write fields changed */
	ark_rt_read(&rt, a, NULL, 2001, &r, &fell);
	check(!sim_rule_broken && (sim_cr & 0xfff) == 0x123, "other fields: changed write fields survive too");
}

static void test_words(void)
{
	static u8 al[2112] __attribute__((aligned(8)));
	static u8 un[2120] __attribute__((aligned(8)));
	static const int lens[] = { 2048, 1024, 64, 13, 16, 3, 1, 0 };
	unsigned int i;
	int k, j;
	bool ok = true, count = true;

	for (k = 0; k < (int)(sizeof(lens) / sizeof(lens[0])); k++) {
		for (j = 1; j < 4; j++) {
			memset(al, 0xaa, sizeof(al));
			memset(un, 0xaa, sizeof(un));
			data_next = 0;
			data_reads = 0;
			ark_read_words(0, al, lens[k]);
			count = count && data_reads == (unsigned int)(lens[k] + 3) / 4;
			data_next = 0;
			ark_read_words(0, un + j, lens[k]);
			ok = ok && !memcmp(al, un + j, lens[k]) && un[j + lens[k]] == 0xaa && al[lens[k]] == 0xaa &&
			     un[j - 1] == 0xaa;
		}
	}
	data_next = 0;
	ark_read_words(0, al, 16);
	for (i = 0; i < 16; i++)
		ok = ok && al[i] == (u8)(i % 4 + i / 4);	/* little-endian: word n = n*0x01010101 + 0x03020100 */
	check(ok, "read words: aligned (word stores) and unaligned (byte stores) give the same bytes, no overrun");
	check(count, "read words: one register read per word, one more for a partial word");

	/* the burst copy: the same bytes, the same number of register reads, one barrier per copy */
	ok = count = true;
	for (k = 0; k < (int)(sizeof(lens) / sizeof(lens[0])); k++) {
		for (j = 0; j < 4; j++) {
			unsigned int n_word, n_burst, rmbs;

			memset(al, 0xaa, sizeof(al));
			memset(un, 0xaa, sizeof(un));
			data_next = data_reads = 0;
			ark_read_words(0, al, lens[k]);
			n_word = data_reads;
			data_next = data_reads = 0;
			rmbs = sim_rmbs;
			ark_read_words_burst(0, un + j, lens[k]);
			n_burst = data_reads;
			ok = ok && !memcmp(al, un + j, lens[k]) && un[j + lens[k]] == 0xaa && (j == 0 || un[j - 1] == 0xaa);
			count = count && n_word == n_burst && sim_rmbs - rmbs == (lens[k] >= 4 ? 1u : 0u);
		}
	}
	check(ok, "burst copy: the same bytes as the per-word copy at every length (2048, 1024, 64, 13, 16, 3, 1, 0) and alignment, no overrun");
	check(count, "burst copy: the same number of register reads, one barrier after the words");
	sim_readsl_calls = 0;
	data_next = 0;
	ark_read_words_burst(0, al, 13);
	check(sim_readsl_calls == 1 && data_next == 4 && al[12] == (u8)(3 + 0),
	      "burst copy: 13 ECC bytes = 3 words by readsl + 1 word for the tail (16 bytes clocked, as stock)");
}

static void test_burst(void)
{
	struct ark_page_res r;
	bool fell;
	unsigned int i;
	int ret;

	setup(ARK_NAND_CR_STOCK, 5, 4);
	rt.burst = true;
	selfcheck();
	check(rt.state == ARK_RT_FAST && reads_burst == 4 && reads_fast == 4,
	      "burst: the self-check's 4 fast reads use the burst copy, its stock reads do not");
	check(at_rest() && !rt.burst_now, "burst: off at rest after the self-check");
	ret = ark_rt_read(&rt, a, NULL, 2000, &r, &fell);
	check(ret == 0 && !fell && page_ok(2000, a, false) && reads_burst == 5 && rt.burst_pages == 1 && at_rest(),
	      "burst: an ECC page read at the fast timing copies with burst, off right after");
	ark_rt_read_stock(&rt, a, NULL, 2001, &r);
	check(reads_burst == 5 && at_rest(), "burst: the write read-back (stock) never uses it");
	fault_fast[2002] = F_UNCORR;
	ret = ark_rt_read(&rt, a, NULL, 2002, &r, &fell);
	check(fell && ret == 0 && page_ok(2002, a, false) && reads_burst == 6 && at_rest(),
	      "burst: a failed fast read is read again at stock per word, fallback");
	for (i = 0; i < 20; i++)
		ark_rt_read(&rt, a, NULL, 2100 + (int)i, &r, &fell);
	check(reads_burst == 6 && !rt.burst_now, "burst: ends with the fast timing");

	/* the self-check failing with burst on: stock, no burst after it */
	setup(ARK_NAND_CR_STOCK, 5, 4);
	rt.burst = true;
	fault_fast[64] = F_DATA;
	selfcheck();
	ark_rt_read(&rt, a, NULL, 2000, &r, &fell);
	check(rt.state == ARK_RT_CHECK_FAILED && reads_burst == 2 && at_rest(),
	      "burst: a failed self-check leaves stock and no burst (2 burst reads were the check's)");
	/* read_timing=stock or a wrong NAND_CR: burst never in force, even if asked */
	setup(ARK_NAND_CR_STOCK, 15, 15);
	rt.burst = true;
	selfcheck();
	ark_rt_read(&rt, a, NULL, 2000, &r, &fell);
	setup(0x00643334, 5, 4);
	rt.burst = true;
	selfcheck();
	ark_rt_read(&rt, a, NULL, 2000, &r, &fell);
	check(reads_burst == 0 && !sim_burst_broken, "burst: never with read_timing=stock or a NAND_CR that was not stock");
	/* burst off: the fast timing as before */
	enable_fast();
	ark_rt_read(&rt, a, NULL, 2000, &r, &fell);
	check(reads_burst == 0 && rt.fast_pages == 1 && !rt.burst_pages && at_rest(), "burst off: fast reads copy per word");
}

/* ---- the read delay ---- */
static const u8 id_ok[8] = { 0x01, 0xf1, 0x80, 0x1d, 0x01, 0xf1, 0x80, 0x1d };
static u8 c[PAGE_ALL];

static void delaycheck(void)
{
	ark_rt_delaycheck(&rt, ark_rt_check_pages, sizeof(ark_rt_check_pages) / sizeof(int), a, b, c);
}

/* the probe's order: decide, timing self-check (measuring the bit), pair self-check */
static void probe_delay(unsigned int onfi_tr)
{
	setup(ARK_NAND_CR_STOCK, 5, 4);
	ark_rt_delay_init(&rt, true, id_ok, onfi_tr, 65, false);
}

static void enable_short(void)
{
	probe_delay(25);
	selfcheck();
	delaycheck();
}

static void test_delay_init(void)
{
	static const u8 id_other[4] = { 0x01, 0xf1, 0x00, 0x1d };
	static const u8 id_other2[4] = { 0xec, 0xf1, 0x80, 0x1d };
	struct { const u8 *id; unsigned int tr, stock; bool asked, rbp; int want; unsigned int us; const char *what; } t[] = {
		{ id_ok, 25, 65, true, false, ARK_DL_PENDING, 35, "ONFI tR 25: short delay 35 us may be tried" },
		{ id_ok, 20, 65, true, false, ARK_DL_PENDING, 30, "ONFI tR 20: 30 us" },
		{ id_ok, 1, 65, true, false, ARK_DL_PENDING, 11, "ONFI tR 1: 11 us" },
		{ id_ok, 25, 65, false, false, ARK_DL_STOCK, 0, "read_delay=stock: stock" },
		{ id_other, 25, 65, true, false, ARK_DL_CHIP, 0, "another READID byte 2: refused" },
		{ id_other2, 25, 65, true, false, ARK_DL_CHIP, 0, "another maker: refused" },
		{ id_ok, 0, 65, true, false, ARK_DL_ONFI, 0, "no ONFI tR: refused" },
		{ id_ok, 26, 65, true, false, ARK_DL_ONFI, 0, "ONFI tR 26: refused" },
		{ id_ok, 200, 65, true, false, ARK_DL_ONFI, 0, "ONFI tR 200: refused" },
		{ id_ok, 25, 65, true, true, ARK_DL_SETUP, 0, "rb_poll=1: refused" },
		{ id_ok, 25, 100, true, false, ARK_DL_SETUP, 0, "chip_delay_us=100: refused (stock delay kept as asked)" },
		{ id_ok, 25, 30, true, false, ARK_DL_SETUP, 0, "chip_delay_us=30: refused" },
	};
	char what[120];

	for (unsigned int i = 0; i < sizeof(t) / sizeof(t[0]); i++) {
		setup(ARK_NAND_CR_STOCK, 5, 4);
		ark_rt_delay_init(&rt, t[i].asked, t[i].id, t[i].tr, t[i].stock, t[i].rbp);
		snprintf(what, sizeof(what), "delay init: %s", t[i].what);
		check(rt.dstate == t[i].want && rt.short_us == t[i].us && sim_delay_writes == 0 && !rt.short_on, what);
	}
}

static void test_delay_enable(void)
{
	struct ark_page_res r;
	bool fell, pairs = true, measured = true;
	unsigned int i, n0;
	int ret;

	enable_short();
	check(rt.state == ARK_RT_FAST && rt.dstate == ARK_DL_SHORT && rt.short_on && rt.short_us == 35,
	      "delay: both self-checks pass (tR 22, ONFI 25), short delay 35 us on");
	check(rt.rb_reads == 4 && rt.rb_busy == 4 && !rt.rb_late && rt.rb_ready_max_us == 23,
	      "delay: the timing self-check saw the ready bit busy then ready in its 4 fast reads");
	for (i = 0; i < 8; i++)
		measured = measured && (log_fast[i] ? log_mode[i] == ARK_RD_MEASURE : log_mode[i] == ARK_RD_STOCK);
	check(measured && reads_measure == 4, "delay: only the timing self-check's fast reads look at the bit");
	check(rt.dc_compared == 4 && !rt.dc_similar && reads_short == 4 && !reads_early,
	      "delay: the pair self-check read 4 pages with the short delay, none too early");
	/* stock A, stock B, short A, short B; A != B */
	for (i = 8; i + 3 < nlog; i += 4)
		pairs = pairs && log_mode[i] == ARK_RD_STOCK && log_mode[i + 1] == ARK_RD_STOCK &&
			log_mode[i + 2] == ARK_RD_SHORT && log_mode[i + 3] == ARK_RD_SHORT &&
			log_page[i] == log_page[i + 2] && log_page[i + 1] == log_page[i + 3] &&
			log_page[i] != log_page[i + 1] && log_fast[i + 2] && log_fast[i + 3] && !log_fast[i];
	check(pairs && nlog == 16, "delay: pairs read stock A, stock B, short A, short B (each short read follows the other page)");
	check(at_rest(), "delay: stock delay and stock timing at rest after the self-checks");
	n0 = reads_short;
	ret = ark_rt_read(&rt, a, NULL, 3000, &r, &fell);
	check(ret == 0 && !fell && page_ok(3000, a, false) && reads_short == n0 + 1 && log_mode[nlog - 1] == ARK_RD_SHORT &&
	      log_fast[nlog - 1], "delay: an ECC page read runs at the fast timing with the short delay");
	check(at_rest() && rt.short_pages == 1 && rt.fast_pages == 1, "delay: stock delay at rest after it, counted");
	for (i = 0; i < 50; i++)
		ark_rt_read(&rt, a, NULL, 3001 + (int)i, &r, &fell);
	check(page_ok(3050, a, false) && !reads_early && rt.short_pages == 51 && rt.dstate == ARK_DL_SHORT,
	      "delay: 50 more reads, none too early");
	check(!sim_rule_broken && !sim_delay_broken, "delay: NAND_CR and delay rules kept");
}

static void test_delay_too_early(void)
{
	struct ark_page_res r;
	bool fell;
	int ret;

	/* the chip is slower than the short delay and the bit lies (ready at tR / 2) */
	probe_delay(25);
	sim_tr = 40;
	sim_rb = RB_EARLY;
	selfcheck();
	check(rt.state == ARK_RT_FAST && rt.rb_busy == 4 && rt.rb_ready_max_us <= 30,
	      "too early: the lying bit passes the timing self-check (ready at 20 us)");
	delaycheck();
	check(reads_early == 1 && rt.dstate == ARK_DL_CHECK_FAILED && !rt.short_on && !strcmp(rt.dc_why, "different data") &&
	      rt.dc_page == 832, "too early: the pair self-check gets page 64 for 832 and refuses the short delay");
	check(rt.state == ARK_RT_FAST && rt.fast && at_rest(), "too early: the fast timing stays, delay at stock");
	reads_early = 0;
	ret = ark_rt_read(&rt, a, NULL, 3000, &r, &fell);
	check(ret == 0 && !fell && !reads_early && page_ok(3000, a, false) && log_mode[nlog - 1] == ARK_RD_STOCK,
	      "too early: later reads use the stock delay and are right");

	/* the same with the bit correct: the timing self-check already sees the slow chip */
	probe_delay(25);
	sim_tr = 40;
	selfcheck();
	delaycheck();
	check(rt.dstate == ARK_DL_RB_UNPROVEN && rt.rb_ready_max_us == 41 && !reads_short && rt.state == ARK_RT_FAST,
	      "slow chip (tR 40 > ONFI 25 + 5): refused before any short read, fast timing kept");

	/* why pairs: the same page twice cannot see a too-early read */
	probe_delay(25);
	sim_tr = 40;
	rt.short_us = 35;
	rt.short_on = true;
	rt.state = ARK_RT_FAST;
	rt.fast = true;
	sim_rb = RB_STUCK_READY;
	ark_rt_read_stock(&rt, a, a + ARK_PAGE_SIZE, 900, &r);
	reads_early = 0;
	ark_rt_read(&rt, b, b + ARK_PAGE_SIZE, 900, &r, &fell);
	check(reads_early == 1 && !memcmp(a, b, PAGE_ALL) && !fell,
	      "limit shown: a too-early read of the page read just before returns equal data (a same-page check passes)");
	ark_rt_read(&rt, b, NULL, 901, &r, &fell);
	check(reads_early == 2 && !page_ok(901, b, false) && !fell,
	      "limit: bit stuck at ready AND chip slower than ONFI tR + 10 after the probe: the previous page is returned unseen");
}

static void test_delay_rb(void)
{
	probe_delay(25);
	sim_rb = RB_STUCK_READY;
	selfcheck();
	delaycheck();
	check(rt.state == ARK_RT_FAST && rt.dstate == ARK_DL_RB_UNPROVEN && rt.rb_busy == 0 && !reads_short,
	      "ready bit stuck at ready: never busy, refused; fast timing kept");
	probe_delay(25);
	sim_rb = RB_STUCK_BUSY;
	selfcheck();
	delaycheck();
	check(rt.state == ARK_RT_FAST && rt.dstate == ARK_DL_RB_UNPROVEN && rt.rb_late == 4 && !reads_short,
	      "ready bit stuck at busy: late, refused; fast timing kept (the data waited the stock delay)");
	check(!reads_early && at_rest(), "ready bit faults: no read too early, rest at stock");

	/* the timing self-check fails: the pair check never runs */
	probe_delay(25);
	fault_fast[64] = F_DATA;
	selfcheck();
	delaycheck();
	check(rt.state == ARK_RT_CHECK_FAILED && rt.dstate == ARK_DL_NO_FAST && !reads_short && at_rest(),
	      "timing self-check failed: no short delay");
	/* read_delay=stock: nothing of this runs, the timing self-check is as before */
	setup(ARK_NAND_CR_STOCK, 5, 4);
	ark_rt_delay_init(&rt, false, id_ok, 25, 65, false);
	selfcheck();
	delaycheck();
	check(rt.state == ARK_RT_FAST && rt.dstate == ARK_DL_STOCK && sim_delay_writes == 0 && !reads_measure &&
	      reads_stock == 4 && reads_fast == 4, "read_delay=stock: no delay change at all, self-check as before");
}

static void test_delay_pairs(void)
{
	int p;

	/* the second step of 64 equal to that of 832: not a pair, the next page is taken */
	probe_delay(25);
	src1[64] = 832;
	selfcheck();
	delaycheck();
	check(rt.dstate == ARK_DL_SHORT && rt.dc_similar == 1 && rt.dc_compared == 4,
	      "pairs: a page with one step equal to its partner's is not used, the next is");
	/* every candidate equal: no pair */
	probe_delay(25);
	for (p = 0; p < NPAGES; p++)
		src0[p] = src1[p] = 7;
	selfcheck();
	delaycheck();
	check(rt.state == ARK_RT_FAST && rt.dstate == ARK_DL_INCONCLUSIVE && !reads_short && !rt.short_on,
	      "pairs: all pages equal -> inconclusive, never a short read");
	/* blank and bad candidates */
	probe_delay(25);
	for (p = 832; p < 836; p++)
		blank[p] = true;
	bad_block[64 / 64] = true;
	selfcheck();
	delaycheck();
	check(rt.dstate == ARK_DL_SHORT && rt.dc_blank == 4 && rt.dc_skipped == 4 && rt.dc_compared == 4,
	      "pairs: blank and bad pages skipped, pairs from the next blocks");
	probe_delay(25);
	for (p = 0; p < NPAGES; p++)
		if (p != 832 && p != 64 && p != 833)
			blank[p] = true;
	selfcheck();
	check(rt.state == ARK_RT_INCONCLUSIVE, "pairs: (3 non-blank pages: the timing check is inconclusive too)");
	probe_delay(25);
	for (p = 0; p < NPAGES; p++)
		if (p != 832 && p != 64 && p != 833 && p != 65 && p != 834)
			blank[p] = true;
	fault_stock[834] = F_NONE;
	selfcheck();
	delaycheck();
	check(rt.state == ARK_RT_FAST && rt.dstate == ARK_DL_SHORT, "pairs: 4 non-blank pages make two pairs");
	probe_delay(25);
	fault_fast[65] = F_UNCORR;
	rt.state = ARK_RT_FAST;	/* (as if the timing self-check had passed) */
	rt.fast = true;
	rt.rb_reads = rt.rb_busy = 4;
	rt.rb_ready_max_us = 23;
	delaycheck();
	check(rt.dstate == ARK_DL_CHECK_FAILED && rt.dc_page == 65 && !strcmp(rt.dc_why, "uncorrectable step") &&
	      rt.dc_compared == 3, "pairs: an uncorrectable short read (second pair, second page) fails the check, page named");
	probe_delay(25);
	rt.state = ARK_RT_FAST;
	rt.fast = true;
	rt.rb_reads = rt.rb_busy = 3;
	rt.rb_ready_max_us = 23;
	delaycheck();
	check(rt.dstate == ARK_DL_RB_UNPROVEN && !reads_short, "pairs: fewer than 4 ready bit observations -> refused");
	check(!sim_rule_broken && at_rest(), "pairs: rules kept");
}

static void test_delay_runtime(void)
{
	struct ark_page_res r;
	bool fell;
	int ret;

	/* the chip slows down after the probe; the bit is right: caught at the read */
	enable_short();
	sim_tr = 40;
	ret = ark_rt_read(&rt, a, a + ARK_PAGE_SIZE, 3000, &r, &fell);
	check(fell && ret == 0 && page_ok(3000, a, true) && !reads_early && rt.fallback_ret == -EBUSY,
	      "run time: busy after the short delay -> the page read again at stock, right data");
	check(rt.state == ARK_RT_FELL_BACK && rt.dstate == ARK_DL_FELL_BACK && !rt.short_on && !rt.fast && at_rest(),
	      "run time: fast timing and short delay off until reboot");
	reads_short = 0;
	ark_rt_read(&rt, a, NULL, 3001, &r, &fell);
	selfcheck();
	delaycheck();
	check(!reads_short && !fell && log_mode[nlog - 1] == ARK_RD_STOCK && !rt.short_on,
	      "run time: permanent, the self-checks cannot switch it on again");

	/* a timing failure ends the short delay too */
	enable_short();
	fault_fast[3002] = F_UNCORR;
	ark_rt_read(&rt, a, NULL, 3002, &r, &fell);
	check(fell && rt.dstate == ARK_DL_FELL_BACK && !rt.short_on && at_rest(),
	      "run time: an uncorrectable fast read ends the short delay with the fast timing");

	/* a written page after a blank one, too early: reads as erased, the stock re-read catches it */
	enable_short();
	blank[3010] = true;
	ark_rt_read(&rt, a, NULL, 3010, &r, &fell);
	sim_tr = 40;
	sim_rb = RB_STUCK_READY;
	reads_early = 0;
	ret = ark_rt_read(&rt, a, NULL, 3011, &r, &fell);
	check(reads_early == 1 && fell && ret == 0 && page_ok(3011, a, false),
	      "run time: too early after an erased page (bit stuck): reads as erased, caught by the stock re-read");

	/* the read-back after a program: stock delay, whatever is on */
	enable_short();
	sim_tr = 40;
	sim_rb = RB_STUCK_READY;
	reads_early = reads_short = 0;
	content(want, 7000, ARK_PAGE_SIZE);
	ret = ark_rt_read_stock(&rt, a, NULL, 7000, &r);
	check(ark_rt_verify_ok(ret, &r, a, want) && !reads_short && !reads_early && log_mode[nlog - 1] == ARK_RD_STOCK &&
	      at_rest(), "write read-back with the short delay on: stock delay, verify right");
	check(rt.short_on && rt.dstate == ARK_DL_SHORT, "write read-back: leaves the short delay as it was");
	check(!sim_rule_broken, "run time: rules kept");
}

static void take(unsigned int trp, unsigned int treh)
{
	struct ark_page_res r;
	bool fell;

	rt.req_timing = ARK_RT_REQ | trp << 8 | treh;
	rt.note[0] = 0;
	ark_rt_read(&rt, a, NULL, 5000, &r, &fell);
}

static void test_runtime(void)
{
	static u8 scratch[2 * PAGE_ALL];
	struct ark_page_res r;
	unsigned int n0;
	bool fell;
	int ret;

	/* stock at run time, then back to the checked timing without a check */
	enable_fast();
	rt.scratch = scratch;
	check(rt.p_trp == 5 && rt.p_treh == 4 && rt.ok_pages[0] == 832 && rt.ok_pages[3] == 65,
	      "run time: the probe self-check records its pages and the timing it passed");
	take(15, 15);
	check(!rt.fast && rt.state == ARK_RT_OFF_ASKED && rt.note_off && strstr(rt.note, "asked") && reads_fast == 4 &&
	      at_rest() && rt.req_timing == 0, "run time: read_timing=stock -> stock from the next read, one 'off' line");
	n0 = reads_fast;
	take(5, 4);
	check(rt.fast && rt.state == ARK_RT_FAST && reads_fast == n0 + 1 && !rt.note_off && strstr(rt.note, "5,4 from now"),
	      "run time: 5,4 again (checked at probe): on at once, no self-check reads");
	sim_allowed_bits[2] = ARK_CR_RD(8, 8);
	n0 = reads_fast;
	take(8, 8);
	check(rt.fast && rt.fast_bits == 0x00088000 && reads_fast == n0 + 1 && at_rest(),
	      "run time: 8,8 (slower than the checked 5,4): on at once");
	/* faster than checked: a self-check on the probe's pages first */
	sim_allowed_bits[2] = ARK_CR_RD(4, 3);
	reads_fast = reads_stock = 0;
	take(4, 3);
	check(rt.fast && rt.p_trp == 4 && rt.p_treh == 3 && reads_stock == 4 && reads_fast == 5 && at_rest() &&
	      log_page[nlog - 9] == 832 && strstr(rt.note, "self-check: 4 pages equal"),
	      "run time: 4,3 (faster): 4 probe pages read at stock and at 4,3 first, then on");
	check(!sim_rule_broken, "run time: NAND_CR writes only to stock or the asked timings");
	/* a failed run-time self-check is a fallback */
	enable_fast();
	rt.scratch = scratch;
	sim_allowed_bits[2] = ARK_CR_RD(4, 3);
	fault_fast[833] = F_DATA;
	take(4, 3);
	check(!rt.fast && rt.state == ARK_RT_CHECK_FAILED && rt.sc_page == 833 && rt.note_off &&
	      strstr(rt.note, "different data") && at_rest(), "run time: 4,3 fails its self-check -> stock until reboot, page named");
	take(5, 4);
	check(!rt.fast && rt.refused == 1 && !rt.note_off, "run time: after that, even 5,4 is refused");
	/* refused without a passed probe self-check, or after a fallback */
	setup(ARK_NAND_CR_STOCK, 15, 15);
	selfcheck();
	take(5, 4);
	check(!rt.fast && rt.refused == 1 && sim_writes == 0, "run time: read_timing=stock at boot: no fast timing at run time either");
	setup(0x00643334, 5, 4);
	selfcheck();
	take(5, 4);
	check(!rt.fast && sim_writes == 0 && sim_cr == 0x00643334, "run time: NAND_CR not stock at probe: never written");
	enable_fast();
	fault_fast[2000] = F_UNCORR;
	ark_rt_read(&rt, a, NULL, 2000, &r, &fell);
	take(5, 4);
	check(fell && !rt.fast && rt.state == ARK_RT_FELL_BACK && rt.refused == 1, "run time: refused after a fallback");
	enable_fast();
	take(4, 3);
	check(!rt.fast && rt.state == ARK_RT_CHECK_FAILED && !strcmp(rt.sc_why, "no buffer for the self-check"),
	      "run time: a faster timing without a buffer for its self-check: stock (never unchecked)");
	/* the short delay comes back with the fast timing, and is off during the run-time check */
	enable_short();
	rt.scratch = scratch;
	take(15, 15);
	n0 = reads_short;
	take(5, 4);
	check(rt.fast && rt.short_on && reads_short == n0 + 1, "run time: back to 5,4, the short delay proven at probe again");
	sim_allowed_bits[2] = ARK_CR_RD(4, 3);
	n0 = reads_short;
	take(4, 3);
	{
		bool stock_delay = nlog >= 9;

		for (unsigned int i = nlog - 9; stock_delay && i < nlog - 1; i++)
			stock_delay = log_mode[i] == ARK_RD_STOCK;
		check(rt.fast && reads_short == n0 + 1 && stock_delay && log_mode[nlog - 1] == ARK_RD_SHORT && log_fast[nlog - 2] &&
		      at_rest(), "run time: the 4,3 self-check's 8 reads use the stock delay, the read after it the short one");
	}
	/* burst */
	setup(ARK_NAND_CR_STOCK, 5, 4);
	selfcheck();
	rt.req_burst = 2;
	ret = ark_rt_read(&rt, a, NULL, 2000, &r, &fell);
	check(!rt.burst && rt.refused == 1 && reads_burst == 0 && ret == 0, "run time: burst on refused when the probe self-check ran without it");
	setup(ARK_NAND_CR_STOCK, 5, 4);
	rt.burst = true;
	selfcheck();
	rt.req_burst = 1;
	n0 = reads_burst;
	ark_rt_read(&rt, a, NULL, 2000, &r, &fell);
	check(!rt.burst && reads_burst == n0 && at_rest(), "run time: burst off at once");
	rt.req_burst = 2;
	ark_rt_read(&rt, a, NULL, 2001, &r, &fell);
	check(rt.burst && reads_burst == n0 + 1 && at_rest(), "run time: burst on again (it passed the probe self-check)");
	check(!sim_rule_broken && !sim_burst_broken, "run time: rules kept");
}

int main(void)
{
	test_parse();
	test_enable();
	test_wrong_start();
	test_selfcheck_fail();
	test_blank();
	test_fallback();
	test_verify();
	test_other_fields();
	test_words();
	test_burst();
	test_delay_init();
	test_delay_enable();
	test_delay_too_early();
	test_delay_rb();
	test_delay_pairs();
	test_delay_runtime();
	test_runtime();
	printf("%d ok, %d failed\n", oks, fails);
	return fails ? 1 : 0;
}
