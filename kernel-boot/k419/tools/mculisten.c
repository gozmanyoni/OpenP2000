/*
 * p2000-mculisten: log what the vehicle MCU sends on its UART, and the SoC's
 * reverse-gear input, under the 4.19 diagnostic image. Receive only.
 *
 *   p2000-mculisten /dev/ttySn [seconds] [keys=FIFO] [map=CODE:Name,...]
 *       seconds 0 or absent: run forever
 *
 * With keys=, every key frame (13/21) whose code is in map= is also written to
 * FIFO as the JSON key lines the OpenP2000 UI reads on its standard input, e.g.
 * map=03:Left,04:Right gives {"key":"Left","pressed":true} on a press and the
 * same with false on a release ("hold" frames are not forwarded). The same
 * FIFO carries car signals: {"signal":"headlight","on":true} with every status
 * frame, and on change only {"signal":"reverse","on":true} (13/13 bit 1),
 * {"signal":"steering","side":0,"step":0..20} (16/11) and
 * {"signal":"radar","d":[8 raw bytes]} (16/10), and, from cars with a
 * touchscreen, {"signal":"touch","pressed":true,"x":0..65535,"y":0..65535} and
 * {"signal":"touch","pressed":false} (13/20, raw coordinates). Codes are two
 * hex digits. The FIFO is opened for each key without blocking, so keys
 * pressed while nothing reads it are dropped. The car signals are not: the
 * last known state (what the MCU can do, {"signal":"mcu","car":255} from 16/41,
 * with "tyres":true if it reports those,
 * then headlight, steering, radar, reverse) is written again
 * whenever a reader appears (polled every 0.1 s, 0.25 s while one reads), so
 * a UI that starts or restarts in reverse shows its reverse view at once (the
 * MCU reports reverse only on a change). Before the first 13/13 the reverse
 * state is GPIO 5's level. Nothing here writes to the MCU.
 *
 * The port is opened read-only and the 4.19 driver keeps it receive-only
 * (p2000,rx-only, patch 0005), so nothing is ever sent to the MCU. GPIO 5
 * (bank 0 at 0xE4600000, input level register +4, active low) is read through
 * /dev/mem with a read-only mapping; the line is never requested, so neither
 * its direction nor its pad mux is changed.
 *
 * Frames are "FA seq group cmd len payload... xor AF"; xor covers every byte
 * before it, including FA and seq. Each valid frame is printed with a time
 * stamp, its bytes and a decoding of the known reports
 * (docs/vendor-system/MCU.md).
 *
 * SPDX-License-Identifier: GPL-2.0
 * Copyright (C) 2026 Yoni Gozman
 */
#ifdef P2000_NOLIBC
/*
 * The 6.12 NAND kernel's initramfs build (kernel-boot/k612/install/inner.sh):
 * static with the kernel's nolibc (-nostdlib -include nolibc.h -DP2000_NOLIBC,
 * about 10 KB instead of 387 KB of static glibc). Below is what nolibc 6.12
 * lacks, written to give the same bytes on stdout and the FIFO and the same
 * system calls as the glibc build (k612/tools/p2000-mculisten-test.py runs
 * against both): stdout line-buffered (one write per line), "%02x" and
 * "%9.3f", termios through TCGETS/TCSETS as glibc does it, signal() with
 * BSD semantics (SA_RESTART, the signal blocked in its handler), the GPIO
 * mapping through mmap2 with an unsigned page offset (nolibc's mmap shifts a
 * signed off_t: 0xE4600000 would fail). Differences: strerror() and perror()
 * print "errno=N" instead of the message; atof() reads only [-]digits[.digits].
 */
#include <asm/termbits.h>
#include <linux/time_types.h>

typedef int sig_atomic_t;

static int clock_gettime(int clk, struct timespec *ts)
{
	struct __kernel_timespec k;
	int r = my_syscall2(__NR_clock_gettime64, clk, &k);

	ts->tv_sec = k.tv_sec;
	ts->tv_nsec = k.tv_nsec;
	return r;
}

static void p2000_signal(int sig, void (*handler)(int))
{
	/* the kernel's rt_sigaction layout (64-bit mask); no SA_RESTORER: ARM
	 * returns through the kernel's own sigreturn page */
	struct {
		void (*handler)(int);
		unsigned long flags;
		void (*restorer)(void);
		unsigned long mask[2];
	} sa = { handler, SA_RESTART, 0, { 1UL << (sig - 1), 0 } };

	my_syscall4(__NR_rt_sigaction, sig, &sa, 0, 8);
}
#define signal(s, h) p2000_signal(s, h)

static void *p2000_mmap(void *addr, size_t len, int prot, int flags, int fd, unsigned long off)
{
	long r = my_syscall6(__NR_mmap2, addr, len, prot, flags, fd, off >> 12);

	return (unsigned long)r >= -4095UL ? MAP_FAILED : (void *)r;
}
#define mmap p2000_mmap

static int tcgetattr(int fd, struct termios *t) { return ioctl(fd, TCGETS, t) ? -1 : 0; }
static int tcsetattr(int fd, int act, const struct termios *t)
{
	(void)act;	/* TCSANOW only */
	return ioctl(fd, TCSETS, (void *)t) ? -1 : 0;
}
#define TCSANOW 0
static void cfmakeraw(struct termios *t)
{
	t->c_iflag &= ~(IGNBRK | BRKINT | PARMRK | ISTRIP | INLCR | IGNCR | ICRNL | IXON);
	t->c_oflag &= ~OPOST;
	t->c_lflag &= ~(ECHO | ECHONL | ICANON | ISIG | IEXTEN);
	t->c_cflag &= ~(CSIZE | PARENB);
	t->c_cflag |= CS8;
	t->c_cc[VMIN] = 1;
	t->c_cc[VTIME] = 0;
}
static void cfsetispeed(struct termios *t, unsigned s) { t->c_cflag = (t->c_cflag & ~CBAUD) | s; }
#define cfsetospeed cfsetispeed

static double atof(const char *s)
{
	double v = 0, f = 1;
	int neg = *s == '-';

	s += neg || *s == '+';
	for (; *s >= '0' && *s <= '9'; s++)
		v = v * 10 + (*s - '0');
	if (*s == '.')
		for (s++; *s >= '0' && *s <= '9'; s++)
			v += (*s - '0') * (f /= 10);
	return neg ? -v : v;
}

/* printf subset: flags 0 and -, width, precision, l/ll; d i u x c s f % */
static int p2000_vfmt(char *d, int cap, const char *f, va_list ap)
{
	int n = 0;

#define PUT(c) do { if (n < cap - 1) d[n] = (c); n++; } while (0)
	for (; *f; f++) {
		char tmp[48], *s = tmp;
		int zero = 0, left = 0, width = 0, prec = -1, lng = 0, len, neg = 0;
		unsigned long long v = 0;

		if (*f != '%') { PUT(*f); continue; }
		for (f++; *f == '0' || *f == '-'; f++)
			*f == '0' ? (zero = 1) : (left = 1);
		for (; *f >= '0' && *f <= '9'; f++)
			width = width * 10 + *f - '0';
		if (*f == '.')
			for (prec = 0, f++; *f >= '0' && *f <= '9'; f++)
				prec = prec * 10 + *f - '0';
		for (; *f == 'l'; f++)
			lng++;
		switch (*f) {
		case 's':
			s = va_arg(ap, char *);
			if (!s)
				s = "(null)";
			break;
		case 'c':
			tmp[0] = va_arg(ap, int); tmp[1] = 0;
			break;
		case 'd': case 'i': {
			long long x = lng > 1 ? va_arg(ap, long long) : lng ? va_arg(ap, long) : va_arg(ap, int);

			neg = x < 0;
			v = neg ? -(unsigned long long)x : (unsigned long long)x;
			goto num; }
		case 'u': case 'x':
			v = lng > 1 ? va_arg(ap, unsigned long long) : lng ? va_arg(ap, unsigned long) : va_arg(ap, unsigned int);
		num: {
			char r[24];
			int i = 0, b = *f == 'x' ? 16 : 10;

			do { r[i++] = "0123456789abcdef"[v % b]; v /= b; } while (v);
			if (neg)
				*s++ = '-';
			while (i)
				*s++ = r[--i];
			*s = 0; s = tmp;
			break; }
		case 'f': {
			double x = va_arg(ap, double);
			unsigned long long scale = 1, m;
			char r[24];
			int i = 0, p;

			if (prec < 0)
				prec = 6;
			for (p = 0; p < prec; p++)
				scale *= 10;
			if (x < 0) { *s++ = '-'; x = -x; }
			m = (unsigned long long)(x * scale + 0.5);
			for (p = 0; p < prec; p++) { r[i++] = '0' + m % 10; m /= 10; }
			if (prec)
				r[i++] = '.';
			do { r[i++] = '0' + m % 10; m /= 10; } while (m);
			while (i)
				*s++ = r[--i];
			*s = 0; s = tmp;
			zero = 0;	/* not used with %f here */
			break; }
		default:	/* '%' and anything unknown: as is */
			tmp[0] = *f ? *f : '%'; tmp[1] = 0;
			if (!*f)
				f--;
			break;
		}
		len = strlen(s);
		if (!left)
			for (; width > len; width--)
				PUT(zero ? '0' : ' ');
		while (*s)
			PUT(*s++);
		for (; width > len; width--)
			PUT(' ');
	}
	if (cap > 0)
		d[n < cap ? n : cap - 1] = 0;
#undef PUT
	return n;
}

static int p2000_snprintf(char *d, size_t cap, const char *f, ...)
{
	va_list ap;
	int n;

	va_start(ap, f);
	n = p2000_vfmt(d, cap, f, ap);
	va_end(ap);
	return n;
}
#define snprintf p2000_snprintf

/* stdout, line-buffered like glibc's setvbuf(_IOLBF): flushed after a call
 * that wrote a newline, or when full. */
static char p2000_obuf[2048];
static int p2000_olen;
static void p2000_flush(void)
{
	int o = 0, w;

	while (o < p2000_olen && (w = write(1, p2000_obuf + o, p2000_olen - o)) > 0)
		o += w;
	p2000_olen = 0;
}
static void p2000_emit(const char *s, int n)
{
	int nl = 0;

	for (; n > 0; n--, s++) {
		if (p2000_olen == (int)sizeof p2000_obuf)
			p2000_flush();
		p2000_obuf[p2000_olen++] = *s;
		nl |= *s == '\n';
	}
	if (nl)
		p2000_flush();
}
static int p2000_printf(const char *f, ...)
{
	char line[512];
	va_list ap;
	int n;

	va_start(ap, f);
	n = p2000_vfmt(line, sizeof line, f, ap);
	va_end(ap);
	p2000_emit(line, n < (int)sizeof line ? n : (int)sizeof line - 1);
	return n;
}
static int p2000_putchar(int c)
{
	char ch = c;

	p2000_emit(&ch, 1);
	return c & 0xff;
}
#define printf p2000_printf
#undef putchar
#define putchar p2000_putchar
#define setvbuf(f, b, m, s) ((void)0)	/* line-buffered always */
#else
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>
#endif

#define GPIO0_BASE	0xE4600000u
#define GPIO_RDATA	0x04
#define REVERSE_BIT	5

static volatile sig_atomic_t stop;
static void on_signal(int s) { (void)s; stop = 1; }

static double now(void)
{
	struct timespec ts;

	clock_gettime(CLOCK_MONOTONIC, &ts);
	return ts.tv_sec + ts.tv_nsec / 1e9;
}

static const char *key_state(unsigned s)
{
	switch (s) {
	case 1: return "press";
	case 2: return "hold";
	case 3: return "release";
	default: return "state?";
	}
}

static const char *key_name[256];
static const char *key_fifo;

/* Forward a mapped key press or release to the UI as one JSON line. */
static void forward_key(unsigned code, unsigned state)
{
	char line[96];
	int n, fd;

	static double last_time[2];
	static unsigned last_code[2] = { 0x100, 0x100 };
	unsigned edge = state == 1 ? 0 : 1;
	double t;

	if (!key_fifo || !key_name[code & 0xff] || (state != 1 && state != 3))
		return;
	/* The MCU sends some keys twice within a few milliseconds (tilt left,
	 * code 0c, on the unit 2026-11-22): forward one press and one release. */
	t = now();
	if (last_code[edge] == code && t - last_time[edge] < 0.05) {
		printf("  (repeat dropped)");
		return;
	}
	last_code[edge] = code;
	last_time[edge] = t;
	/* Opened per key, write-only and non-blocking: without a reader this
	 * fails at once, so keys are dropped rather than queued for a UI that
	 * starts later. */
	fd = open(key_fifo, O_WRONLY | O_NONBLOCK);
	if (fd < 0) {
		printf("  (no key reader)");
		return;
	}
	n = snprintf(line, sizeof line, "{\"key\":\"%s\",\"pressed\":%s}\n",
		     key_name[code & 0xff], state == 1 ? "true" : "false");
	if (n > 0 && write(fd, line, n) != n)
		printf("  (key not delivered: %s)", strerror(errno));
	close(fd);
}

/* Car signals (research/reverse-camera.md section 7). The UI acts on changes
 * only, so a line that repeats the state it has is harmless. The MCU sends the
 * status frame (13/13) only when something changes, and once at its start,
 * before the UI runs: a line written while nothing reads the FIFO is lost.
 * So the last known state is kept here and written again, whole, when a
 * reader appears (sync_reader), and a failed write marks the reader gone. */
static int reader;			/* a reader had the FIFO at the last look */
static int sig_light = -1, sig_rev = -1, rev_mcu, sig_side = -1, sig_step = -1;
static uint8_t sig_radar[8];
static int sig_radar_have;
static int sig_mcu_car;			/* values the MCU can report (16/41), 0: none */
static int sig_mcu_relay;		/* and whether it passes on messages (16/C1, 16/42) */

static int forward_line(const char *line, int n)
{
	int fd;

	if (!key_fifo || n <= 0)
		return 0;
	fd = open(key_fifo, O_WRONLY | O_NONBLOCK);
	if (fd < 0) {
		reader = 0;
		return -1;
	}
	if (write(fd, line, n) != n) {
		printf("  (signal not delivered: %s)", strerror(errno));
		reader = 0;
	}
	close(fd);
	return 0;
}

static int line_signal(char *line, int size, const char *name, unsigned on)
{
	return snprintf(line, size, "{\"signal\":\"%s\",\"on\":%s}\n", name, on ? "true" : "false");
}

static int line_steering(char *line, int size)
{
	return snprintf(line, size, "{\"signal\":\"steering\",\"side\":%u,\"step\":%u}\n",
			(unsigned)sig_side, (unsigned)sig_step);
}

static int line_radar(char *line, int size)
{
	const uint8_t *p = sig_radar;

	return snprintf(line, size, "{\"signal\":\"radar\",\"d\":[%u,%u,%u,%u,%u,%u,%u,%u]}\n",
			p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]);
}

static int line_mcu(char *line, int size)
{
	return snprintf(line, size, "{\"signal\":\"mcu\",\"car\":%d%s}\n", sig_mcu_car,
			sig_mcu_relay ? ",\"relay\":true" : "");
}

/* 16/41: what a modified MCU application can do, once after each 13/59:
 * version 1, features (bit 0: car data, bit 2: messages, 16/C1), the values it knows (the "seen" bits
 * of 16/40), zero. The stock application never sends it, so without this line
 * the UI does not offer the gauges. Seen on one car (E90 M3, 2026-12-27). */
static void forward_mcu(const uint8_t *p)
{
	char line[64];

	if (p[0] != 1 || !(p[1] & 1) || !p[2])
		return;
	sig_mcu_car = p[2];
	sig_mcu_relay = !!(p[1] & 4);
	forward_line(line, line_mcu(line, sizeof line));
}

/* Headlight: written with every status frame, as before. */
static void forward_headlight(unsigned on)
{
	char line[64];

	sig_light = on;
	forward_line(line, line_signal(line, sizeof line, "headlight", on));
}

/* Reverse, steering and radar: written when the value changes. */
static void forward_reverse(unsigned on)
{
	char line[64];

	if (sig_rev != (int)on) {
		sig_rev = on;
		forward_line(line, line_signal(line, sizeof line, "reverse", on));
	}
}

/* 16/11: byte 0 side (0/1), byte 2 step 0..20 */
static void forward_steering(const uint8_t *p)
{
	char line[64];

	if (sig_side == p[0] && sig_step == p[2])
		return;
	sig_side = p[0];
	sig_step = p[2];
	forward_line(line, line_steering(line, sizeof line));
}

/* 16/10: the eight raw distance bytes */
static void forward_radar(const uint8_t *p)
{
	char line[96];

	if (sig_radar_have && !memcmp(sig_radar, p, 8))
		return;
	memcpy(sig_radar, p, 8);
	sig_radar_have = 1;
	forward_line(line, line_radar(line, sizeof line));
}

/* Called from the main loop: looks for a reader (an open that fails at once
 * without one) every 0.1 s while there was none, every 0.25 s while there is
 * one; when one appears, the whole known state goes out in one write,
 * steering and sensors before reverse so the view's first frame has them. */
static void sync_reader(double t, double t0)
{
	static double next;
	char all[320];
	int fd, n = 0;

	if (!key_fifo || t < next)
		return;
	next = t + (reader ? 0.25 : 0.1);
	fd = open(key_fifo, O_WRONLY | O_NONBLOCK);
	if (fd < 0) {
		reader = 0;
		return;
	}
	if (!reader) {
		if (sig_mcu_car)
			n += line_mcu(all + n, sizeof all - n);
		if (sig_light >= 0)
			n += line_signal(all + n, sizeof all - n, "headlight", sig_light);
		if (sig_step >= 0)
			n += line_steering(all + n, sizeof all - n);
		if (sig_radar_have)
			n += line_radar(all + n, sizeof all - n);
		if (sig_rev >= 0)
			n += line_signal(all + n, sizeof all - n, "reverse", sig_rev);
		if (n > 0 && write(fd, all, n) != n)
			printf("%9.3f (state not delivered: %s)\n", t - t0, strerror(errno));
		else {
			reader = 1;
			if (n > 0)
				printf("%9.3f reader: state sent (reverse=%d)\n", t - t0, sig_rev);
		}
	}
	close(fd);
}

/* 13/20: state, x, y (big-endian 16 bit). The MCU sends coordinates for
 * states below 3 and zeros from 3 (released) on, so a release carries none.
 * State 0 is the MCU's all-zero announcement, not a touch. Written on change
 * only. Raw: the PCM 3.x MCU scales 8-bit panel values by 255, so the reader
 * has to calibrate (docs/vendor-system/MCU.md). Not yet seen on a unit. */
static void forward_touch(const uint8_t *p)
{
	static int last_down, last_x = -1, last_y = -1;
	char line[80];
	int n, down = p[0] < 3, x = p[1] << 8 | p[2], y = p[3] << 8 | p[4];

	if (!p[0] || (down == last_down && (!down || (x == last_x && y == last_y))))
		return;
	last_down = down;
	last_x = x;
	last_y = y;
	if (down)
		n = snprintf(line, sizeof line,
			     "{\"signal\":\"touch\",\"pressed\":true,\"x\":%d,\"y\":%d}\n", x, y);
	else
		n = snprintf(line, sizeof line, "{\"signal\":\"touch\",\"pressed\":false}\n");
	forward_line(line, n);
}

/* 16/40: car data. Only a modified MCU application sends it, and only while it
 * is asked to (p2000-mcu-ready --car-data); seen on one car, an E90 M3
 * (docs/vendor-system/MCU.md, "Car data (experiment)").
 *
 *   0 version 1   1 zero   2 seen: bit 0 rpm and pedal, 1 torque, 2 coolant
 *   and oil, 3 speed, 4 battery, 5 fuel and range, 6 outside, 7 gear
 *   3-4 rpm x4   5-6 torque x2, signed, upper 12 bits   7 pedal
 *   8 coolant+48   9 oil+48   10-11 speed x10   12-13 battery / 0.015 V
 *   14 fuel l   15 outside x2 + 80   16-17 range x16   18 gear, raw   19 zero
 *
 * Every report is written, so that the reader can tell when they stop; a value
 * the car did not send is left out. Never part of the state sent to a new
 * reader: the next report is there soon enough. */
static void forward_car(const uint8_t *p)
{
	char line[256];
	unsigned seen = p[2];
	int n, torque = (p[5] << 8 | p[6]) >> 4;

	if (torque > 2047)
		torque -= 4096;
	n = snprintf(line, sizeof line, "{\"signal\":\"car\"");
	if (seen & 1)
		n += snprintf(line + n, sizeof line - n, ",\"rpm\":%u,\"pedal\":%u",
			      (unsigned)(p[3] << 8 | p[4]) / 4, p[7]);
	if (seen & 2)
		n += snprintf(line + n, sizeof line - n, ",\"torque\":%.1f", torque / 2.0);
	if (seen & 4)
		n += snprintf(line + n, sizeof line - n, ",\"coolant\":%d,\"oil\":%d", p[8] - 48, p[9] - 48);
	if (seen & 8)
		n += snprintf(line + n, sizeof line - n, ",\"speed\":%.1f", (p[10] << 8 | p[11]) / 10.0);
	if (seen & 16)
		n += snprintf(line + n, sizeof line - n, ",\"battery\":%.2f", (p[12] << 8 | p[13]) * 0.015);
	if (seen & 32)
		n += snprintf(line + n, sizeof line - n, ",\"fuel\":%u,\"range\":%u",
			      p[14], (unsigned)(p[16] << 8 | p[17]) / 16);
	if (seen & 64)
		n += snprintf(line + n, sizeof line - n, ",\"outside\":%.1f", p[15] / 2.0 - 40);
	n += snprintf(line + n, sizeof line - n, "}\n");
	forward_line(line, n);
}

/* 16/42: one message of the car, passed on because Linux asked for it by its id
 * (p2000-mcu-ready --listen). Simulator only so far.
 *
 *   0 version 2   1-2 what was asked for: bits 0-10 id, bit 15 from the CIC's side,
 *   bit 14 only messages whose first byte ends in bits 11-13
 *   3 how long ago it came, s (255: that or longer)   4-11 its bytes, FF where it has none
 *
 * Every one is written as it is; what it means is the reader's matter, so that a
 * new use needs neither this program (it is in the kernel image) nor the MCU changed.
 * The MCU says each again in turn, so none is kept here for a new reader. */
static void forward_message(const uint8_t *p)
{
	char line[128];
	unsigned w = p[1] << 8 | p[2];
	int n;

	n = snprintf(line, sizeof line, "{\"signal\":\"can\",\"id\":%u,\"cic\":%s", w & 0x7ff, w & 0x8000 ? "true" : "false");
	if (w & 0x4000)
		n += snprintf(line + n, sizeof line - n, ",\"part\":%u", w >> 11 & 7);
	n += snprintf(line + n, sizeof line - n, ",\"age\":%u,\"d\":[%u,%u,%u,%u,%u,%u,%u,%u]}\n",
		      p[3], p[4], p[5], p[6], p[7], p[8], p[9], p[10], p[11]);
	forward_line(line, n);
}

/* The log has a message of the car's side when it differs from the last one of its kind.
 * One of the CIC's side is never in it: the car's position is among them (34A). */
static int message_is_news(const uint8_t *p)
{
	static struct { uint8_t w[2], d[8]; } last[16];
	static unsigned next;
	unsigned i;

	if (p[1] & 0x80)
		return 0;
	for (i = 0; i < 16; i++)
		if ((last[i].w[0] | last[i].w[1]) && !memcmp(last[i].w, p + 1, 2)) {
			if (!memcmp(last[i].d, p + 4, 8))
				return 0;
			memcpy(last[i].d, p + 4, 8);
			return 1;
		}
	memcpy(last[next].w, p + 1, 2);
	memcpy(last[next].d, p + 4, 8);
	next = (next + 1) % 16;
	return 1;
}

/* Several car data reports a second would fill the log: one in this many. */
#define CAR_LOG_EVERY	300

static void decode(const uint8_t *f, unsigned len)
{
	unsigned grp = f[2], cmd = f[3], n = f[4], i;
	const uint8_t *p = f + 5;

	(void)len;
	if (grp == 0x13 && cmd == 0x21 && n >= 2) {
		printf("  key %02x %s", p[1], key_state(p[0]));
		forward_key(p[1], p[0]);
	}
	else if (grp == 0x13 && cmd == 0x13 && n >= 1) {
		printf("  status acc=%u bit2=%u reverse=%u headlight=%u",
		       !!(p[0] & 8), !!(p[0] & 4), !!(p[0] & 2), p[0] & 1);
		forward_headlight(p[0] & 1);
		rev_mcu = 1;
		forward_reverse(!!(p[0] & 2));
	}
	else if (grp == 0x13 && cmd == 0x32) {
		printf("  version \"");
		for (i = 0; i < n; i++)
			putchar(p[i] >= 0x20 && p[i] < 0x7f ? p[i] : '.');
		putchar('"');
	} else if (grp == 0x16 && cmd == 0x16 && n >= 1)
		printf("  camera overlay %s", p[0] == 1 ? "rear" : "timed/side");
	else if (grp == 0x16 && cmd == 0x10) {
		printf("  radar");
		if (n >= 8)
			forward_radar(p);
	} else if (grp == 0x16 && cmd == 0x11) {
		printf("  steering");
		if (n >= 3)
			forward_steering(p);
	}
	else if (grp == 0x16 && cmd == 0x41 && n >= 4) {
		printf("  this MCU can report car data (values %02x%s)", p[2], p[1] & 4 ? ", and pass on messages" : "");
		forward_mcu(p);
	}
	else if (grp == 0x16 && cmd == 0x40 && n >= 20 && p[0] == 1)
		forward_car(p);
	else if (grp == 0x16 && cmd == 0x42 && n >= 12 && p[0] == 2) {
		printf("  message %03x", (p[1] << 8 | p[2]) & 0x7ff);
		forward_message(p);
	}
	else if (grp == 0x13 && cmd == 0x20 && n >= 5) {
		printf("  touch state=%u x=%u y=%u", p[0], p[1] << 8 | p[2], p[3] << 8 | p[4]);
		forward_touch(p);
	}
	else if (grp == 0x16 && cmd == 0x04) {
		printf("  profile select");
		if (n >= 2)
			printf(" %u", p[0] << 8 | p[1]);
	}
	else if (grp == 0x13 && cmd == 0x30)
		printf("  end of announcements");
}

int main(int argc, char **argv)
{
	const char *tty = argc > 1 ? argv[1] : NULL;
	double limit = argc > 2 ? atof(argv[2]) : 0, t0, last_stats;
	struct termios tio;
	struct pollfd pfd;
	uint8_t buf[512], c;
	unsigned have = 0, need, i, x;
	unsigned long frames = 0, bad = 0, skipped = 0, bytes = 0, car = 0;
	volatile uint32_t *gpio = NULL;
	int fd, mfd, rev = -1, r;
	void *map;

	if (!tty) {
		fprintf(stderr, "usage: p2000-mculisten /dev/ttySn [seconds] [keys=FIFO] [map=CODE:Name,...]\n");
		return 2;
	}
	for (r = 3; r < argc; r++) {
		if (!strncmp(argv[r], "keys=", 5)) {
			key_fifo = argv[r] + 5;
		} else if (!strncmp(argv[r], "map=", 4)) {
			char *s = argv[r] + 4, *e;

			while (*s) {
				unsigned long code = strtoul(s, &e, 16);

				if (e == s || *e != ':' || code > 0xff) { fprintf(stderr, "bad map entry at \"%s\"\n", s); return 2; }
				s = e + 1;
				e = strchr(s, ',');
				if (e)
					*e = 0;
				key_name[code] = s;
				s = e ? e + 1 : s + strlen(s);
			}
		} else {
			fprintf(stderr, "unknown argument \"%s\"\n", argv[r]);
			return 2;
		}
	}
	setvbuf(stdout, NULL, _IOLBF, 0);
	signal(SIGINT, on_signal);
	signal(SIGTERM, on_signal);
	/* the UI may close the key FIFO between our open and write (a restart): get
	 * EPIPE from write(), never a SIGPIPE that ends the listener */
	signal(SIGPIPE, SIG_IGN);

	fd = open(tty, O_RDONLY | O_NOCTTY | O_NONBLOCK);
	if (fd < 0) { perror(tty); return 1; }
	if (tcgetattr(fd, &tio)) { perror("tcgetattr"); return 1; }
	cfmakeraw(&tio);
	tio.c_cflag |= CLOCAL | CREAD;
	tio.c_cflag &= ~(CRTSCTS | CSTOPB | PARENB);
	tio.c_iflag &= ~(IXON | IXOFF | IXANY);
	tio.c_cc[VMIN] = 1;
	tio.c_cc[VTIME] = 0;
	cfsetispeed(&tio, B115200);
	cfsetospeed(&tio, B115200);
	if (tcsetattr(fd, TCSANOW, &tio)) { perror("tcsetattr"); return 1; }

	mfd = open("/dev/mem", O_RDONLY | O_SYNC);
	if (mfd >= 0) {
		map = mmap(NULL, 4096, PROT_READ, MAP_SHARED, mfd, GPIO0_BASE);
		if (map != MAP_FAILED)
			gpio = (volatile uint32_t *)map;
	}
	if (!gpio)
		printf("warning: GPIO bank 0 not readable; reverse input not watched\n");

	t0 = last_stats = now();
	printf("listening on %s (receive only), GPIO %d reverse input %s\n",
	       tty, REVERSE_BIT, gpio ? "watched" : "not watched");
	pfd.fd = fd;
	pfd.events = POLLIN;

	while (!stop && (limit <= 0 || now() - t0 < limit)) {
		if (gpio) {
			int v = !((gpio[GPIO_RDATA / 4] >> REVERSE_BIT) & 1);

			if (v != rev) {
				printf("%9.3f gpio5 reverse=%s\n", now() - t0, v ? "on" : "off");
				rev = v;
				/* the reverse state until the MCU's first 13/13 */
				if (!rev_mcu)
					forward_reverse(v);
			}
		}
		sync_reader(now(), t0);
		if (now() - last_stats >= 60) {
			printf("%9.3f stats bytes=%lu frames=%lu bad=%lu skipped=%lu\n",
			       now() - t0, bytes, frames, bad, skipped);
			last_stats = now();
		}
		r = poll(&pfd, 1, 50);
		if (r <= 0)
			continue;
		while (read(fd, &c, 1) == 1) {
			bytes++;
			if (have == 0 && c != 0xfa) { skipped++; continue; }
			buf[have++] = c;
			/* Consume every complete frame (or junk) the buffer now holds. */
			while (have >= 5) {
				need = buf[4] + 7u;	/* at most 262 < sizeof buf */
				if (have < need)
					break;
				x = 0;
				for (i = 0; i + 2 < need; i++)
					x ^= buf[i];
				if (buf[need - 1] == 0xaf && buf[need - 2] == x) {
					frames++;
					/* the car's messages: in the log only when they are news */
					x = buf[2] == 0x16 && buf[3] == 0x42 && buf[4] >= 12 && buf[5] == 2 && !message_is_news(buf + 5);
					if (x)
						forward_message(buf + 5);
					if (x || (buf[2] == 0x16 && buf[3] == 0x40 && car++ % CAR_LOG_EVERY)) {
						if (!x)
							decode(buf, need);
						i = need;
						memmove(buf, buf + i, have - i);
						have -= i;
						continue;
					}
					printf("%9.3f rx %02x/%02x seq %02x:", now() - t0, buf[2], buf[3], buf[1]);
					for (i = 0; i < need; i++)
						printf(" %02x", buf[i]);
					decode(buf, need);
					putchar('\n');
					i = need;
				} else {
					/* Resynchronise on the next FA after this one. */
					bad++;
					for (i = 1; i < have && buf[i] != 0xfa; i++)
						;
					skipped += i;
				}
				memmove(buf, buf + i, have - i);
				have -= i;
			}
		}
	}
	printf("%9.3f done bytes=%lu frames=%lu bad=%lu skipped=%lu\n",
	       now() - t0, bytes, frames, bad, skipped);
	close(fd);
	return 0;
}
