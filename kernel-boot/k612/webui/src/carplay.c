/* openp2000-webui: CarPlay's driving side and the button back to the car
 * (research/carplay-hand-and-button-20261216.md).
 *
 * Driving side: the hand= line of the root's /var/lib/openp2000/ui-settings.conf,
 * the UI's file of kept settings (fork settings/kept.rs), which carplay-config.sh
 * puts into LIVI's config.json at the next start, over the stick's CP_HAND. Only
 * that line is changed here: the file is read, its other lines are kept as they
 * are, and the result is written as .new and renamed over it. The UI lays its own
 * changes over the file as it is when it writes (it keeps no copy of the file), so
 * neither writer loses the other's lines; only two writes within the same few
 * milliseconds can still lose one of them (both rename over the file). That race
 * is accepted: both are a person changing a setting.
 *
 * The button back to the car: its name (carplay-label.conf, one line label=NAME)
 * and its pictures (carplay-icon-{120,180,256}.png) in the same directory, which
 * carplay-config.sh turns into oemName and carplayIcon120/180/256 at the next
 * start. A picture is checked, not decoded: PNG signature, IHDR first, its width
 * and height the slot's, at most ICON_MAX bytes. The page makes the three sizes
 * from the owner's own picture; no picture is offered here.
 *
 * The car's name for the phones (car-name.conf, lines make= and model=): both scripts
 * that start LIVI read it, carplay-config.sh for the name a phone lists, openp2000-carplay
 * for the make and model it is told.
 *
 * The owner's pictures of the car on Home (home-summer.img, home-winter.img: the sports car
 * on its two sets of wheels), a PNG or JPEG of a size in HOME_SIZES, at most HOME_MAX
 * bytes. The UI shows them in place of the built-in ones (openp2000-ui, display/home_picture.rs).
 * Checked like the button's: the header, not the picture. The page makes size and format
 * (ui/picture.js).
 *
 * All the files are kept in the NAND state (nand-root.sh NAND_STATE_COPY). Nothing
 * here talks to the phone, LIVI or the MCU.
 * SPDX-License-Identifier: GPL-2.0
 * Copyright (C) 2026 Yoni Gozman */
#include "carplay.h"
#include "status.h"
#include "util.h"
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/statvfs.h>
#include <unistd.h>

#define DIR_PATH "/var/lib/openp2000"
#define UI_SETTINGS "/ui-settings.conf"
#define LABEL_FILE "/carplay-label.conf"
#define UI_MAX 1024	/* carplay-config.sh and kept.rs ignore a longer file */
#define NAME_FILE "/car-name.conf"
#define PROFILE "/etc/openp2000/car-profile"	/* the car this image is for */
#define LABEL_MAX 20
#define NAME_MAX_CHARS 24
#define ICON_MAX 24576	/* carplay-config.sh's limit too */
#define HOME_MAX 49152	/* home_picture.rs's limit too */
#define STATE "/r/state"	/* the flash state, and what a picture must leave free there */
#define STATE_SPARE 16384
static const int SIZES[3] = { 120, 180, 256 };

static void path_of(char *buf, size_t n, const char *file) { snprintf(buf, n, "%s%s%s%s", g_prefix, g_root, DIR_PATH, file); }
static void icon_path(char *buf, size_t n, int size) { char f[32]; snprintf(f, sizeof f, "/carplay-icon-%d.png", size); path_of(buf, n, f); }

/* a regular file of at most cap-1 bytes into buf (NUL terminated): its length; -1 when absent,
 * -2 when not a regular file, -3 when longer */
static long small_file(const char *path, char *buf, size_t cap)
{
	struct stat st;
	if (lstat(path, &st)) return -1;
	if (!S_ISREG(st.st_mode)) return -2;
	if ((size_t)st.st_size >= cap) return -3;
	int fd = open(path, O_RDONLY | O_NOFOLLOW | O_CLOEXEC);
	if (fd < 0) return -1;
	ssize_t n = read(fd, buf, cap - 1);
	close(fd);
	if (n < 0) return -1;
	buf[n] = 0;
	return n;
}

/* data as PATH.new (never through a link), flushed, renamed over PATH */
static int write_atomic(const char *path, const void *data, size_t len)
{
	char dir[512], tmp[540];
	path_of(dir, sizeof dir, "");
	if (mkdir(dir, 0755) && errno != EEXIST) return -1;
	snprintf(tmp, sizeof tmp, "%s.new", path);
	unlink(tmp);
	int fd = open(tmp, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0644);
	if (fd < 0) return -1;
	int ok = write(fd, data, len) == (ssize_t)len && fsync(fd) == 0;
	ok = close(fd) == 0 && ok;
	if (!ok || rename(tmp, path)) { unlink(tmp); return -1; }
	return 0;
}

static int remove_file(const char *path) { return unlink(path) && errno != ENOENT ? -1 : 0; }

/* ---- driving side ---------------------------------------------------------- */

/* the last valid hand= line of the text, as carplay-config.sh reads it: '0', '1' or 0 */
static char hand_of(const char *text)
{
	char hand = 0;
	for (const char *l = text; l && *l; l = strchr(l, '\n') ? strchr(l, '\n') + 1 : NULL)
		if (!strncmp(l, "hand=", 5) && (l[5] == '0' || l[5] == '1') && (l[6] == '\n' || !l[6])) hand = l[5];
	return hand;
}

void driving_side_get(struct sb *b)
{
	char path[512], text[UI_MAX + 1];
	path_of(path, sizeof path, UI_SETTINGS);
	long n = small_file(path, text, sizeof text);
	char hand = n >= 0 ? hand_of(text) : 0;
	sb_printf(b, "{\"saved\":%s,\"applies\":\"next start\"}", hand == '1' ? "\"rhd\"" : hand == '0' ? "\"lhd\"" : "null");
}

int driving_side_set(const char *side, char *err, size_t errcap)
{
	const char *line = !strcmp(side, "lhd") ? "hand=0\n" : !strcmp(side, "rhd") ? "hand=1\n" : !strcmp(side, "default") ? "" : NULL;
	if (!line) { snprintf(err, errcap, "side must be lhd, rhd or default"); return 400; }
	char path[512], text[UI_MAX + 1];
	path_of(path, sizeof path, UI_SETTINGS);
	long n = small_file(path, text, sizeof text);
	if (n == -2) { snprintf(err, errcap, "ui-settings.conf is not a file"); return 409; }
	if (n < 0) {
		/* none yet, or one too long to be read by anyone: what the UI writes first */
		n = snprintf(text, sizeof text, "# Settings kept across power-offs, written by the OpenP2000 settings pages.\n"
						"# carplay-config.sh puts the valid lines into LIVI's config.json at start.\n");
	}
	struct sb o;
	sb_init(&o);
	for (char *l = text, *next; l && *l; l = next) {
		next = strchr(l, '\n');
		size_t len = next ? (size_t)(++next - l) : strlen(l);
		if (strncmp(l, "hand=", 5)) {
			sb_putn(&o, l, len);
			if (!next) sb_puts(&o, "\n");
		}
	}
	sb_puts(&o, line);
	int rc = 200;
	if (o.oom) { snprintf(err, errcap, "out of memory"); rc = 500; }
	else if (o.len > UI_MAX) { snprintf(err, errcap, "ui-settings.conf would be longer than %d bytes", UI_MAX); rc = 409; }
	else if ((o.len != (size_t)n || memcmp(o.s, text, n)) && write_atomic(path, o.s, o.len)) { snprintf(err, errcap, "cannot write the setting"); rc = 500; }
	sb_free(&o);
	return rc;
}

/* ---- the button back to the car --------------------------------------------- */

/* what carplay-config.sh takes as a name: 1 to MAX of the listed characters, no space at an end */
static int name_ok(const char *s, size_t max)
{
	size_t n = strlen(s);
	if (!n || n > max || s[0] == ' ' || s[n - 1] == ' ') return 0;
	for (; *s; s++)
		if (!((*s >= 'A' && *s <= 'Z') || (*s >= 'a' && *s <= 'z') || (*s >= '0' && *s <= '9') || strchr(" .,:'&+()/!?_-", *s))) return 0;
	return 1;
}

/* the saved name, "" when there is none carplay-config.sh would take */
static void label_saved(char out[LABEL_MAX + 1])
{
	char path[512], text[64];
	path_of(path, sizeof path, LABEL_FILE);
	out[0] = 0;
	if (small_file(path, text, sizeof text) < 6 || strncmp(text, "label=", 6)) return;
	size_t n = strcspn(text + 6, "\n");
	if (n > LABEL_MAX) return;
	char v[LABEL_MAX + 1];
	memcpy(v, text + 6, n);
	v[n] = 0;
	if (name_ok(v, LABEL_MAX)) strcpy(out, v);
}

static uint32_t be32(const unsigned char *p) { return (uint32_t)p[0] << 24 | (uint32_t)p[1] << 16 | (uint32_t)p[2] << 8 | p[3]; }

/* a PNG header with that width and height */
static int png_is(const unsigned char *d, size_t n, uint32_t w, uint32_t h)
{
	static const unsigned char head[16] = { 0x89, 'P', 'N', 'G', '\r', '\n', 0x1a, '\n', 0, 0, 0, 13, 'I', 'H', 'D', 'R' };
	return n >= 33 && !memcmp(d, head, 16) && be32(d + 16) == w && be32(d + 20) == h;
}

/* what carplay-config.sh takes as a picture of SIZE */
static int png_ok(const unsigned char *d, size_t n, int size) { return n <= ICON_MAX && png_is(d, n, size, size); }

/* the saved picture of SIZE into buf (ICON_MAX + 1): its length, 0 when there is none usable */
static long icon_saved(int size, unsigned char *buf)
{
	char path[512];
	icon_path(path, sizeof path, size);
	long n = small_file(path, (char *)buf, ICON_MAX + 1);
	return n > 0 && png_ok(buf, n, size) ? n : 0;
}

static const char B64[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

static void b64_put(struct sb *b, const unsigned char *d, size_t n)
{
	char q[4];
	for (size_t i = 0; i < n; i += 3) {
		uint32_t v = (uint32_t)d[i] << 16 | (i + 1 < n ? (uint32_t)d[i + 1] << 8 : 0) | (i + 2 < n ? d[i + 2] : 0);
		q[0] = B64[v >> 18 & 63];
		q[1] = B64[v >> 12 & 63];
		q[2] = i + 1 < n ? B64[v >> 6 & 63] : '=';
		q[3] = i + 2 < n ? B64[v & 63] : '=';
		sb_putn(b, q, 4);
	}
}

/* strict standard base64 (padding only at the end) into out; the length, or -1 */
static long b64_decode(const char *s, unsigned char *out, size_t cap)
{
	size_t n = strlen(s), o = 0;
	if (!n || n % 4) return -1;
	size_t pad = s[n - 1] == '=' ? (s[n - 2] == '=' ? 2 : 1) : 0;
	if (n / 4 * 3 - pad > cap) return -1;
	for (size_t i = 0; i < n; i += 4) {
		uint32_t v = 0;
		for (size_t k = i; k < i + 4; k++) {
			const char *p = k < n - pad && s[k] ? strchr(B64, s[k]) : NULL;
			if (k < n - pad && !p) return -1;
			v = v << 6 | (p ? (uint32_t)(p - B64) : 0);
		}
		out[o++] = v >> 16;
		if (i + 4 < n || pad < 2) out[o++] = v >> 8 & 255;
		if (i + 4 < n || pad < 1) out[o++] = v & 255;
	}
	return (long)o;
}

/* this image is for the PCM 3.0 (else the BMW CIC) */
static int is_pcm30(void)
{
	char path[512], car[32];
	snprintf(path, sizeof path, "%s%s%s", g_prefix, g_root, PROFILE);
	return small_file(path, car, sizeof car) > 0 && !strcmp(car, "pcm30\n");
}

/* the button's name without the owner's: LIVI's default for this car (livi-core-proto, config.rs) */
static const char *default_label(void) { return is_pcm30() ? "Porsche PCM" : "OpenP2000"; }

void carplay_button_get(struct sb *b)
{
	char label[LABEL_MAX + 1];
	unsigned char *buf = malloc(ICON_MAX + 1);
	label_saved(label);
	int icons = 1;
	for (int i = 0; i < 3 && buf; i++) icons &= icon_saved(SIZES[i], buf) > 0;
	sb_puts(b, "{\"label\":");
	if (label[0]) sb_jstr(b, label); else sb_puts(b, "null");
	sb_printf(b, ",\"icons\":%s,\"default_label\":\"%s\",\"label_max\":%d,\"label_chars\":\"A-Z a-z 0-9 space . , : ' & + ( ) / ! ? _ -\","
		     "\"icon_max_bytes\":%d,\"sizes\":[120,180,256],\"applies\":\"next start\"",
		  buf && icons ? "true" : "false", default_label(), LABEL_MAX, ICON_MAX);
	long n = buf && icons ? icon_saved(120, buf) : 0;
	if (n) { sb_puts(b, ",\"icon120\":\""); b64_put(b, buf, n); sb_puts(b, "\""); }
	sb_puts(b, "}");
	free(buf);
}

int carplay_button_set(const char *body, size_t len, char *err, size_t errcap)
{
	const char *end = body + len, *ve, *v;
	int reset = 0, set_label = 0, set_icons = 0, rc = 400;
	char label[LABEL_MAX + 2] = "", path[512];
	unsigned char *png[3] = { 0 };
	long plen[3] = { 0 };
	char *text = NULL;

	if ((v = json_member(body, end, "reset", &ve))) {
		if (ve - v != 4 || memcmp(v, "true", 4)) { snprintf(err, errcap, "reset must be true"); goto out; }
		reset = 1;
	}
	if ((v = json_member(body, end, "label", &ve))) {
		if (json_str(v, ve, label, sizeof label) || (label[0] && !name_ok(label, LABEL_MAX))) {
			snprintf(err, errcap, "the name must be 1 to %d of A-Z a-z 0-9 space . , : ' & + ( ) / ! ? _ - (no space at an end), or \"\" for the default", LABEL_MAX);
			goto out;
		}
		set_label = 1;
	}
	if ((v = json_member(body, end, "icons", &ve))) {
		set_icons = 1;
		if (!(ve - v == 4 && !memcmp(v, "null", 4))) {
			const char *ie = ve;
			text = malloc(ICON_MAX * 4 / 3 + 8);
			for (int i = 0; i < 3; i++) png[i] = malloc(ICON_MAX + 1);
			if (!text || !png[0] || !png[1] || !png[2]) { snprintf(err, errcap, "out of memory"); rc = 500; goto out; }
			for (int i = 0; i < 3; i++) {
				char key[8];
				snprintf(key, sizeof key, "%d", SIZES[i]);
				const char *pe, *p = json_member(v, ie, key, &pe);
				if (!p || json_str(p, pe, text, ICON_MAX * 4 / 3 + 8) || (plen[i] = b64_decode(text, png[i], ICON_MAX)) < 0 ||
				    !png_ok(png[i], plen[i], SIZES[i])) {
					snprintf(err, errcap, "icons.%d must be a base64 PNG of %d x %d pixels, at most %d bytes", SIZES[i], SIZES[i], SIZES[i], ICON_MAX);
					goto out;
				}
			}
		}
	}
	if (!reset && !set_label && !set_icons) { snprintf(err, errcap, "expected {\"label\":..}, {\"icons\":{\"120\":..,\"180\":..,\"256\":..}} or {\"reset\":true}"); goto out; }
	if (reset && (set_label || set_icons)) { snprintf(err, errcap, "reset goes alone"); goto out; }
	/* everything checked: now the files (pictures first, the name last) */
	rc = 500;
	snprintf(err, errcap, "cannot write the files");
	if (reset || (set_icons && !png[0])) {
		for (int i = 0; i < 3; i++) { icon_path(path, sizeof path, SIZES[i]); if (remove_file(path)) goto out; }
	} else if (set_icons) {
		for (int i = 0; i < 3; i++) { icon_path(path, sizeof path, SIZES[i]); if (write_atomic(path, png[i], plen[i])) goto out; }
	}
	path_of(path, sizeof path, LABEL_FILE);
	if (reset || (set_label && !label[0])) {
		if (remove_file(path)) goto out;
	} else if (set_label) {
		char line[LABEL_MAX + 16];
		int n = snprintf(line, sizeof line, "label=%s\n", label);
		if (write_atomic(path, line, n)) goto out;
	}
	rc = 200;
	err[0] = 0;
out:
	free(text);
	for (int i = 0; i < 3; i++) free(png[i]);
	return rc;
}

/* ---- the owner's pictures of the car on Home ----------------------------------- */

static const char *const HOME[2] = { "summer", "winter" };

/* the sizes taken, the best first: as Home draws it on the BMW CIC (Art.home-width in theme.slint),
 * and on the PCM 3.0, which the CIC takes too for a picture that does not fit in HOME_MAX */
static const uint32_t HOME_SIZES[2][2] = { { 650, 302 }, { 400, 186 } };
static int home_first(void) { return is_pcm30() ? 1 : 0; }

static void home_path(char *buf, size_t n, int i) { char f[32]; snprintf(f, sizeof f, "/home-%s.img", HOME[i]); path_of(buf, n, f); }

/* a JPEG whose frame header has that width and height */
static int jpeg_is(const unsigned char *d, size_t n, uint32_t w, uint32_t h)
{
	if (n < 4 || d[0] != 0xff || d[1] != 0xd8) return 0;
	for (size_t i = 2; i + 9 <= n && d[i] == 0xff;) {
		int m = d[i + 1];
		if (m == 0xff) { i++; continue; }	/* fill */
		if (m >= 0xc0 && m <= 0xcf && m != 0xc4 && m != 0xc8 && m != 0xcc)
			return (uint32_t)(d[i + 5] << 8 | d[i + 6]) == h && (uint32_t)(d[i + 7] << 8 | d[i + 8]) == w;
		if (m == 0xd8 || m == 0xd9 || m == 0xda) return 0;	/* the picture itself, and no frame yet */
		size_t len = (size_t)d[i + 2] << 8 | d[i + 3];
		if (len < 2) return 0;
		i += 2 + len;
	}
	return 0;
}

/* "png" or "jpeg" for a picture of a size this car takes, NULL for anything else */
static const char *home_kind(const unsigned char *d, size_t n)
{
	if (n > HOME_MAX) return NULL;
	for (int i = home_first(); i < 2; i++) {
		if (png_is(d, n, HOME_SIZES[i][0], HOME_SIZES[i][1])) return "png";
		if (jpeg_is(d, n, HOME_SIZES[i][0], HOME_SIZES[i][1])) return "jpeg";
	}
	return NULL;
}

/* what is free in the flash state, bytes; -1 without one: then all of this is gone with the power */
static long long state_free(void)
{
	char path[512];
	struct statvfs v;
	snprintf(path, sizeof path, "%s%s/.p2000-state", g_prefix, STATE);
	if (access(path, F_OK) || statvfs(path, &v)) return -1;
	return (long long)v.f_bavail * (long long)v.f_frsize;
}

void home_pictures_get(struct sb *b)
{
	unsigned char *buf = malloc(HOME_MAX + 1);
	sb_puts(b, "{\"sizes\":[");
	for (int i = home_first(); i < 2; i++) sb_printf(b, "[%u,%u]%s", HOME_SIZES[i][0], HOME_SIZES[i][1], i < 1 ? "," : "");
	sb_printf(b, "],\"max_bytes\":%d,\"kept\":%s", HOME_MAX, state_free() >= 0 ? "true" : "false");
	for (int i = 0; i < 2; i++) {
		char path[512];
		home_path(path, sizeof path, i);
		long n = buf ? small_file(path, (char *)buf, HOME_MAX + 1) : -1;
		const char *kind = n > 0 ? home_kind(buf, n) : NULL;
		sb_printf(b, ",\"%s\":", HOME[i]);
		if (!kind) { sb_puts(b, "null"); continue; }
		sb_printf(b, "{\"type\":\"%s\",\"image\":\"", kind);
		b64_put(b, buf, n);
		sb_puts(b, "\"}");
	}
	sb_puts(b, "}");
	free(buf);
}

int home_picture_set(const char *body, size_t len, char *err, size_t errcap)
{
	const char *end = body + len, *ve, *v = json_member(body, end, "which", &ve);
	char which[8] = "", path[512];
	int i = 0, rc = 500;
	if (!v || json_str(v, ve, which, sizeof which)) which[0] = 0;
	while (i < 2 && strcmp(which, HOME[i])) i++;
	if (i == 2 || !(v = json_member(body, end, "image", &ve))) {
		snprintf(err, errcap, "expected {\"which\":\"summer\"|\"winter\",\"image\":base64 or null}");
		return 400;
	}
	home_path(path, sizeof path, i);
	if (ve - v == 4 && !memcmp(v, "null", 4)) {
		if (!remove_file(path)) return 200;
		snprintf(err, errcap, "cannot remove the picture");
		return 500;
	}
	size_t cap = HOME_MAX / 3 * 4 + 8;
	char *text = malloc(cap);
	unsigned char *pic = malloc(HOME_MAX + 1);
	long n;
	long long room;
	if (!text || !pic) { snprintf(err, errcap, "out of memory"); goto out; }
	if (json_str(v, ve, text, cap) || (n = b64_decode(text, pic, HOME_MAX)) < 0 || !home_kind(pic, n)) {
		const uint32_t *size = HOME_SIZES[home_first()];
		snprintf(err, errcap, "the picture must be a base64 PNG or JPEG of %u x %u pixels, at most %d bytes", size[0], size[1], HOME_MAX);
		rc = 400;
		goto out;
	}
	/* p2000-state copies it there beside the old one; the phones' pairings need room too */
	room = state_free();
	if (room >= 0 && room < n + STATE_SPARE) {
		snprintf(err, errcap, "not enough room on the unit: %lld KB free, %ld KB needed", room / 1024, (n + STATE_SPARE + 1023) / 1024);
		rc = 507;
		goto out;
	}
	if (write_atomic(path, pic, n)) snprintf(err, errcap, "cannot write the picture");
	else rc = 200;
out:
	free(text);
	free(pic);
	return rc;
}

/* ---- the car's name for the phones -------------------------------------------- */

/* the saved make and model, "" for one that is missing or that the scripts would not take */
static void car_name_saved(char make[NAME_MAX_CHARS + 1], char model[NAME_MAX_CHARS + 1])
{
	char path[512], text[129];
	path_of(path, sizeof path, NAME_FILE);
	make[0] = model[0] = 0;
	if (small_file(path, text, sizeof text) < 0) return;
	for (char *l = text, *next; l && *l; l = next) {
		if ((next = strchr(l, '\n'))) *next++ = 0;
		char *to = !strncmp(l, "make=", 5) ? make : !strncmp(l, "model=", 6) ? model : NULL;
		if (to && name_ok(strchr(l, '=') + 1, NAME_MAX_CHARS)) strcpy(to, strchr(l, '=') + 1);
	}
}

void car_name_get(struct sb *b)
{
	char make[NAME_MAX_CHARS + 1], model[NAME_MAX_CHARS + 1];
	car_name_saved(make, model);
	sb_puts(b, "{\"make\":");
	if (make[0]) sb_jstr(b, make); else sb_puts(b, "null");
	sb_puts(b, ",\"model\":");
	if (model[0]) sb_jstr(b, model); else sb_puts(b, "null");
	sb_printf(b, ",\"default_name\":\"OpenP2000\",\"max\":%d,\"applies\":\"next start\"}", NAME_MAX_CHARS);
}

int car_name_set(const char *body, size_t len, char *err, size_t errcap)
{
	const char *end = body + len, *keys[2] = { "make", "model" };
	char val[2][NAME_MAX_CHARS + 2], path[512], text[80];
	for (int i = 0; i < 2; i++) {
		const char *ve, *v = json_member(body, end, keys[i], &ve);
		if (!v || json_str(v, ve, val[i], sizeof val[i]) || (val[i][0] && !name_ok(val[i], NAME_MAX_CHARS))) {
			snprintf(err, errcap, "expected make and model, each up to %d of A-Z a-z 0-9 space . , : ' & + ( ) / ! ? _ - (no space at an end), or \"\"", NAME_MAX_CHARS);
			return 400;
		}
	}
	path_of(path, sizeof path, NAME_FILE);
	int n = 0;
	for (int i = 0; i < 2; i++)
		if (val[i][0]) n += snprintf(text + n, sizeof text - n, "%s=%s\n", keys[i], val[i]);
	if (n ? write_atomic(path, text, n) : remove_file(path)) { snprintf(err, errcap, "cannot write the setting"); return 500; }
	return 200;
}
