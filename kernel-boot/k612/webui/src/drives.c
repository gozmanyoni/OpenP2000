/* openp2000-webui: the drives the UI's drive recorder has written
 * (research/drive-recorder-20261229.md; the fork's openp2000/drives.rs is the writer).
 *
 * /run/openp2000-drives/<number>.log, this start's drives in full: 128 byte records, the
 * first a summary, then one a second. /var/lib/openp2000/drives.dat in the root, kept: "OPDRIVE1",
 * the timers' results (240 bytes), then summaries, the oldest first. Read and deleted here,
 * never written. The UI sees within a second that they are gone.
 *
 * One reply holds at most PART records, so the server never has a whole drive in memory.
 * What the records mean is the page's business (ui/replay.js).
 * SPDX-License-Identifier: GPL-2.0
 * Copyright (C) 2026 Yoni Gozman */
#include "drives.h"
#include "status.h"
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#define LOGS "/run/openp2000-drives"
#define KEPT "/var/lib/openp2000/drives.dat"
#define CONF "/var/lib/openp2000/telemetry.conf"
#define RECORD 128
#define SUMMARY 32	/* bytes of a summary that are in use */
#define HEAD (8 + 5 * 6 * 8)
#define KEPT_MAX (HEAD + 100 * RECORD)
#define LOGS_MAX 256
#define PART 512

static void root_path(char *buf, size_t n, const char *p) { snprintf(buf, n, "%s%s%s", g_prefix, g_root, p); }

static uint32_t le32(const uint8_t *b) { return b[0] | b[1] << 8 | b[2] << 16 | (uint32_t)b[3] << 24; }

/* a drive's number: digits only, as the recorder writes them; 0 for anything else */
static uint32_t number(const char *s, const char *suffix)
{
	uint64_t v = 0;
	const char *p = s;
	for (; *p >= '0' && *p <= '9' && p - s < 10; p++) v = v * 10 + (*p - '0');
	return p == s || *s == '0' || strcmp(p, suffix) || v > UINT32_MAX ? 0 : (uint32_t)v;
}

static int open_file(const char *path, off_t *size)
{
	struct stat st;
	int fd = open(path, O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK);
	if (fd < 0) return -1;
	if (fstat(fd, &st) || !S_ISREG(st.st_mode)) { close(fd); return -1; }
	*size = st.st_size;
	return fd;
}

static int open_log(uint32_t id, off_t *size)
{
	char path[600];
	snprintf(path, sizeof path, "%s" LOGS "/%u.log", g_prefix, id);
	return open_file(path, size);
}

/* the numbers of the logs there are, sorted */
static int by_number(const void *a, const void *b)
{
	uint32_t x = *(const uint32_t *)a, y = *(const uint32_t *)b;
	return x < y ? -1 : x > y;
}

static int logs(uint32_t *ids)
{
	char path[600];
	int n = 0;
	snprintf(path, sizeof path, "%s" LOGS, g_prefix);
	DIR *d = opendir(path);
	if (!d) return 0;
	for (struct dirent *e; n < LOGS_MAX && (e = readdir(d));)
		if ((ids[n] = number(e->d_name, ".log"))) n++;
	closedir(d);
	qsort(ids, n, sizeof *ids, by_number);
	return n;
}

static int recorder_on(void)
{
	char path[600], buf[4096];
	root_path(path, sizeof path, CONF);
	if (read_file(path, buf, sizeof buf) < 0) return 0;
	int on = 0;
	for (char *line = strtok(buf, "\n"); line; line = strtok(NULL, "\n"))
		if (!strncmp(line, "drives=", 7)) on = !strcmp(line + 7, "on");
	return on;
}

static void put(struct sb *o, const uint8_t *summary, long records, int *n)
{
	char h[2 * SUMMARY + 1];
	if (!le32(summary + 8)) return;	/* not a second long */
	hex(h, summary, SUMMARY);
	sb_printf(o, "%s{\"id\":%u,\"log\":%s,\"summary\":\"%s\"}", (*n)++ ? "," : "", le32(summary), records > 0 ? "true" : "false", h);
}

/* the oldest first; one that is in both places as its log has it */
void drives_list(struct sb *o)
{
	static uint8_t kept[KEPT_MAX];
	uint32_t ids[LOGS_MAX];
	char path[600];
	int count = logs(ids), n = 0, at = 0;
	off_t size = 0;
	ssize_t have = 0;
	root_path(path, sizeof path, KEPT);
	int fd = open_file(path, &size);
	if (fd >= 0) {
		have = size >= HEAD && size <= KEPT_MAX ? pread(fd, kept, size, 0) : 0;
		close(fd);
		if (have != size || memcmp(kept, "OPDRIVE1", 8)) have = 0;
	}
	int summaries = have ? (have - HEAD) / RECORD : 0;
	sb_printf(o, "{\"on\":%s,\"drives\":[", recorder_on() ? "true" : "false");
	for (int i = 0; i <= summaries; i++) {
		const uint8_t *s = kept + HEAD + (size_t)i * RECORD;
		uint32_t id = i < summaries ? le32(s) : UINT32_MAX;
		int logged = 0;
		for (; at < count && ids[at] <= id; at++) {
			uint8_t head[RECORD];
			fd = open_log(ids[at], &size);
			if (fd < 0) continue;
			if (pread(fd, head, RECORD, 0) == RECORD && le32(head) == ids[at]) {
				put(o, head, size / RECORD - 1, &n);
				logged |= ids[at] == id;
			}
			close(fd);
		}
		if (i < summaries && !logged) put(o, s, 0, &n);
	}
	sb_puts(o, "]}");
}

int drives_log(struct sb *o, const char *name, int from)
{
	uint32_t id = number(name, "");
	off_t size;
	int fd = id ? open_log(id, &size) : -1;
	if (fd < 0) return -1;
	char *buf = malloc((1 + PART) * RECORD);
	int rc = -1;
	/* the recorder may take the first hour away while this reads: then `first` moves, and
	 * what was read is another second's */
	for (int try = 0; buf && rc && try < 3; try++) {
		uint8_t again[RECORD];
		if (pread(fd, buf, RECORD, 0) != RECORD) break;
		uint32_t first = le32((uint8_t *)buf + 20), start = from > 0 && (uint32_t)from > first ? (uint32_t)from : first;
		ssize_t n = pread(fd, buf + RECORD, PART * RECORD, (off_t)(1 + (uint64_t)(start - first)) * RECORD);
		if (n < 0 || pread(fd, again, RECORD, 0) != RECORD) break;
		if (le32(again + 20) != first) continue;
		sb_putn(o, buf, RECORD + n / RECORD * RECORD);
		rc = 0;
	}
	free(buf);
	close(fd);
	return rc;
}

int drives_delete(void)
{
	uint32_t ids[LOGS_MAX];
	char path[600];
	int failed = 0;
	/* the kept file first: its absence is what tells the recorder */
	root_path(path, sizeof path, KEPT);
	if (unlink(path) && errno != ENOENT) failed = 1;
	for (int count = logs(ids), i = 0; i < count; i++) {
		snprintf(path, sizeof path, "%s" LOGS "/%u.log", g_prefix, ids[i]);
		if (unlink(path) && errno != ENOENT) failed = 1;
	}
	return failed ? -1 : 0;
}
