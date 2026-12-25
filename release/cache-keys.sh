# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
# release/cache-keys.sh - sourced by build-release.sh, ci-cache-keys.sh and build-cache-test.sh:
# which finished build outputs a release build may take from release/cache, and under which key.
#
# Rule: a key is a hash over EVERYTHING the build of that output can read. An output is reused only
# when its key is the same and every one of its files still has the hash recorded when it was stored.
# When in doubt, a file belongs in the key: a key that is too wide costs a rebuild, one that is too
# narrow ships an old kernel.
#
# The kernel is held to that by construction: build-release.sh builds it in a directory that holds
# only the files kernel_inputs lists (kernel_tree), so a build script that reads a file missing from
# the list fails, or is not VERIFIED, when the kernel is built.

CACHE_FORMAT=1	# raise it to drop every cached kernel and first root (a change of the build commands in build-release.sh)

sha_in() { if command -v sha256sum >/dev/null 2>&1; then sha256sum; else shasum -a 256; fi | cut -c1-64; }
sha() { sha_in < "$1"; }

# default_cache REPO: the cache a build uses when RELEASE_CACHE is not set: one for all worktrees of a
# clone, in the main checkout's .local/ (where the project keeps local state; ignored by Git), so
# that a new worktree starts with what the others built. Entries have exact keys, so branches do
# not disturb each other.
default_cache() {
	dc=$(cd "$1" && cd "$(git rev-parse --git-common-dir)" && pwd) || return 1
	case $dc in */.git) echo "${dc%/.git}/.local/release-cache" ;; *) echo "$1/release/cache" ;; esac
}

# build_lock FILE REPO: one build at a time for this user (kept until this shell and the commands it
# runs are gone, also after a crash). Builds share Docker image tags, the cache's crates and
# compiler output, and Docker's memory. RELEASE_WAIT=1 waits instead of stopping.
build_lock() {
	exec 9>>"$1" || return 1
	python3 -I - "$1" "$$ $2" "${RELEASE_WAIT:-0}" <<'PY'
import fcntl, os, sys, time
path, me, wait = sys.argv[1:4]
try:
    fcntl.flock(9, fcntl.LOCK_EX | fcntl.LOCK_NB)
except OSError:
    who = open(path).read().strip() or "unknown"
    print("build-release: another release build is running (process and checkout: %s)" % who, file=sys.stderr)
    if wait == "0":
        sys.exit("build-release: wait for it, or run again with RELEASE_WAIT=1 to start when it ends (lock %s)" % path)
    print("build-release: waiting for it", file=sys.stderr, flush=True)
    fcntl.flock(9, fcntl.LOCK_EX)
os.ftruncate(9, 0)
os.write(9, (me + time.strftime(", since %H:%M:%S") + "\n").encode())
PY
}

# reuse_on NAME: may this output (KERNEL, ROOT1, FFSLIM, TOOLS, IMAGES) come from the cache?
# RELEASE_REUSE=0 turns all of them off, RELEASE_<NAME>_REUSE=0 one.
reuse_on() {
	[ "${RELEASE_REUSE:-1}" != 0 ] || return 1
	eval "[ \"\${RELEASE_$1_REUSE:-1}\" != 0 ]"
}

# tree_list REPO COMMIT PATH...: "mode blob <hash><TAB>path" of every committed file under the paths
tree_list() { tl=$1; tc=$2; shift 2; git -C "$tl" -c core.quotePath=off ls-tree -r --full-tree "$tc" -- "$@"; }

# kernel_inputs REPO COMMIT: every repository file the kernel build gets to see. The containers mount
# kernel-boot/k612 and k419 whole, and the build's own checks (verify.sh) read far more than kernel
# sources: root scripts, the web interface's sources, three UI patches. So all of both directories, except
#  - kernel-boot/k612/research/: notes, tools and the UI patch series. Three files of it are read:
#    install/nand-test.sh (run by install/verify.sh) compares paths with openp2000-0011-*, 0527-* and
#    0530-*.patch.
#  - Markdown files: no script reads one.
# The Linux version and hash (k612/build.sh), the firmware hashes (k612/inner.sh), the SDK repository
# and commit (k419/build.sh) and the toolchain (k419/Dockerfile) are in these files.
# A directory outside both that install/extra-modules.txt ever names has to be added here.
kernel_inputs() {
	tree_list "$1" "$2" kernel-boot/k612 kernel-boot/k419 | awk -F '\t' '
		$2 ~ /^kernel-boot\/k612\/research\/patches-proposed\/openp2000-(0011|0527|0530)-[^\/]*\.patch$/ { print; next }
		$2 ~ /^kernel-boot\/k612\/research\// { next }
		$2 ~ /\.md$/ { next }
		{ print }'
}
# kernel_key REPO COMMIT SETTINGS PLATFORM: settings as given to install/build.sh ("MCU_TX=1 NAND=1"),
# platform of the toolchain image (os/arch: another host compiler may give other bytes)
kernel_key() {
	ki=$(kernel_inputs "$1" "$2") && [ -n "$ki" ] || return 1
	printf 'kernel %s\n%s\n%s\n%s\n' "$CACHE_FORMAT" "$3" "$4" "$ki" | sha_in | cut -c1-16
}
# kernel_tree REPO COMMIT CHECKOUT DIR: a copy of exactly those files (CHECKOUT is at COMMIT)
kernel_tree() {
	mkdir -p "$4"
	kernel_inputs "$1" "$2" | cut -f2 > "$4/.files"
	tar -C "$3" -cf "$4/.tar" -T "$4/.files" && tar -C "$4" -xf "$4/.tar" && rm -f "$4/.tar" "$4/.files"
}
# What the later steps read of a kernel build (paths below kernel-boot/build/k612).
KERNEL_FILES="zImage-spike verify.txt
install/verify.txt install/p2000-kernel-id install/p2000-modules.sqsh
install/nand/verify.txt install/nand/p2000-kernel-id install/nand/zImage-install-nand-mcutx install/nand/p2000-kmod-nand.tar
dl/rtw8821c_fw-20261019.bin dl/rtl8761b_fw-20261019.bin dl/rtl8761b_config-20261019.bin dl/wireless-regdb-2026.09.03.tar.xz"

# The first Debian root: rootfs/ is mounted whole; the packages come from the snapshot and the base
# image named in rootfs/build.sh; the squashfs is made in the k419 image.
ROOT1_PATHS="kernel-boot/k612/rootfs kernel-boot/k419/Dockerfile audio/aec3-spa/call-aec
THIRD-PARTY-NOTICES.md SOURCE.md LICENSING.md"
# environment rootfs/build.sh reads
ROOT1_VARS="ROOTFS_BASE DEBIAN_SNAPSHOT SQSH_COMP SQSH_BLOCK AEC_CALL AEC_PLUGIN AEC_PLUGIN_SHA256
FFMPEG_SLIM_TAR OPENP2000_WEBUI_BIN OPENP2000_TESTSIGNAL_BIN"
ROOT1_FILES="p2000-root.sqsh packages.txt packages-source.txt debian-snapshot.txt"
FFSLIM_FILES="ffmpeg-slim.tar ffmpeg-slim.tar.sha256 MANIFEST.txt SOURCES.sha256 configure-license.txt ffmpeg-config.h"
# root1_key REPO COMMIT SETTINGS PLATFORM FILE...: FILEs are the built files that go into the root
root1_key() {
	rk=$(tree_list "$1" "$2" $ROOT1_PATHS) && [ -n "$rk" ] || return 1
	rk=$(printf 'root1 %s\n%s\n%s\n%s\n' "$CACHE_FORMAT" "$3" "$4" "$rk"); shift 4
	for f in "$@"; do
		[ -f "$f" ] || { echo "root1_key: no $f" >&2; return 1; }
		rk="$rk
${f##*/} $(sha "$f")"
	done
	for v in $ROOT1_VARS; do
		eval "f=\${$v:-}"
		rk="$rk
$v=$f"
		[ ! -f "$f" ] || rk="$rk $(sha "$f")"
	done
	printf '%s\n' "$rk" | sha_in | cut -c1-16
}

# prune KEEP PATH...: delete all but the KEEP newest of these paths (by time of last use)
prune() {
	pk=$1; shift
	[ $# -gt "$pk" ] || return 0
	ls -dt "$@" | tail -n +$((pk + 1)) | while IFS= read -r f; do rm -rf "$f"; done
}
CACHE_KEEP=${RELEASE_CACHE_KEEP:-4}	# entries kept per output: several branches share the cache (CI keeps 1)

# cache_ok DIR FILE...: DIR is a complete entry of exactly these files, all with their recorded hash
cache_ok() {
	cd_=$1; shift
	[ -f "$cd_/SHA256SUMS" ] || return 1
	[ "$(wc -l < "$cd_/SHA256SUMS" | tr -d ' ')" = $# ] || return 1
	for f in "$@"; do
		[ -f "$cd_/$f" ] && grep -qxF "$(sha "$cd_/$f")  $f" "$cd_/SHA256SUMS" ||
			{ echo "   $cd_/$f is missing or damaged: not reused" >&2; return 1; }
	done
	touch "$cd_"
}
# cache_store ROOT KEY FROM NOTE FILE...: writes ROOT/KEY under a temporary name, renames it when it
# is complete, then deletes the oldest entries of ROOT over CACHE_KEEP
cache_store() {
	cr=$1 ck=$2 cf=$3 cn=$4; shift 4
	rm -rf "$cr"/tmp.*; ct=$cr/tmp.$$
	mkdir -p "$ct" || return 1
	for f in "$@"; do
		mkdir -p "$ct/$(dirname "$f")" && cp "$cf/$f" "$ct/$f" || { rm -rf "$ct"; return 1; }
		echo "$(sha "$ct/$f")  $f" >> "$ct/SHA256SUMS"
	done
	echo "$cn" > "$ct/built-by"
	rm -rf "${cr:?}/$ck"
	mv "$ct" "$cr/$ck" && touch "$cr/$ck" && prune "$CACHE_KEEP" "$cr"/*
}
# cache_load DIR TO FILE...
cache_load() {
	cl=$1 ct=$2; shift 2
	for f in "$@"; do mkdir -p "$ct/$(dirname "$f")" && cp "$cl/$f" "$ct/$f" || return 1; done
}

# snapshot_checkout DIR REPO: the files of the Git checkout DIR as they are now, uncommitted changes
# and new files included (ignored ones not), as a commit in REPO; prints it. DIR is only read. Equal
# files give the same commit.
snapshot_checkout() {
	sd=$(cd "$1" && git rev-parse --show-toplevel) && sg=$(cd "$2" && git rev-parse --absolute-git-dir) || return 1
	rm -f "$sg/snapshot-index"
	(cd "$sd" && git ls-files -z -c -o --exclude-standard) > "$sg/snapshot-files" || return 1
	(cd "$sd" && GIT_DIR=$sg GIT_WORK_TREE=$sd GIT_INDEX_FILE=$sg/snapshot-index git update-index --add --remove -z --stdin < "$sg/snapshot-files") || return 1
	st=$(GIT_DIR=$sg GIT_INDEX_FILE=$sg/snapshot-index git write-tree) || return 1
	GIT_DIR=$sg GIT_AUTHOR_NAME=dev GIT_AUTHOR_EMAIL=dev@openp2000.invalid GIT_COMMITTER_NAME=dev GIT_COMMITTER_EMAIL=dev@openp2000.invalid \
		GIT_AUTHOR_DATE="1700000000 +0000" GIT_COMMITTER_DATE="1700000000 +0000" git commit-tree "$st" -m "snapshot of a LIVI checkout"
}
