// SPDX-License-Identifier: GPL-2.0
// Copyright (C) 2026 Yoni Gozman
/*
 * p2000-mcu-ready - tell the vehicle MCU once that the SoC is ready (13/59).
 *
 *   p2000-mcu-ready [--dry-run]                    print the frame, open nothing (default)
 *   p2000-mcu-ready --send [--tty /dev/ttyAMAn]    write the frame once and exit
 *       [--gate-file PATH]                         another gate file (host test only)
 *   p2000-mcu-ready --settings-only --send             only the six car settings, no 13/59
 *       (the Car page of the OpenP2000 settings applies a change with this)
 *
 *   p2000-mcu-ready --car-data S [--send]              only 16/c0, no 13/59 and no
 *       settings: a modified MCU application passes on messages of the car for
 *       the next S seconds (0..255; 0 stops it), so the asker repeats it. The
 *       stock v3.8 application ignores it (simulated MCU). Nothing calls this but
 *       the UI, after the MCU has said 16/41 with the format this tool writes.
 *       --listen ENTRY,ENTRY,... (0 to 32, "" for none) sends 16/c1 before it:
 *       which messages, each as 14 hex digits: key (8), the least time between two
 *       in 0.1 s (2), mask (2) and value (2) of the first byte. The key has the id
 *       in bits 0-28, the bus in 29-30 (0 the car's, 1 the head unit's), bit 31 for
 *       a 29 bit id (format 2, openp2000-mcu project). The MCU only listens for them; nothing is
 *       sent on the car's bus.
 *
 *   p2000-mcu-ready --hold S --rules RULE,... [--send]   only 16/c2 and 16/c3, nothing
 *       else: for the next S seconds (0..10; 0 stops it, --rules may be left out)
 *       the MCU counts these buttons of the car, and does not show those marked so
 *       to the CIC, which acts as if nobody pressed them. Up to 8, each as 14 hex
 *       digits: key (8), which byte of the message, plus 80 to hold it back (2),
 *       the button's bits in it (2), those bits at rest (2). Only while our picture
 *       is on the screen; the MCU sees to that, refuses the messages the car needs
 *       (ignition, gear, warnings...) and stops by itself. Only an MCU whose 16/41
 *       says minor number 1 or more knows it (openp2000-mcu, build 05).
 *
 *   p2000-mcu-ready --fault-codes read|clear --unit HH [--send]   only 16/c4, nothing
 *       else: the MCU asks one unit of the car (its address, 2 hex digits) for its
 *       fault codes, or to clear them. This is the one thing here that puts a message
 *       on the car's bus. Which bytes that are is fixed in the MCU, and it has the
 *       last word: it clears only while the car says that the engine stands still,
 *       and does neither while another tester is at work. The UI calls it when the
 *       driver asks for it, never by itself, and only with an MCU whose 16/41 says
 *       minor number 2 or more (openp2000-mcu, build 06: simulator only).
 *
 *   p2000-mcu-ready --camera rear|front --round N [--send]   only 16/c5, nothing else: the
 *       MCU shows that camera for 3 s, so the asker repeats it; then it goes back by
 *       itself to what it would show. N (0..255) is the round of its last 16/45: each
 *       time reverse is engaged it goes up, which ends every earlier wish. --camera off
 *       (no round) ends it at once, and is how to ask for a 16/45. Nothing goes to the
 *       car's bus. Only for an MCU whose 16/41 has flag bit 2 (openp2000-mcu, build 08:
 *       simulator only).
 *
 * After a cold start the MCU reports keys (13/21) and its other events only
 * once its RAM ready flag is set, and only a 13/59, a 16/70 or (in a
 * strap-change window) an 11/58 from the SoC sets it (docs/vendor-system/MCU.md, "What the
 * MCU accepts"). The stock userspace sends 13/59 first, 50 ms after opening
 * /dev/ttyS2 (CarA300::sendReadyData); this tool sends that one frame, once:
 *
 *   fa 00 13 59 02 02 00 b0 af
 *   |  |  |  |  |  '---' |  '- end marker AF
 *   |  |  |  |  |   |    '- XOR of every byte before it (FA..last payload byte)
 *   |  |  |  |  |   '- payload [ProductType 02, 00]
 *   |  |  |  |  '- payload length 2
 *   |  |  |  '- command 59
 *   |  |  '- group 13
 *   |  '- sequence number, always 00 from the stock SoC
 *   '- start marker FA
 *
 * The bytes are computed from those fields (frame()), and the program refuses
 * to run if the result differs from the documented wire bytes. Notes, sources
 * and what is still unverified: research/mcu-ready-and-restart.md.
 *
 * Nothing is opened, read or written without --send. With --send the port is
 * opened write-only next to the receive-only listener (p2000-mculisten, which
 * keeps its own read-only descriptor): no byte is read, so the listener loses
 * nothing, and the input queue is never flushed. The terminal settings are
 * set to exactly the listener's (raw, 115200 8N1, no flow control), which the
 * listener applies itself anyway; this matters if the listener is not running
 * yet, because the default IXON would let a received 0x13 byte (XOFF; every
 * MCU frame of group 13 holds one) stop our output. No retries: stock repeats
 * the frame up to twice at 300 ms; this tool does not.
 *
 * Transmit gate (install kernel, patches/install-mcu-tx-gate.patch): a port
 * with /sys/class/tty/<tty>/p2000_tx_gate discards all transmit data unless
 * root opens that gate. The tool, with ECHO off and output flushed first
 * (an empty write pushes any echo still pending in the line discipline into
 * the closed gate, where it is discarded; then TCOFLUSH), writes "open 9",
 * checks it opened, writes the 9 bytes, waits until they have left (tcdrain:
 * tty buffer empty and the UART neither busy nor full), writes "close" and
 * requires the gate to report "closed" with exactly 9 bytes sent, none
 * dropped and the transmitter idle. The gate is closed again on every path
 * after it was opened. A device tree port without the gate is refused: with
 * p2000,rx-only the driver would discard the frame but count it as sent
 * (patches/0002), and without it nothing would stop other bytes going out.
 * A tty with no device tree node (a pty, a USB adapter) is written directly.
 *
 * Exit status: 0 printed or sent; 1 error (nothing or not all sent); 2 usage;
 * 3 the port cannot transmit (receive-only or no gate); 4 the gate's report
 * after the send is not exactly 9 sent, 0 dropped, transmitter idle.
 */
#include <errno.h>
#include <fcntl.h>
#include <glob.h>
#include <limits.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>

#define MCU_UART_ADDR	"e8000000"
#define GATE_ATTR	"p2000_tx_gate"

/* The stock wire bytes (docs/vendor-system/MCU.md, "What the stock SoC sends"). */
static const unsigned char documented[] = { 0xfa, 0x00, 0x13, 0x59, 0x02, 0x02, 0x00, 0xb0, 0xaf };

/* FA seq group cmd len payload... xor AF; returns the frame length. */
static size_t frame(unsigned char *out, unsigned seq, unsigned grp, unsigned cmd,
		    const unsigned char *payload, size_t n)
{
	size_t i, len = 0;
	unsigned char x = 0;

	out[len++] = 0xfa;
	out[len++] = seq;
	out[len++] = grp;
	out[len++] = cmd;
	out[len++] = n;
	for (i = 0; i < n; i++)
		out[len++] = payload[i];
	for (i = 0; i < len; i++)
		x ^= out[i];
	out[len++] = x;
	out[len++] = 0xaf;
	return len;
}

static void usage(void)
{
	fprintf(stderr, "usage: p2000-mcu-ready [--dry-run] [--settings-file PATH]\n"
			"       p2000-mcu-ready --send [--tty PATH] [--gate-file PATH] [--settings-file PATH]\n"
			"       p2000-mcu-ready --settings-only [--send] [same options]\n"
			"       p2000-mcu-ready --car-data 0..255 [--listen HEX14,...] [--send] [--tty PATH] [--gate-file PATH]\n"
			"       p2000-mcu-ready --hold 0..10 [--rules HEX14,...] [--send] [--tty PATH] [--gate-file PATH]\n"
			"       p2000-mcu-ready --fault-codes read|clear --unit HH [--send] [--tty PATH] [--gate-file PATH]\n"
			"       p2000-mcu-ready --camera off|rear|front [--round 0..255] [--send] [--tty PATH] [--gate-file PATH]\n");
}

/*
 * Boot car settings (research/reverse-camera.md sections 7 and 8). After the
 * ready frame stock sends six one-byte car settings (group 16, one frame
 * each, in this order, 30 ms apart; docs/vendor-system/MCU.md,
 * "What the stock SoC sends").
 * Without them the MCU reports no reverse, steering or radar. Values come
 * from the first of these files that exists (one lookup order, not merged):
 *
 *   1. /var/lib/openp2000/car-settings.conf   persistent state (later)
 *   2. /etc/openp2000/car-settings.conf       the root image's default
 *
 * Neither present: only the ready frame is sent (the behaviour before this
 * feature). --settings-file PATH replaces the lookup (tests). A file that
 * exists but does not parse sends NO settings (the ready frame still goes).
 *
 * Format, one setting per line: ID=VALUE, ID as 0x83 (hex, 0x prefix), VALUE
 * a plain decimal number; blank lines and lines starting with # are ignored;
 * nothing else (no spaces around =, no trailing text, no duplicates, no other
 * IDs). VALUE is the choice index of the Car Setting row
 * (docs/vendor-system/VEHICLE.md),
 * bounded per ID by the number of stock choices:
 *   0x83 0..3  0x8A 0..2  0x84 0..6 (sent as index * 5 seconds, as stock)
 *   0x87 0..2  0x93 0..1  0x94 0..1
 * Frames are sent for the IDs present, in the stock order above.
 */
#define SETTINGS_ETC	"/etc/openp2000/car-settings.conf"
#define SETTINGS_VAR	"/var/lib/openp2000/car-settings.conf"
#define SETTING_GAP_MS	50	/* stock: 30 ms; we wait at least that */

struct setting { unsigned id, max, mult; int have; unsigned value; };

static struct setting settings[] = {	/* stock order */
	{ 0x83, 3, 1, 0, 0 }, { 0x8a, 2, 1, 0, 0 }, { 0x84, 6, 5, 0, 0 },
	{ 0x87, 2, 1, 0, 0 }, { 0x93, 1, 1, 0, 0 }, { 0x94, 1, 1, 0, 0 },
};
#define NSETTINGS (sizeof settings / sizeof settings[0])

/* Parse one line (no newline); 0 ok, -1 error with a message in why. */
static int parse_setting_line(char *line, const char **why)
{
	char *e;
	unsigned long id, v;
	size_t i;

	if (!*line || *line == '#')
		return 0;
	if (line[0] != '0' || line[1] != 'x' || !strchr("0123456789abcdefABCDEF", line[2] ? line[2] : 'g')) {
		*why = "ID must be 0x<hex>";
		return -1;
	}
	id = strtoul(line, &e, 16);
	if (*e != '=') {
		*why = "expected ID=VALUE";
		return -1;
	}
	for (i = 0; i < NSETTINGS && settings[i].id != id; i++)
		;
	if (i == NSETTINGS) {
		*why = "not one of the six car settings";
		return -1;
	}
	e++;
	if (*e < '0' || *e > '9') {
		*why = "VALUE must be a decimal number";
		return -1;
	}
	v = strtoul(e, &e, 10);
	if (*e) {
		*why = "trailing text after VALUE";
		return -1;
	}
	if (v > settings[i].max) {
		*why = "VALUE above the stock choice count for this ID";
		return -1;
	}
	if (settings[i].have) {
		*why = "duplicate ID";
		return -1;
	}
	settings[i].have = 1;
	settings[i].value = v;
	return 0;
}

/* Load the settings file into settings[]. Returns the number of settings
 * (0 when the file is absent), or -1 when it exists and is invalid. */
static int load_settings(const char *path)
{
	char line[96];
	FILE *fp = fopen(path, "r");
	int n = 0, lineno = 0;
	size_t i;

	if (!fp) {
		if (errno == ENOENT)
			return 0;
		fprintf(stderr, "p2000-mcu-ready: %s: %s\n", path, strerror(errno));
		return -1;
	}
	while (fgets(line, sizeof line, fp)) {
		const char *why = "";
		size_t l = strlen(line);

		lineno++;
		if (l && line[l - 1] == '\n')
			line[--l] = 0;
		else if (!feof(fp)) {
			fprintf(stderr, "p2000-mcu-ready: %s:%d: line too long\n", path, lineno);
			fclose(fp);
			return -1;
		}
		if (parse_setting_line(line, &why)) {
			fprintf(stderr, "p2000-mcu-ready: %s:%d: %s\n", path, lineno, why);
			fclose(fp);
			return -1;
		}
	}
	fclose(fp);
	for (i = 0; i < NSETTINGS; i++)
		n += settings[i].have;
	return n;
}

#define CAR_FORMAT	2		/* of the openp2000-mcu project */
#define ENTRY		7
#define ENTRIES		32
#define RULES		8		/* --rules: buttons */
#define LONGEST_HOLD	10
#define CAMERA_STAYS	3		/* --camera, seconds */
/*
 * A frame of at most 24 bytes. The kernel's driver takes the UART's FIFO for 32
 * bytes deep and refills it 16 at a time without looking; what was seen on the
 * car (frames of 59 bytes unheard, of 25 heard) fits a FIFO of 16, where that
 * loses bytes while the gate counts them as sent. 24 leave without a loss.
 */
#define PER_FRAME	2

/* "0000031d0a0000,...": the bytes into out; how many entries, at most max, or -1. */
static int parse_entries(const char *s, unsigned char *out, int max)
{
	int n = 0, i;

	while (*s) {
		if (n == max || strspn(s, "0123456789abcdefABCDEF") != 2 * ENTRY)
			return -1;
		for (i = 0; i < ENTRY; i++, s += 2) {
			char b[3] = { s[0], s[1], 0 };

			*out++ = strtoul(b, NULL, 16);
		}
		n++;
		if (*s && (*s++ != ',' || !*s))
			return -1;
	}
	return n;
}

/* The tty whose device is the UART at 0xE8000000, as init's mcu_listen finds it. */
static int find_mcu_tty(char *path, size_t size)
{
	glob_t g;
	size_t i;
	int found = 0;

	if (glob("/sys/class/tty/ttyAMA*", 0, NULL, &g) != 0)
		return 0;
	for (i = 0; i < g.gl_pathc && !found; i++) {
		char dev[PATH_MAX], real[PATH_MAX];

		snprintf(dev, sizeof dev, "%s/device", g.gl_pathv[i]);
		if (!realpath(dev, real) || !strstr(real, MCU_UART_ADDR))
			continue;
		snprintf(path, size, "/dev/%s", strrchr(g.gl_pathv[i], '/') + 1);
		found = 1;
	}
	globfree(&g);
	return found;
}

/* 1 if the tty's device tree node says receive-only, 0 if not, -1 if it has no node. */
static int rx_only(const char *tty)
{
	const char *name = strrchr(tty, '/');
	char p[PATH_MAX];

	name = name ? name + 1 : tty;
	snprintf(p, sizeof p, "/sys/class/tty/%s/device/of_node", name);
	if (access(p, F_OK) != 0)
		return -1;
	snprintf(p, sizeof p, "/sys/class/tty/%s/device/of_node/p2000,rx-only", name);
	return access(p, F_OK) == 0;
}

static void on_alarm(int s) { (void)s; }

/* One write of a command to the gate (sysfs: one store call). */
static int gate_write(const char *gate, const char *cmd)
{
	int fd = open(gate, O_WRONLY);
	ssize_t n;

	if (fd < 0)
		return -1;
	n = write(fd, cmd, strlen(cmd));
	if (close(fd) || n != (ssize_t)strlen(cmd))
		return -1;
	return 0;
}

/* The gate's state line, without its newline. */
static int gate_read(const char *gate, char *buf, size_t size)
{
	int fd = open(gate, O_RDONLY);
	size_t have = 0;
	ssize_t n;

	if (fd < 0)
		return -1;
	while (have + 1 < size && (n = read(fd, buf + have, size - 1 - have)) > 0)
		have += n;
	close(fd);
	buf[have] = 0;
	buf[strcspn(buf, "\n")] = 0;
	return 0;
}

/* The value of " key=" in a state line, or -1. */
static long gate_field(const char *line, const char *key)
{
	char k[32];
	const char *p;

	snprintf(k, sizeof k, " %s=", key);
	p = strstr(line, k);
	return p ? strtol(p + strlen(k), NULL, 10) : -1;
}

/* Write the whole frame; 0 when all of it was accepted by the tty. */
static int write_frame(int fd, const unsigned char *f, size_t len)
{
	size_t done = 0;

	while (done < len) {
		ssize_t w = write(fd, f + done, len - done);

		if (w > 0) {
			done += w;
		} else if (w < 0 && errno == EAGAIN) {
			struct pollfd p = { .fd = fd, .events = POLLOUT };

			if (poll(&p, 1, 1000) <= 0) {
				fprintf(stderr, "p2000-mcu-ready: port not writable; %zu of %zu bytes queued\n",
					done, len);
				return -1;
			}
		} else if (!(w < 0 && errno == EINTR)) {
			perror("write");
			return -1;
		}
	}
	return 0;
}

/* Wait at most 2 s until the bytes have left; on failure drop the rest. */
static int drain(int fd)
{
	struct sigaction sa;

	memset(&sa, 0, sizeof sa);
	sa.sa_handler = on_alarm;
	sigaction(SIGALRM, &sa, NULL);
	alarm(2);
	if (tcdrain(fd)) {
		fprintf(stderr, "p2000-mcu-ready: frame queued but not drained within 2 s (%s); "
				"output queue discarded\n", strerror(errno));
		tcflush(fd, TCOFLUSH);
		alarm(0);
		return -1;
	}
	alarm(0);
	return 0;
}

static void print_frame(const char *what, const unsigned char *f, size_t len)
{
	size_t i;

	printf("%s:", what);
	for (i = 0; i < len; i++)
		printf(" %02x", f[i]);
	printf("\n");
}

static void sleep_ms(unsigned ms)
{
	struct timespec ts = { ms / 1000, (ms % 1000) * 1000000L };

	while (nanosleep(&ts, &ts) && errno == EINTR)
		;
}

/* One gated session: exactly this frame, then the gate closed again.
 * 0 sent; 1 not (all) sent; 4 the gate's report is wrong. */
static int gate_session(int fd, const char *gate, const unsigned char *f, size_t len)
{
	char state[160] = "", cmd[16];
	int ok, tries, opened;

	/* Echo still pending in the line discipline goes out with the next
	 * write: push it now, into the closed gate, with an empty write. Then
	 * drop whatever the tty holds for output. */
	if (write(fd, f, 0) < 0 || tcflush(fd, TCOFLUSH)) {
		perror("flushing the output queue");
		return 1;
	}
	snprintf(cmd, sizeof cmd, "open %zu\n", len);
	/* The gate refuses (EBUSY) until the previous session's transmitter is idle. */
	for (tries = 0; (opened = gate_write(gate, cmd)) && errno == EBUSY && tries < 40; tries++)
		sleep_ms(50);
	if (opened) {
		fprintf(stderr, "p2000-mcu-ready: %s: cannot open the gate (%s); nothing sent\n",
			gate, strerror(errno));
		return 1;
	}
	if (gate_read(gate, state, sizeof state) || strncmp(state, "open ", 5) ||
	    gate_field(state, "budget") != (long)len || gate_field(state, "sent") != 0) {
		fprintf(stderr, "p2000-mcu-ready: gate not open as asked (\"%s\"); nothing sent\n", state);
		gate_write(gate, "close\n");
		return 1;
	}
	printf("gate open: %s\n", state);
	ok = !write_frame(fd, f, len);
	ok = !drain(fd) && ok;
	/* Close in every case, then believe only the gate's own count. */
	if (gate_write(gate, "close\n"))
		fprintf(stderr, "p2000-mcu-ready: %s: close failed (%s)\n", gate, strerror(errno));
	if (gate_read(gate, state, sizeof state) || strncmp(state, "closed ", 7)) {
		fprintf(stderr, "p2000-mcu-ready: GATE NOT CLOSED (\"%s\")\n", state);
		return 4;
	}
	printf("gate closed: %s\n", state);
	if (gate_field(state, "sent") != (long)len || gate_field(state, "dropped") != 0 ||
	    gate_field(state, "idle") != 1) {
		fprintf(stderr, "p2000-mcu-ready: the gate reports %ld bytes sent, %ld dropped, idle %ld; "
				"wanted exactly %zu, 0, 1\n", gate_field(state, "sent"),
			gate_field(state, "dropped"), gate_field(state, "idle"), len);
		return 4;
	}
	return ok ? 0 : 1;
}

static int send_one(int fd, const char *gate, const char *tty, const unsigned char *f, size_t len)
{
	int rc;

	if (!gate)
		rc = (write_frame(fd, f, len) || drain(fd)) ? 1 : 0;
	else
		rc = gate_session(fd, gate, f, len);
	if (!rc)
		printf("sent %zu bytes to %s%s\n", len, tty, gate ? " through the gate" : "");
	return rc;
}

int main(int argc, char **argv)
{
	static const unsigned char payload[] = { 0x02, 0x00 };
	unsigned char f[16], sf[NSETTINGS][16], entries[ENTRIES * ENTRY], lf[ENTRIES / PER_FRAME + 1][64];
	size_t sl[NSETTINGS], llen[ENTRIES / PER_FRAME + 1];
	char found[64], gatebuf[PATH_MAX] = "";
	const char *tty = NULL, *gate = NULL, *sfile = NULL;
	struct termios tio;
	size_t len, i;
	int send = 0, fd, r, node, nset, rc, sent_ready = 0, only = 0, sent_any = 0, car = -1, hold = -1, nentries = -1, nrules = -1, nlist = 0, codes = 0, unit = -1, camera = -1, round = -1;

	for (r = 1; r < argc; r++) {
		if (!strcmp(argv[r], "--send"))
			send = 1;
		else if (!strcmp(argv[r], "--settings-only"))
			only = 1;
		else if (!strcmp(argv[r], "--car-data") && r + 1 < argc) {
			char *end;
			long v = strtol(argv[++r], &end, 10);

			if (end == argv[r] || *end || v < 0 || v > 255) {
				usage();
				return 2;
			}
			car = v;
		} else if (!strcmp(argv[r], "--listen") && r + 1 < argc) {
			nentries = parse_entries(argv[++r], entries, ENTRIES);
			if (nentries < 0) {
				usage();
				return 2;
			}
		} else if (!strcmp(argv[r], "--hold") && r + 1 < argc) {
			char *end;
			long v = strtol(argv[++r], &end, 10);

			if (end == argv[r] || *end || v < 0 || v > LONGEST_HOLD) {
				usage();
				return 2;
			}
			hold = v;
		} else if (!strcmp(argv[r], "--rules") && r + 1 < argc) {
			nrules = parse_entries(argv[++r], entries, RULES);
			if (nrules < 1) {
				usage();
				return 2;
			}
		} else if (!strcmp(argv[r], "--fault-codes") && r + 1 < argc) {
			r++;
			codes = !strcmp(argv[r], "read") ? 1 : !strcmp(argv[r], "clear") ? 2 : 0;
			if (!codes) {
				usage();
				return 2;
			}
		} else if (!strcmp(argv[r], "--unit") && r + 1 < argc) {
			if (strlen(argv[++r]) != 2 || strspn(argv[r], "0123456789abcdefABCDEF") != 2) {
				usage();
				return 2;
			}
			unit = strtoul(argv[r], NULL, 16);
		} else if (!strcmp(argv[r], "--camera") && r + 1 < argc) {
			r++;
			camera = !strcmp(argv[r], "off") ? 0 : !strcmp(argv[r], "rear") ? 1 : !strcmp(argv[r], "front") ? 2 : -1;
			if (camera < 0) {
				usage();
				return 2;
			}
		} else if (!strcmp(argv[r], "--round") && r + 1 < argc) {
			char *end;
			long v = strtol(argv[++r], &end, 10);

			if (end == argv[r] || *end || v < 0 || v > 255) {
				usage();
				return 2;
			}
			round = v;
		} else if (!strcmp(argv[r], "--dry-run") || !strcmp(argv[r], "-n"))
			send = 0;
		else if (!strcmp(argv[r], "--tty") && r + 1 < argc)
			tty = argv[++r];
		else if (!strcmp(argv[r], "--gate-file") && r + 1 < argc)
			gate = argv[++r];
		else if (!strcmp(argv[r], "--settings-file") && r + 1 < argc)
			sfile = argv[++r];
		else {
			usage();
			return 2;
		}
	}
	/* --dry-run wins wherever it appears. */
	for (r = 1; r < argc; r++)
		if (!strcmp(argv[r], "--dry-run") || !strcmp(argv[r], "-n"))
			send = 0;

	len = frame(f, 0x00, 0x13, 0x59, payload, sizeof payload);
	if (len != sizeof documented || memcmp(f, documented, len)) {
		fprintf(stderr, "p2000-mcu-ready: built frame differs from the documented bytes\n");
		return 1;
	}
	/* The two requests go alone; a hold needs its buttons, and buttons a hold. */
	if ((hold >= 0 && (car >= 0 || only || nentries >= 0)) || (nrules >= 0 && hold < 0) || (hold > 0 && nrules < 0)) {
		usage();
		return 2;
	}
	if (!codes != (unit < 0) || (codes && (car >= 0 || hold >= 0 || only))) {
		usage();
		return 2;
	}
	/* A camera needs its round; off has none. */
	if ((camera > 0) != (round >= 0) || (camera >= 0 && (car >= 0 || hold >= 0 || codes || only || nentries >= 0))) {
		usage();
		return 2;
	}
	if (nentries >= 0 && car < 0) {
		usage();
		return 2;
	}
	if (nentries >= 0 || nrules >= 0) {
		int at = 0, all = nrules >= 0 ? nrules : nentries;

		do {		/* the list in parts, each with its place in the whole */
			unsigned char p[3 + PER_FRAME * ENTRY] = { CAR_FORMAT, all, at };
			int n = all - at < PER_FRAME ? all - at : PER_FRAME;

			memcpy(p + 3, entries + at * ENTRY, n * ENTRY);
			llen[nlist] = frame(lf[nlist], 0x00, 0x16, nrules >= 0 ? 0xc2 : 0xc1, p, 3 + n * ENTRY);
			print_frame(nrules >= 0 ? "16/c2 buttons" : "16/c1 messages", lf[nlist], llen[nlist]);
			nlist++;
			at += n;
		} while (at < all);
	}
	if (car >= 0) {		/* this frame in place of the ready frame, nothing after it */
		unsigned char p[2] = { CAR_FORMAT, car };

		if (only) {
			usage();
			return 2;
		}
		len = frame(f, 0x00, 0x16, 0xc0, p, 2);
		print_frame("16/c0 car data", f, len);
	} else if (hold >= 0) {	/* likewise */
		unsigned char p[2] = { CAR_FORMAT, hold };

		len = frame(f, 0x00, 0x16, 0xc3, p, 2);
		print_frame("16/c3 hold", f, len);
	} else if (codes) {	/* likewise */
		unsigned char p[3] = { CAR_FORMAT, unit, codes };

		len = frame(f, 0x00, 0x16, 0xc4, p, 3);
		print_frame("16/c4 fault codes", f, len);
	} else if (camera >= 0) {	/* likewise */
		unsigned char p[4] = { CAR_FORMAT, camera, camera ? CAMERA_STAYS : 0, camera ? round : 0 };

		len = frame(f, 0x00, 0x16, 0xc5, p, 4);
		print_frame("16/c5 camera", f, len);
	} else if (!only)
		print_frame("13/59 ready", f, len);

	/* The settings: validated before anything is opened or sent. */
	if (!sfile)
		sfile = access(SETTINGS_VAR, F_OK) == 0 ? SETTINGS_VAR : SETTINGS_ETC;
	nset = car >= 0 || hold >= 0 || codes || camera >= 0 ? 0 : load_settings(sfile);
	if (car >= 0 || hold >= 0 || codes || camera >= 0)
		;
	else if (nset < 0)
		printf("car settings: %s invalid or unreadable: none will be sent\n", sfile);
	else if (nset == 0)
		printf("car settings: none (no %s)\n", sfile);
	else
		printf("car settings from %s\n", sfile);
	for (i = 0; i < NSETTINGS && nset > 0; i++) {
		unsigned char v = settings[i].value * settings[i].mult;
		char what[24];

		sl[i] = 0;
		if (!settings[i].have)
			continue;
		sl[i] = frame(sf[i], 0x00, 0x16, settings[i].id, &v, 1);
		snprintf(what, sizeof what, "16/%02x setting", settings[i].id);
		print_frame(what, sf[i], sl[i]);
	}
	if (!send) {
		printf("dry run: nothing opened or sent (--send to write it)\n");
		return nset < 0 ? 5 : 0;
	}
	if (only && nset <= 0) {	/* nothing to send: open nothing */
		printf("settings only: no settings to send\n");
		return nset < 0 ? 5 : 0;
	}

	if (!tty) {
		if (!find_mcu_tty(found, sizeof found)) {
			fprintf(stderr, "p2000-mcu-ready: no ttyAMA* at %s\n", MCU_UART_ADDR);
			return 1;
		}
		tty = found;
	}
	{
		const char *name = strrchr(tty, '/');

		name = name ? name + 1 : tty;
		if (!gate)
			snprintf(gatebuf, sizeof gatebuf, "/sys/class/tty/%s/" GATE_ATTR, name);
	}
	if (!gate && access(gatebuf, F_OK) == 0)
		gate = gatebuf;
	node = rx_only(tty);
	if (!gate && node == 1) {
		fprintf(stderr, "p2000-mcu-ready: %s is receive-only (p2000,rx-only) and has no transmit "
				"gate: the driver would discard the frame; nothing sent\n", tty);
		return 3;
	}
	if (!gate && node == 0) {
		fprintf(stderr, "p2000-mcu-ready: %s has no transmit gate (%s); refusing to write to an "
				"ungated device tree port; nothing sent\n", tty, gatebuf);
		return 3;
	}
	if (!gate)
		printf("%s has no device tree node and no gate: writing directly\n", tty);

	fd = open(tty, O_WRONLY | O_NOCTTY | O_NONBLOCK);
	if (fd < 0) {
		perror(tty);
		return 1;
	}
	/* Exactly the listener's settings (k419/tools/mculisten.c), so both agree. */
	if (tcgetattr(fd, &tio)) {
		perror("tcgetattr");
		return 1;
	}
	cfmakeraw(&tio);
	tio.c_cflag |= CLOCAL | CREAD;
	tio.c_cflag &= ~(CRTSCTS | CSTOPB | PARENB);
	tio.c_iflag &= ~(IXON | IXOFF | IXANY);
	tio.c_cc[VMIN] = 1;
	tio.c_cc[VTIME] = 0;
	cfsetispeed(&tio, B115200);
	cfsetospeed(&tio, B115200);
	if (tcsetattr(fd, TCSANOW, &tio)) {
		perror("tcsetattr");
		return 1;
	}
	/* Output stopped by an XOFF received while IXON was still on stays
	 * stopped on some systems after IXON is cleared: restart it. This only
	 * resumes our side's output; nothing is sent by it (no IXOFF). */
	tcflow(fd, TCOON);

	for (i = 0; i < (size_t)nlist; i++) {
		rc = send_one(fd, gate, tty, lf[i], llen[i]);
		if (rc)
			return rc;
		sleep_ms(SETTING_GAP_MS);
	}
	if (!only) {
		rc = send_one(fd, gate, tty, f, len);
		if (rc)
			return rc;
		sent_ready = 1;
	}
	for (i = 0; i < NSETTINGS && nset > 0; i++) {
		if (!settings[i].have)
			continue;
		if (sent_ready || sent_any)
			sleep_ms(SETTING_GAP_MS);
		sent_any = 1;
		rc = send_one(fd, gate, tty, sf[i], sl[i]);
		if (rc) {
			fprintf(stderr, "p2000-mcu-ready: setting 16/%02x not sent; stopping\n", settings[i].id);
			return rc;
		}
	}
	close(fd);
	return sent_ready && nset < 0 ? 5 : 0;
}
