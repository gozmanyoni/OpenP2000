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

# reuse_on NAME: may this output (KERNEL, ROOT1, FFSLIM, IMAGES) come from the cache?
# RELEASE_REUSE=0 turns all of them off, RELEASE_<NAME>_REUSE=0 one.
reuse_on() {
	[ "${RELEASE_REUSE:-1}" != 0 ] || return 1
	eval "[ \"\${RELEASE_$1_REUSE:-1}\" != 0 ]"
}

# tree_list REPO COMMIT PATH...: "mode blob <hash><TAB>path" of every committed file under the paths
tree_list() { tl=$1; tc=$2; shift 2; git -C "$tl" -c core.quotePath=off ls-tree -r --full-tree "$tc" -- "$@"; }

# kernel_inputs REPO COMMIT: every repository file the kernel build gets to see. The containers mount
# kernel-boot/k612 and k419 whole, and the build's own checks (verify.sh) read far more than kernel
# sources: root scripts, the web interface's sources, one UI patch. So all of both directories, except
#  - kernel-boot/k612/research/: notes, tools and the UI patch series. One file of it is read:
#    install/nand-test.sh (run by install/verify.sh) compares paths with openp2000-0011-*.patch.
#  - Markdown files: no script reads one.
# The Linux version and hash (k612/build.sh), the firmware hashes (k612/inner.sh), the SDK repository
# and commit (k419/build.sh) and the toolchain (k419/Dockerfile) are in these files.
# A directory outside both that install/extra-modules.txt ever names has to be added here.
kernel_inputs() {
	tree_list "$1" "$2" kernel-boot/k612 kernel-boot/k419 | awk -F '\t' '
		$2 ~ /^kernel-boot\/k612\/research\/patches-proposed\/openp2000-0011-[^\/]*\.patch$/ { print; next }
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
ROOT1_FILES="p2000-root.sqsh packages.txt"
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

# cache_ok DIR FILE...: DIR is a complete entry of exactly these files, all with their recorded hash
cache_ok() {
	cd_=$1; shift
	[ -f "$cd_/SHA256SUMS" ] || return 1
	[ "$(wc -l < "$cd_/SHA256SUMS" | tr -d ' ')" = $# ] || return 1
	for f in "$@"; do
		[ -f "$cd_/$f" ] && grep -qxF "$(sha "$cd_/$f")  $f" "$cd_/SHA256SUMS" ||
			{ echo "   $cd_/$f is missing or damaged: not reused" >&2; return 1; }
	done
}
# cache_store ROOT KEY FROM NOTE FILE...: ROOT/KEY becomes the only entry in ROOT (older ones go)
cache_store() {
	cr=$1 ck=$2 cf=$3 cn=$4; shift 4
	rm -rf "$cr"; mkdir -p "$cr/part"
	for f in "$@"; do
		mkdir -p "$cr/part/$(dirname "$f")" && cp "$cf/$f" "$cr/part/$f" || return 1
		echo "$(sha "$cr/part/$f")  $f" >> "$cr/part/SHA256SUMS"
	done
	echo "$cn" > "$cr/part/built-by"
	mv "$cr/part" "$cr/$ck"	# last: an entry that was cut short has no key
}
# cache_load DIR TO FILE...
cache_load() {
	cl=$1 ct=$2; shift 2
	for f in "$@"; do mkdir -p "$ct/$(dirname "$f")" && cp "$cl/$f" "$ct/$f" || return 1; done
}
