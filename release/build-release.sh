#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
# release/build-release.sh - build an OpenP2000 release from this repository, offline from any
# unit, with nothing but Docker (with armhf emulation), git, curl, make, python3 and the public
# internet:
#
#   sh release/build-release.sh
#
# It builds the commit checked out (HEAD; uncommitted changes are NOT built) in a fresh clone
# under release/work/, and writes release/out/ (both ignored by Git):
#
#   zImage                  the NAND install kernel with the MCU port gated (zImage-install-nand-mcutx)
#   rootfs.img              the NAND root (UBI image for mtd6)
#   update                  exactly "kernel\r\nfilesystem\r\n" (the U-Boot updater's tokens)
#   openp2000-<v>-src.tar.gz       git archive of this repository at the built commit
#   openp2000-livi-<v>-src.tar.gz  the patched LIVI tree the UI and CarPlay binaries were built from
#                                  (upstream f-io/LIVI + patches-proposed/openp2000-*.patch, git am)
#   packages.txt, packages-source.txt  the Debian packages in the root (binary and source versions)
#   BUILDINFO               version, commits, every pinned input, image ids, output hashes
#   SHA256SUMS              of all of the above
#
# Version: VERSION, plus "-<stage>" when release/STAGE is not empty (0.3.0-alpha). It goes to
# the LIVI build (About page) and into the root's /etc/p2000-root-nand.
#
# Every build image comes from a committed Dockerfile with a pinned base and pinned packages
# (kernel-boot/k419/Dockerfile, docker_build/Dockerfile.rootfs-tools, docker_build/Dockerfile.livi-base,
# ssh/Dockerfile.toolchain, audio/aec3-spa/Dockerfile and the fork's platform/p2000/Dockerfile).
# They are tagged with the names the build scripts use (p2000-k419:0.3, mrlivi-builder:0.1, ...),
# replacing local images of those names.
#
# Release images always have MCU_READY=1 STATE_FLASH=1 DSP_EQ=1 (confirmed on the car), no
# access point passphrase (each unit makes its own at first start), the root's own GStreamer
# registry (the committed unit-made one when it matches the root, else one made in the build: GST_REGISTRY below), wired CarPlay on (release/check-wired.sh). The gates make-stick.sh runs for install-root run on the result
# (release/check-payload.py) and any failure stops the build.
#
# A quick image for trying UI work, never a release:
#
#   sh release/build-release.sh --dev-ui                 HEAD's patch series
#   sh release/build-release.sh --dev-ui --livi DIR      the LIVI checkout DIR as it is now,
#                                                        uncommitted changes included
#
# writes release/out-dev/ (work in release/work-dev/). Two things differ from a release build: the
# compiler output of the last --dev-ui run is kept, so only what changed is compiled, and the LIVI
# binaries are added to the first Debian root (release/add-bins.sh) instead of installing Debian a
# second time. All checks and gates run. The version ends in "-dev" (About page, root image), and
# BUILDINFO's second line starts with "DEV BUILD"; CI refuses to build or publish one.
#
# Environment (all optional):
#   CAR=cic  the car, a directory of kernel-boot/k612/cars (its README). One build makes one car's image.
#   ASSETS=DIR  your own start picture, Home pictures, icons and font instead of OpenP2000's
#        (release/own-pictures.py; docs/BUILDING.md, "Your own pictures"). Only for your own unit:
#        BUILDINFO says "OWN PICTURES", and CI refuses to build or pack such an image.
#   RELEASE_WORK, RELEASE_OUT, RELEASE_CACHE  directories (default release/work, release/out, and
#        .local/release-cache in the main checkout, which all worktrees of a clone share; CI sets
#        release/cache). RELEASE_CACHE_KEEP=<n>: entries kept per output (default 4, oldest use
#        goes first). The cache keeps downloads (archives, the Rust toolchain and crates,
#        the LIVI upstream commit) and finished build outputs, each under a key of everything that
#        goes into it and reused while that key is the same and the files still have the hashes
#        recorded when they were stored:
#          kernel-out  the kernels and their modules, a directory per car. Key: every file under kernel-boot/k612 and
#                      kernel-boot/k419 but the research notes, the UI patches and Markdown
#                      (release/cache-keys.sh; the kernel is built from a copy that holds only the
#                      files in the key). The BASE and VERIFIED checks run on a reused kernel too.
#          root1-out   the first Debian root, which only gives LIVI libraries to link against and
#                      a package list to compare with. Key: rootfs/, the Debian snapshot and base,
#                      and the built files that go into it. The root that ships is always built.
#          ffslim-out  the slim FFmpeg. Key: ffmpeg-slim/build.sh and the root's Debian snapshot.
#          tools-out   Dropbear and the call echo canceller, by the SHA-256 the repository pins.
#        BUILDINFO says which were reused, and from which build. Everything else (LIVI, the
#        shipped roots, the web interface) is built on every run.
#   RELEASE_REUSE=0  reuse nothing that was built before: none of these outputs and no saved build
#        image. Downloads (hash-checked) and Docker's own layer cache
#        are still used. The new outputs replace the cached ones.
#   RELEASE_KERNEL_REUSE=0, RELEASE_ROOT1_REUSE=0, RELEASE_FFSLIM_REUSE=0, RELEASE_TOOLS_REUSE=0,
#        RELEASE_IMAGES_REUSE=0  the same for one of them.
#   RELEASE_WAIT=1  when another build runs, wait for it (default: stop with a message). One build
#        at a time per user: they share image tags, the cache and Docker's memory.
#   RELEASE_IMAGE_CACHE=<dir>  keep `docker save` archives of the build images there, keyed by
#        their Dockerfile, and load them instead of building (CI uses this; off by default).
#   GST_REGISTRY=auto|image|<file>  which GStreamer plugin registry the NAND root carries (default: auto).
#        auto: the unit-made registry committed as kernel-boot/k612/rootfs-nand/gst-registry-unit.dat
#        (its README says how it was made and refreshed) when the build's check proves it matches the
#        root's plugin files, otherwise, with a warning, the registry made in the build; BUILDINFO says
#        which one and its SHA-256. image: always the registry made in the build, without the two
#        device plugins (the unit rescans them at every boot). <file>: a unit-made registry of your
#        own; the build stops if it does not match the root's plugin files. The NAND root carries it
#        and every file in it gets the time the registry records for the plugins, so the unit does
#        not rescan at boot. The NAND root is rebuilt in every run (nothing of it is cached), so the
#        cache key needs no part for it.
# Nothing here touches a unit.
# (The whole script is one { ... } block: the shell reads all of it before it starts, so an edit
# to this file during a build does not change the running build.)
{
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/.." && git rev-parse --show-toplevel)
. "$HERE/cache-keys.sh"	# sha, the keys and the cache of build outputs
COMMIT=$(git -C "$REPO" rev-parse HEAD)
SHORT=$(git -C "$REPO" rev-parse --short=8 HEAD)
DEV= LIVI_DIR=
while [ $# -gt 0 ]; do
	case $1 in
	--dev-ui) DEV=1 ;;
	--livi) [ $# -ge 2 ] && [ -d "$2" ] || { echo "build-release: --livi needs the directory of a LIVI checkout" >&2; exit 2; }
		LIVI_DIR=$(cd "$2" && pwd); shift ;;
	*) echo "usage: sh release/build-release.sh [--dev-ui [--livi DIR]]" >&2; exit 2 ;;
	esac
	shift
done
[ -z "$LIVI_DIR" ] || [ -n "$DEV" ] || { echo "build-release: --livi is only for --dev-ui: a release is built from the committed patch series" >&2; exit 2; }
[ -z "$DEV" ] || [ -z "${GITHUB_ACTIONS:-}" ] || { echo "build-release: --dev-ui does not run on CI: its image is never published" >&2; exit 2; }
[ -z "${ASSETS:-}" ] || [ -z "${GITHUB_ACTIONS:-}" ] || { echo "build-release: ASSETS does not run on CI: its image is never published" >&2; exit 2; }
WORK=${RELEASE_WORK:-$REPO/release/work${DEV:+-dev}}
OUT=${RELEASE_OUT:-$REPO/release/out${DEV:+-dev}}
CACHE=${RELEASE_CACHE:-$(default_cache "$REPO")}
GSTREG=${GST_REGISTRY:-auto}
CAR=${CAR:-cic}
ASSETS=${ASSETS:-}
IMGCACHE=${RELEASE_IMAGE_CACHE:-}
SOURCE_URL=https://github.com/ygoz88/OpenP2000
# The LIVI upstream commit the patch series applies to (patches-proposed/README.md) and the
# Rust toolchain the fork's platform/p2000/build.sh names (rustc commit of that dated beta).
LIVI_URL=https://github.com/f-io/LIVI
LIVI_COMMIT=85a9bd239d69932633ae9004ebf92ff8921cb479
RUST_TOOLCHAIN=beta-2026-10-18
RUSTC_COMMIT=fd8e211ae301c84a86d13cf52a6d3ce08c589e2e
VOLP=openp2000-build	# docker volumes of this build (removed at the start and the end); not the name older versions of this script delete
# a small pinned image to remove files that containers wrote as root (Linux)
CLEANIMG=debian:trixie-20261104-slim@sha256:a72b4433de1cf7d6bae0c4cee74d0547f58601a643b3375f070c51600d63b6b2

# On GitHub Actions a failure is also an annotation (step, message, log tail): annotations
# are public on the run's page, the log needs a login.
gh_error() {	# gh_error MESSAGE [LOGFILE]
	[ -n "${GITHUB_ACTIONS:-}" ] || return 0
	{ printf '%s\n' "$1"; [ -z "${2:-}" ] || tail -n 30 "$2"; } |
		sed 's/%/%25/g' | awk 'BEGIN{ORS="%0A"} {gsub(/\r/,"%0D"); print}' |
		{ read -r m || true; printf '::error title=build-release step %s::%s\n' "${STEP:-?}" "$m"; }
}
die() { echo "build-release: $*" >&2; gh_error "$*"; exit 1; }
size() { wc -c < "$1" | tr -d ' '; }
now() { date +%s; }
T0=$(now)
STEP=none STEP_T=$T0
step() {
	t=$(now)
	[ "$STEP" = none ] || printf '%-14s %5d s\n' "$STEP" $((t - STEP_T)) >> "$WORK/times.txt"
	STEP=$1 STEP_T=$t
	echo "== $(date -u +%H:%M:%S) $1${2:+: $2}"
}
# run LOG CMD...: the command's output goes to logs/LOG.log; on failure its tail is shown
run() {
	l=$WORK/logs/$1.log; shift
	"$@" > "$l" 2>&1 || { tail -n 40 "$l" >&2; gh_error "failed: ${l##*/}" "$l"; echo "build-release: failed (full log: $l)" >&2; exit 1; }
}
fetch() {	# fetch URL FILE SHA256 (into the cache, once)
	if [ ! -f "$2" ] || [ "$(sha "$2")" != "$3" ]; then
		curl -fsSL --retry 5 --connect-timeout 30 -o "$2.part" "$1" || die "download of $1 failed"
		mv "$2.part" "$2"
	fi
	[ "$(sha "$2")" = "$3" ] || die "$2: SHA-256 $(sha "$2"), pinned $3"
}
img_id() { docker images --no-trunc -q "$1" | head -n 1; }
pin() {	# pin FILE VAR: the default of VAR=... or VAR=${ANY:-...} in FILE
	sed -n -e "s/^$2=\${[A-Za-z0-9_]*:-\([^}]*\)}.*/\1/p" -e "s/^$2=\([^\$ 	#][^ 	#]*\).*/\1/p" "$1" | head -n 1
}

for c in docker git curl make python3; do command -v "$c" >/dev/null || die "$c is needed"; done
[ -z "$(git -C "$REPO" status --porcelain --untracked-files=no)" ] ||
	echo "build-release: NOTE: the checkout has uncommitted changes; they are NOT in this build (it builds $SHORT)" >&2
case $GSTREG in
auto | image) ;;
none) die "GST_REGISTRY=none is not a release setting (release images have a registry)" ;;
*) [ -s "$GSTREG" ] || die "GST_REGISTRY $GSTREG is missing or empty"
	GSTREG=$(cd "$(dirname "$GSTREG")" && pwd)/$(basename "$GSTREG") ;;
esac
if [ -n "$ASSETS" ]; then
	[ -d "$ASSETS" ] || die "ASSETS: no directory $ASSETS"
	ASSETS=$(cd "$ASSETS" && pwd)
fi
VERSION=$(git -C "$REPO" show "$COMMIT:VERSION" | tr -d ' \r\n')
STAGE=$(git -C "$REPO" show "$COMMIT:release/STAGE" 2>/dev/null | tr -d ' \r\n' || true)
printf '%s' "$VERSION" | grep -qx '[0-9]*\.[0-9]*\.[0-9]*' || die "VERSION is not X.Y.Z: $VERSION"
printf '%s' "$STAGE" | grep -qx '[a-z0-9.]*' || die "release/STAGE is not [a-z0-9.]*: $STAGE"
FULL=$VERSION${STAGE:+-$STAGE}${DEV:+-dev}
git -C "$REPO" cat-file -e "$COMMIT:kernel-boot/k612/cars/$CAR/car.conf" 2>/dev/null || die "CAR=$CAR: no kernel-boot/k612/cars/$CAR/car.conf in $SHORT"
EPOCH=$(git -C "$REPO" log -1 --format=%ct "$COMMIT")
DATE=$(git -C "$REPO" log -1 --format=%cs "$COMMIT")

build_lock "${RELEASE_LOCK:-/tmp/openp2000-build-$(id -u).lock}" "$REPO" || exit 1
echo "OpenP2000 $FULL $([ -n "$DEV" ] && echo "DEV build (not a release)" || echo "release build") for $CAR of $COMMIT ($DATE)"
# A fresh start: work and output directories, this build's volumes. Containers write as root;
# on Linux a plain rm may not remove their files, so a container finishes the job.
for d in "$WORK" "$OUT"; do
	[ -e "$d" ] || continue
	rm -rf "$d" 2>/dev/null || docker run --rm -v "$(dirname "$d")":/p "$CLEANIMG" rm -rf "/p/$(basename "$d")"
	[ ! -e "$d" ] || die "cannot remove $d"
done
mkdir -p "$WORK/logs" "$OUT" "$CACHE/dl" "$CACHE/livi-build/cargo" "$CACHE/livi-build/rustup"
CACHE=$(cd "$CACHE" && pwd)
NOTE="$([ -n "$DEV" ] && echo "dev" || echo "release") build of $SHORT ($FULL)"	# built-by of what this build stores
: > "$WORK/times.txt"
cleanup_volumes() { for v in k419-src k612-src k612-install-scratch; do docker volume rm -f "$VOLP-$v" >/dev/null 2>&1 || true; done; }
cleanup_volumes
trap 'cleanup_volumes' EXIT
export K419_SRC_VOLUME=$VOLP-k419-src K612_SRC_VOLUME=$VOLP-k612-src K612_INSTALL_SCRATCH=$VOLP-k612-install-scratch

# ---------------------------------------------------------------------------- sources
step sources "clone $SHORT, LIVI $LIVI_COMMIT + patches"
S=$WORK/src
git clone -q --no-checkout "$REPO" "$S"
git -C "$S" -c advice.detachedHead=false checkout -q "$COMMIT"
K=$S/kernel-boot/k612
B=$S/kernel-boot/build/k612
# LIVI upstream at the pinned commit (one commit, kept in the cache), then the fork's patches,
# applied with a fixed committer so that the fork commit is the same on every build.
DEVSRC=$CACHE/dev-ui/src
if [ -z "$LIVI_DIR" ]; then
LC=$CACHE/livi-upstream.git
[ -d "$LC" ] || git init -q --bare "$LC"
git -C "$LC" cat-file -e "$LIVI_COMMIT^{commit}" 2>/dev/null ||
	run livi-fetch git -C "$LC" fetch -q --depth 1 "$LIVI_URL" "$LIVI_COMMIT"
L=$WORK/livi
git init -q "$L"
git -C "$L" fetch -q --depth 1 "$LC" "$LIVI_COMMIT"
git -C "$L" -c advice.detachedHead=false checkout -q FETCH_HEAD
run livi-am env GIT_COMMITTER_NAME="OpenP2000 release build" GIT_COMMITTER_EMAIL="release@openp2000.invalid" \
	git -C "$L" -c user.name="OpenP2000 release build" -c user.email="release@openp2000.invalid" \
	am --committer-date-is-author-date --keep-cr "$K"/research/patches-proposed/openp2000-0*.patch
FORK=$(git -C "$L" rev-parse HEAD)
npatch=$(ls "$K"/research/patches-proposed/openp2000-0*.patch | wc -l | tr -d ' ')
[ "$(git -C "$L" rev-list --count "$LIVI_COMMIT..HEAD")" = "$npatch" ] || die "git am did not apply all $npatch patches"
else
	npatch=0
	git init -q "$DEVSRC"
	FORK=$(snapshot_checkout "$LIVI_DIR" "$DEVSRC") || die "cannot read the LIVI checkout"
	LIVI_HEAD=$(git -C "$LIVI_DIR" rev-parse HEAD) LIVI_DIRTY=$(git -C "$LIVI_DIR" status --porcelain | wc -l | tr -d ' ')
	echo "   LIVI: a local checkout at $LIVI_HEAD with $LIVI_DIRTY uncommitted files, snapshot $FORK"
fi
if [ -n "$DEV" ]; then
	# Compiled from a checkout that stays: Git writes only the files that changed, and Cargo goes by
	# their times.
	git init -q "$DEVSRC"
	[ -n "$LIVI_DIR" ] || git -C "$DEVSRC" fetch -q --update-shallow "$L" HEAD
	git -C "$DEVSRC" -c advice.detachedHead=false checkout -q -f --detach "$FORK"
	git -C "$DEVSRC" clean -ffdxq
	L=$DEVSRC
fi
# The owner's own pictures, in directories Git ignores: they are in no source archive.
OWNSPLASH=
if [ -n "$ASSETS" ]; then
	python3 -I "$S/release/own-pictures.py" "$ASSETS" "$CAR" "$S" "$L" > "$WORK/own-pictures.txt" || die "the pictures in ASSETS"
	[ -z "$(git -C "$S" status --porcelain; git -C "$L" status --porcelain)" ] || die "Git does not ignore the own pictures"
	[ ! -f "$K/branding/local/splash.oms" ] || OWNSPLASH=kernel-boot/k612/branding/local/splash.oms
	echo "   own pictures: $(wc -l < "$WORK/own-pictures.txt" | tr -d ' ') files"
fi
# Downloads the build scripts would otherwise make themselves, into the cache (hash-checked).
DB=$S/ssh/build/sources
mkdir -p "$DB" "$CACHE/ssh" "$CACHE/aec" "$CACHE/ffslim"
fetch https://matt.ucc.asn.au/dropbear/releases/dropbear-2026.94.tar.bz2 "$CACHE/ssh/dropbear-2026.94.tar.bz2" \
	"$(pin "$S/ssh/build-dropbear.sh" dropbear_sha)"
fetch https://deb.debian.org/debian/pool/main/m/musl/musl_1.2.6.orig.tar.gz "$CACHE/ssh/musl-1.2.6.tar.gz" \
	"$(pin "$S/ssh/build-dropbear.sh" musl_sha)"
cp "$CACHE/ssh/dropbear-2026.94.tar.bz2" "$CACHE/ssh/musl-1.2.6.tar.gz" "$DB/"
python3 -I - "$S/audio/aec3-spa/source.json" > "$WORK/aec-sources.txt" <<'PY'
import json, sys
for p in json.load(open(sys.argv[1])).values():
    print(p["url"], p["archive"], p["sha256"])
PY
while read -r url file sum; do fetch "$url" "$CACHE/aec/$file" "$sum"; done < "$WORK/aec-sources.txt"
FFS=$K/rootfs/ffmpeg-slim/build.sh
fetch "https://ffmpeg.org/releases/ffmpeg-$(pin "$FFS" FFMPEG_VER).tar.xz" "$CACHE/ffslim/ffmpeg-$(pin "$FFS" FFMPEG_VER).tar.xz" "$(pin "$FFS" FFMPEG_SHA)"
fetch "https://gstreamer.freedesktop.org/src/gst-libav/gst-libav-$(pin "$FFS" GSTLIBAV_VER).tar.xz" \
	"$CACHE/ffslim/gst-libav-$(pin "$FFS" GSTLIBAV_VER).tar.xz" "$(pin "$FFS" GSTLIBAV_SHA)"
mkdir -p "$B"

# ---------------------------------------------------------------------------- images
step images "build images from the committed Dockerfiles"
: > "$WORK/images.txt"
# build_image TAG DOCKERFILE CONTEXT [PARENT_TAG]
build_image() {
	tag=$1 file=$2 ctx=$3 parent=${4:-}
	rel=${file#"$WORK"/}; rel=${rel#src/}	# repository path, or livi/... for the fork's
	name=$(echo "$tag" | tr ':/' '--')
	key=$( { cat "$file"; [ -z "$parent" ] || grep "^$parent " "$WORK/images.txt" | cut -d' ' -f3; } | sha_in | cut -c1-16)
	arc=
	[ -z "$IMGCACHE" ] || { mkdir -p "$IMGCACHE"; arc=$IMGCACHE/$name-$key.tar.gz; }
	if [ -n "$arc" ] && [ -f "$arc" ] && reuse_on IMAGES; then
		echo "   $tag: loading $(basename "$arc")"
		run "image-$name" sh -c 'gzip -dc "$1" | docker load' sh "$arc"
	else
		echo "   $tag: building $rel"
		run "image-$name" docker build --progress=plain -t "$tag" -f "$file" "$ctx"
		[ -z "$arc" ] || run "image-$name-save" sh -c 'docker save "$1" | gzip -1 > "$2.part" && mv "$2.part" "$2"' sh "$tag" "$arc"
	fi
	id=$(img_id "$tag"); [ -n "$id" ] || die "no image $tag after the build"
	docker tag "$id" "$tag"	# (Docker Desktop: a re-tag by ID makes `docker image inspect` find it)
	echo "$tag $id key=$key $rel" >> "$WORK/images.txt"
	[ -z "$arc" ] || echo "$(basename "$arc")" >> "$WORK/image-cache-used.txt"
}
build_image p2000-k419:0.3 "$S/kernel-boot/k419/Dockerfile" "$S/kernel-boot/k419"
build_image p2000-rootfs-tools:0.1 "$S/docker_build/Dockerfile.rootfs-tools" "$S/docker_build"
build_image p2000-dropbear-musl:1.2.6 "$S/ssh/Dockerfile.toolchain" "$S/ssh"
build_image p2000-aec3-spa-builder:0.1 "$S/audio/aec3-spa/Dockerfile" "$S/audio/aec3-spa"
build_image opennbt-ui-verify:local "$S/docker_build/Dockerfile.livi-base" "$S/docker_build"
build_image mrlivi-builder:0.1 "$L/platform/p2000/Dockerfile" "$L/platform/p2000" opennbt-ui-verify:local
# images of earlier keys are not needed any more
if [ -n "$IMGCACHE" ]; then
	for f in "$IMGCACHE"/*.tar.gz; do [ -e "$f" ] || continue; grep -qx "$(basename "$f")" "$WORK/image-cache-used.txt" || rm -f "$f"; done
fi
sed 's/^/   /' "$WORK/images.txt"

# ---------------------------------------------------------------------------- kernel
step kernel "Linux $(pin "$K/build.sh" VERSION) (spike, install, NAND install)"
KV=$(pin "$K/build.sh" VERSION)
BASE=$(tr -d ' \r\n' < "$K/cars/$CAR/BASE")
KSET="CAR=$CAR MCU_TX=1 NAND=1"
PLATFORM=$(docker image inspect -f '{{.Os}}/{{.Architecture}}' p2000-k419:0.3)
check_spike() {	# check_spike DIR
	grep -qx VERIFIED "$1/verify.txt" || die "kernel-boot/k612/build.sh: verify.txt is not VERIFIED (logs/kernel-spike.log)"
	SPIKE=$(sha "$1/zImage-spike")
	[ "$SPIKE" = "$BASE" ] || die "zImage-spike is $SPIKE, cars/$CAR/BASE pins $BASE: the kernel did not build bit for bit as pinned (a changed kernel source needs a deliberate BASE update)"
}
# an own start picture is not in the commit, so its hash goes into the key
KKEY=$(kernel_key "$S" "$COMMIT" "$KSET${OWNSPLASH:+ splash=$(sha "$S/$OWNSPLASH")}" "$PLATFORM") || die "no key for the kernel"
KREUSED=
if reuse_on KERNEL && cache_ok "$CACHE/kernel-out/$CAR/$KKEY" $KERNEL_FILES; then
	KREUSED=$(cat "$CACHE/kernel-out/$CAR/$KKEY/built-by" 2>/dev/null || echo "an earlier build")
	echo "   reused from the cache (key $KKEY, built by $KREUSED)"
else
	# Built from a copy that holds only the files in the key: a file the build reads and the key
	# does not cover is missing here, and the build stops or is not VERIFIED.
	KS=$WORK/kernel-src
	kernel_tree "$S" "$COMMIT" "$S" "$KS" || die "cannot copy the kernel's files"
	[ -z "$OWNSPLASH" ] || { mkdir -p "$KS/${OWNSPLASH%/*}" && cp "$S/$OWNSPLASH" "$KS/$OWNSPLASH"; } || die "cannot copy the start picture"
	KB=$KS/kernel-boot/build/k612
	mkdir -p "$KB/dl"
	cp "$CACHE/dl/"* "$KB/dl/" 2>/dev/null || true
	docker volume create "$K419_SRC_VOLUME" >/dev/null
	docker volume create "$K612_SRC_VOLUME" >/dev/null
	run k419-src docker run --rm -v "$K419_SRC_VOLUME":/src -v "$KS/kernel-boot/k419":/k419:ro \
		-e REPO="$(pin "$S/kernel-boot/k419/build.sh" REPO)" -e COMMIT="$(pin "$S/kernel-boot/k419/build.sh" COMMIT)" -e FETCH_ONLY=1 \
		p2000-k419:0.3 sh /k419/inner.sh
	[ ! -f "$CACHE/linux-$KV.tar.xz" ] || docker run --rm -v "$K612_SRC_VOLUME":/src -v "$CACHE":/c:ro p2000-k419:0.3 cp "/c/linux-$KV.tar.xz" /src/
	run kernel-spike env CAR="$CAR" sh "$KS/kernel-boot/k612/build.sh"
	check_spike "$KB"
	# written by this shell, not by the container: on Linux the container's file would be root's, and
	# the touch below would fail
	[ -f "$CACHE/linux-$KV.tar.xz" ] || { docker run --rm -v "$K612_SRC_VOLUME":/src:ro p2000-k419:0.3 cat "/src/linux-$KV.tar.xz" > "$CACHE/linux.part" && mv "$CACHE/linux.part" "$CACHE/linux-$KV.tar.xz"; } || die "cannot store linux-$KV.tar.xz in $CACHE"
	touch "$CACHE/linux-$KV.tar.xz"; prune "$CACHE_KEEP" "$CACHE"/linux-*.tar.xz
	cp "$KB/dl/"* "$CACHE/dl/"
	run kernel-install env $KSET sh "$KS/kernel-boot/k612/install/build.sh"
	grep -qx VERIFIED "$KB/install/verify.txt" && grep -qx VERIFIED "$KB/install/nand/verify.txt" || die "install kernels not VERIFIED"
	cache_store "$CACHE/kernel-out/$CAR" "$KKEY" "$KB" "$NOTE" $KERNEL_FILES || die "cannot store the kernel in $CACHE/kernel-out/$CAR"
fi
# New or reused, the later steps get the same files from the same place, and the checks run on them.
cache_load "$CACHE/kernel-out/$CAR/$KKEY" "$B" $KERNEL_FILES || die "cannot copy the kernel from $CACHE/kernel-out/$CAR/$KKEY"
check_spike "$B"
grep -qx VERIFIED "$B/install/verify.txt" && grep -qx VERIFIED "$B/install/nand/verify.txt" || die "install kernels not VERIFIED"
echo "   zImage-spike $SPIKE = the one pinned in cars/$CAR/BASE, VERIFIED"
KERNEL=$B/install/nand/zImage-install-nand-mcutx
KID=$(cat "$B/install/nand/p2000-kernel-id")
echo "   zImage-install-nand-mcutx $(size "$KERNEL") bytes $(sha "$KERNEL"), kernel id $KID"

# ---------------------------------------------------------------------------- tools for the root
step dropbear "Dropbear 2026.94 + owner patch (static ARM, musl)"
# Dropbear and the echo canceller are pinned by hash in the repository: a cached file with that hash
# IS the pinned file. tool_load PIN FILE; tool_store PIN FILE
tool_load() { reuse_on TOOLS && [ -f "$CACHE/tools-out/$1" ] && [ "$(sha "$CACHE/tools-out/$1")" = "$1" ] && mkdir -p "$(dirname "$2")" && cp -p "$CACHE/tools-out/$1" "$2" && touch "$CACHE/tools-out/$1"; }
tool_store() {
	[ "$(sha "$2")" = "$1" ] || return 0	# not the pinned file: the step that checks the pin stops the build
	mkdir -p "$CACHE/tools-out" && cp -p "$2" "$CACHE/tools-out/tmp.$$" && mv "$CACHE/tools-out/tmp.$$" "$CACHE/tools-out/$1" && prune $((2 * CACHE_KEEP)) "$CACHE/tools-out"/*
}
DROPBEAR=$S/ssh/owner/build/dropbear
DROPBEAR_PIN=$(pin "$K/rootfs-nand/build.sh" DROPBEAR_SHA256)
if tool_load "$DROPBEAR_PIN" "$DROPBEAR"; then echo "   from the cache (pinned SHA-256)"; else
	run dropbear env DROPBEAR_IMAGE_READY=1 sh "$S/ssh/build-dropbear.sh"
	run dropbear-owner env DROPBEAR_TOOLCHAIN_ID=any sh "$S/ssh/owner/build.sh"
	tool_store "$DROPBEAR_PIN" "$DROPBEAR"
fi
echo "   dropbear (owner) $(sha "$DROPBEAR")"
step webui "web interface and test signal (static ARM, musl)"
run webui sh "$K/webui/build-armv7.sh"
step aec "call echo canceller SPA plugin"
AEC=$S/audio/aec3-spa/build/libspa-aec-p2000.so
AEC_PIN=$(pin "$K/rootfs/build.sh" AEC_PLUGIN_SHA256)
if tool_load "$AEC_PIN" "$AEC"; then echo "   from the cache (pinned SHA-256)"; else
	run aec env AEC3_ARCHIVES="$CACHE/aec" AEC3_SPA_IMAGE_READY=1 sh "$S/audio/aec3-spa/build.sh"
	tool_store "$AEC_PIN" "$AEC"
fi
[ "$(sha "$AEC")" = "$AEC_PIN" ] || die "libspa-aec-p2000.so is $(sha "$AEC"), rootfs/build.sh pins $AEC_PIN"
echo "   libspa-aec-p2000.so $(sha "$AEC") = pinned"
step ffmpeg-slim "FFmpeg AAC decoders + gst-libav (armhf, under emulation)"
# Reused from the cache when its inputs are the same: ffmpeg-slim/build.sh (versions, source
# hashes, flags, base image), the Debian snapshot it takes from rootfs/build.sh, and the two
# variables it reads.
FFKEY=$( { cat "$FFS"; pin "$K/rootfs/build.sh" DEBIAN_SNAPSHOT; echo "ROOTFS_BASE=${ROOTFS_BASE:-} AUDIO_DECODERS=${AUDIO_DECODERS:-}"; } | sha_in | cut -c1-16)
FFC=$CACHE/ffslim-out/$FFKEY
FFO=$B/ffmpeg-slim
FFREUSED=
if reuse_on FFSLIM && cache_ok "$FFC" $FFSLIM_FILES; then
	FFREUSED=$(cat "$FFC/built-by" 2>/dev/null || echo "an earlier build")
	echo "   reused from the cache (key $FFKEY, built by $FFREUSED)"
else
	run ffmpeg-slim env FFSLIM_DL="$CACHE/ffslim" sh "$FFS"
	cache_store "$CACHE/ffslim-out" "$FFKEY" "$FFO" "$NOTE" $FFSLIM_FILES || die "cannot store the slim FFmpeg in $CACHE/ffslim-out"
fi
cache_load "$FFC" "$FFO" $FFSLIM_FILES || die "cannot copy the slim FFmpeg from $FFC"
[ -f "$FFO/ffmpeg-slim.tar" ] || die "no ffmpeg-slim.tar"

# ---------------------------------------------------------------------------- Debian root, LIVI, root again
ROOTENV="AAC_FFMPEG=1 SOURCE_DATE_EPOCH=$EPOCH"
step root-pass1 "Debian root without the LIVI binaries (the libraries they link against)"
# Not shipped, so it gets a fixed time (the packages' snapshot, 2026-11-24 22:00 UTC) instead of the
# commit's: with the commit's no two commits could share it.
R1ENV="AAC_FFMPEG=1 SOURCE_DATE_EPOCH=1795557600"
R1KEY=$(root1_key "$S" "$COMMIT" "$R1ENV" "$PLATFORM" "$AEC" "$FFO/ffmpeg-slim.tar" \
	"$K/webui/build/armv7/openp2000-webui" "$K/webui/build/armv7/openp2000-testsignal") || die "no key for the first root"
R1REUSED=
if reuse_on ROOT1 && cache_ok "$CACHE/root1-out/$R1KEY" $ROOT1_FILES; then
	R1REUSED=$(cat "$CACHE/root1-out/$R1KEY/built-by" 2>/dev/null || echo "an earlier build")
	echo "   reused from the cache (key $R1KEY, built by $R1REUSED)"
else
	run root-pass1 env $R1ENV OPENP2000_BINS="$WORK/no-bins" sh "$K/rootfs/build.sh"
	cache_store "$CACHE/root1-out" "$R1KEY" "$B/rootfs" "$NOTE" $ROOT1_FILES || die "cannot store the first root in $CACHE/root1-out"
	rm -f "$B/rootfs/p2000-root.sqsh" "$B/rootfs/packages.txt"
fi
cache_load "$CACHE/root1-out/$R1KEY" "$WORK/root-pass1" $ROOT1_FILES || die "cannot copy the first root from $CACHE/root1-out/$R1KEY"

step livi "LIVI fork $FORK: populate toolchain and crates (online), then ui and app (offline)"
LB=$CACHE/livi-build
if [ -z "$DEV" ]; then
	for d in target artifacts stickroot sysroot; do
		rm -rf "${LB:?}/$d" 2>/dev/null || docker run --rm -v "$LB":/b "$CLEANIMG" rm -rf "/b/$d"
	done
else
	# A build directory of its own, kept between --dev-ui runs (a release build never sees it), with
	# its own copy of the crates and the toolchain (on APFS a clone that takes no space).
	DEVB=$CACHE/dev-ui/build
	mkdir -p "$DEVB"
	for d in cargo rustup; do
		[ -d "$DEVB/$d" ] || { rm -rf "$DEVB/tmp.$d"; cp -Rc "$LB/$d" "$DEVB/tmp.$d" 2>/dev/null || { rm -rf "$DEVB/tmp.$d"; cp -R "$LB/$d" "$DEVB/tmp.$d"; }; mv "$DEVB/tmp.$d" "$DEVB/$d"; }
	done
	LB=$DEVB
	[ "${RELEASE_REUSE:-1}" != 0 ] || rm -rf "$LB/target"
fi
POPKEY="$RUST_TOOLCHAIN $RUSTC_COMMIT $(sha "$L/native/Cargo.lock")"
if [ -n "$DEV" ] && [ "$(cat "$LB/populated" 2>/dev/null)" = "$POPKEY" ]; then echo "   toolchain and crates: as in the last --dev-ui build"; else
rm -f "$LB/populated"
run livi-populate docker run --rm -v "$L":/src -v "$LB/cargo":/cargo -v "$LB/rustup":/rustup \
	-e CARGO_HOME=/cargo -e RUSTUP_HOME=/rustup -e TC="$RUST_TOOLCHAIN" -e RC="$RUSTC_COMMIT" -w /src mrlivi-builder:0.1 sh -ec '
	# rustup itself: the sha256-checked 1.29.2 of the image, never a self-update
	rustup --version 2>/dev/null | grep -q "^rustup 1\.29\.2 " || rustup-init -y --profile minimal --default-toolchain none --no-modify-path
	rustup set auto-self-update disable
	rustup --version 2>/dev/null | grep "^rustup "
	rustup toolchain install "$TC" --profile minimal -c clippy,rustfmt -t armv7-unknown-linux-gnueabihf,armv7-unknown-linux-musleabihf
	rustc +"$TC" -vV
	rustc +"$TC" -vV | grep -qx "commit-hash: $RC" || { echo "rustc $TC is not commit $RC" >&2; exit 1; }
	cargo +"$TC" fetch --locked --manifest-path native/Cargo.toml'
grep 'release:\|commit-hash' "$WORK/logs/livi-populate.log" | sed 's/^/   /'
echo "$POPKEY" > "$LB/populated"
fi
# The fork build mounts $repo/firmware/extracted/... (vendor firmware, only for its `video`
# mode, never used here): point it at an empty directory outside the repository.
STUB=$WORK/p2000-repo-stub
LIVISHORT=$SHORT; [ -z "$LIVI_DIR" ] || LIVISHORT=$(printf %.8s "$FORK")
mkdir -p "$STUB/firmware/extracted/rootfs/1659688843/rootfs"
export OPENP2000_SOURCE="$L" OPENP2000_P2000_REPO="$STUB" OPENP2000_BUILD="$LB" OPENP2000_VERSION="$FULL" \
	OPENP2000_BUILD_SHA="$LIVISHORT" OPENP2000_BUILD_DATE="$DATE" OPENP2000_SOURCE_URL="$SOURCE_URL"
run livi-ui sh "$L/platform/p2000/build.sh" ui
run livi-app env OPENP2000_STICK_ROOT="$WORK/root-pass1/p2000-root.sqsh" sh "$L/platform/p2000/build.sh" app
LA=$WORK/livi-artifacts
mkdir -p "$LA/openp2000-app"
for b in livi-core livi-helperd livi-gst-host openp2000-keys; do cp "$LB/artifacts/openp2000-app/$b" "$LA/openp2000-app/"; done
# the core's url-video feature (OpenSSL), read from the binary itself: the fork's platform/p2000/build.sh decides it
# (OPENP2000_CORE_URL_VIDEO, default off for the P2000); nothing in this script sets it
if strings "$LA/openp2000-app/livi-core" | grep -q '^libssl\.so'; then
	CORE_URL_VIDEO="on (livi-core links libssl and libcrypto)"
else
	CORE_URL_VIDEO="off (livi-core links no libssl or libcrypto)"
fi
echo "   core url-video: $CORE_URL_VIDEO"
cp "$LB/artifacts/openp2000-ui-armv7" "$LA/openp2000-ui-armv7"
strings "$LA/openp2000-ui-armv7" | grep -qx "$FULL" || strings "$LA/openp2000-ui-armv7" | grep -q "$FULL" || die "the UI binary does not hold the version $FULL"
[ ! -f "$LB/sysroot/STUBS" ] || echo "   (app sysroot: $(cat "$LB/sysroot/STUBS"))"

if [ -z "$DEV" ]; then
	step root-pass2 "Debian root with the LIVI binaries"
	run root-pass2 env $ROOTENV OPENP2000_BINS="$LA/openp2000-app" sh "$K/rootfs/build.sh"
else
	step dev-root "the first Debian root plus the LIVI binaries (no second Debian install)"
	mkdir -p "$B/rootfs"
	run dev-root sh "$S/release/add-bins.sh" "$WORK/root-pass1/p2000-root.sqsh" "$LA" "$EPOCH" "$B/rootfs"
	cp "$WORK/root-pass1/packages.txt" "$WORK/root-pass1/packages-source.txt" "$WORK/root-pass1/debian-snapshot.txt" "$B/rootfs/"
fi
ROOT=$B/rootfs/p2000-root.sqsh
cmp -s "$B/rootfs/packages.txt" "$WORK/root-pass1/packages.txt" || die "the two root builds installed different packages"
echo "   stick root $(size "$ROOT") bytes $(sha "$ROOT")"

# ---------------------------------------------------------------------------- NAND root
step nand-root "NAND root (trim, modules, carry files, MCU_READY=1 STATE_FLASH=1 DSP_EQ=1, check-inside)"
NO=$WORK/rootfs-nand
run nand-root env -u AP_PASSPHRASE_FILE -u OTA_PUBKEY -u OTA_VERSION -u STOCK_ZIP -u SETTINGS -u UPDATE_REMOVED \
	CAR="$CAR" OUT="$NO" SRC_SQSH="$ROOT" SRC_SHA256="$(sha "$ROOT")" \
	KMOD_SQSH="$B/install/p2000-modules.sqsh" KMOD_TAR="$B/install/nand/p2000-kmod-nand.tar" \
	DROPBEAR="$DROPBEAR" CARRY_FILES=1 AP_PASSPHRASE_FILE=none GST_REGISTRY="$GSTREG" \
	MCU_READY=1 STATE_FLASH=1 DSP_EQ=1 CHECK_INSIDE=1 OPENP2000_BINS="$LA/openp2000-app" \
	OPENP2000_VERSION="$FULL" OPENP2000_BUILD_SHA="$COMMIT" sh "$K/rootfs-nand/build.sh"
# check-inside compared the image's LIVI binaries with this build's (OPENP2000_BINS above)
[ "$(grep -c 'equals the local build' "$NO/check-inside.txt")" = 4 ] || die "check-inside did not find this build's 4 LIVI binaries in the NAND root"
grep -q '^ap_passphrase=none$' "$NO/build-info.txt" 2>/dev/null || grep -q 'passphrase: none in the image' "$NO/build-info.txt" ||
	die "the NAND root build did not record 'no passphrase'"
# wired CarPlay is on in the shipped launcher, and no carplay.env can turn it off (check-wired.sh)
docker run --rm -v "$NO":/n:ro -v "$S/release":/r:ro p2000-k419:0.3 sh /r/check-wired.sh /n/p2000-root-nand.sqsh \
	> "$WORK/p2000-root-nand.txt" || die "wired CarPlay is not on in the NAND root (release/check-wired.sh, message above)"
grep -qx "version=$FULL" "$WORK/p2000-root-nand.txt" || die "/etc/p2000-root-nand does not record version=$FULL"

# ---------------------------------------------------------------------------- payload, gates
step gates "make-stick.sh install-root gates"
cp "$KERNEL" "$OUT/zImage"
cp "$NO/rootfs.img" "$OUT/rootfs.img"
printf 'kernel\r\nfilesystem\r\n' > "$OUT/update"
python3 -I "$S/release/check-payload.py" "$OUT/zImage" "$OUT/rootfs.img" "$OUT/update" > "$WORK/gates.txt" 2>&1 ||
	{ cat "$WORK/gates.txt" >&2; die "a make-stick.sh install-root gate failed"; }
sed 's/^/   /' "$WORK/gates.txt"
grep -qx "kernel-id $KID" "$WORK/gates.txt" || die "the payload's kernel id is not the NAND kernel's $KID"
PEBS=$(( $(size "$OUT/rootfs.img") / 131072 ))

# ---------------------------------------------------------------------------- sources, records
step assemble "source archives, BUILDINFO, SHA256SUMS"
git -C "$REPO" archive --format=tar.gz --prefix="openp2000-$FULL/" -o "$OUT/openp2000-$FULL-src.tar.gz" "$COMMIT"
git -C "$L" archive --format=tar.gz --prefix="openp2000-livi-$FULL/" -o "$OUT/openp2000-livi-$FULL-src.tar.gz" HEAD
cp "$B/rootfs/packages.txt" "$OUT/packages.txt"
cp "$B/rootfs/packages-source.txt" "$OUT/packages-source.txt"
from_cache() { if [ -n "$1" ]; then echo "reused from the cache, built by $1"; else echo "built in this run"; fi; }
fw() { echo "$(sha "$B/dl/$1")  $1"; }
{
	echo "OpenP2000 $FULL"
	if [ -n "$DEV" ]; then
		echo "DEV BUILD, NOT A RELEASE: made with --dev-ui for trying UI work. Do not publish or pass on."
		echo "Its root is the first Debian root plus the LIVI binaries (release/add-bins.sh); the LIVI binaries"
		echo "were compiled on top of an earlier dev build's compiler output."
		[ -z "$LIVI_DIR" ] || echo "UI SOURCE: a local LIVI checkout, not this repository's patch series: commit $LIVI_HEAD plus $LIVI_DIRTY uncommitted files."
	fi
	[ -z "$ASSETS" ] || echo "OWN PICTURES, NOT A RELEASE: made with ASSETS for one owner's unit. Do not publish or pass on."
	echo "Built, not confirmed on the car: this exact image has not been run on a unit unless the release notes say so."
	echo
	echo "version             $FULL (VERSION $VERSION, release/STAGE ${STAGE:-empty})"
	echo "commit              $COMMIT ($SOURCE_URL)"
	echo "car                 $CAR (kernel-boot/k612/cars/$CAR)"
	[ -z "$ASSETS" ] || echo "own pictures        $(tr '\n' ' ' < "$WORK/own-pictures.txt")"
	echo "commit date         $(git -C "$REPO" log -1 --format=%cI "$COMMIT") (SOURCE_DATE_EPOCH $EPOCH)"
	echo "built by            release/build-release.sh"
	echo "image flags         MCU_READY=1 STATE_FLASH=1 DSP_EQ=1; no access point passphrase (made on each unit);"
	echo "                    GStreamer registry (GST_REGISTRY=$GSTREG): $(sed -n 's/^gst registry  *//p' "$NO/build-info.txt" | head -n 1)"
	echo "                    wired CarPlay on (LIVI_CP_WIRED=1, release/check-wired.sh)"
	echo "                    core url-video: $CORE_URL_VIDEO"
	echo
	echo "[LIVI]"
	echo "upstream            $LIVI_URL $LIVI_COMMIT"
	if [ -n "$LIVI_DIR" ]; then
	echo "fork commit         $FORK (snapshot of a local checkout at $LIVI_HEAD with $LIVI_DIRTY uncommitted files;"
	echo "                    the source is in openp2000-livi-$FULL-src.tar.gz)"
	else
	echo "fork commit         $FORK (git am of $npatch patches kernel-boot/k612/research/patches-proposed/openp2000-0*.patch,"
	echo "                    committer 'OpenP2000 release build', committer date = author date)"
	for p in "$K"/research/patches-proposed/openp2000-0*.patch; do echo "  $(sha "$p")  $(basename "$p")"; done
	fi
	echo "rust toolchain      $RUST_TOOLCHAIN, rustc commit $RUSTC_COMMIT; rustup 1.29.2 (sha256 in docker_build/Dockerfile.livi-base);"
	echo "                    crates: the fork's native/Cargo.lock ($(sha "$L/native/Cargo.lock"))"
	echo "About page          OPENP2000_VERSION=$FULL OPENP2000_BUILD_SHA=$LIVISHORT OPENP2000_BUILD_DATE=$DATE"
	echo "                    OPENP2000_SOURCE_URL=$SOURCE_URL"
	echo
	echo "[pinned inputs]"
	echo "linux               linux-$KV.tar.xz sha256 $(pin "$K/build.sh" SHA256)"
	echo "linux-arkmicro      $(pin "$S/kernel-boot/k419/build.sh" REPO) $(pin "$S/kernel-boot/k419/build.sh" COMMIT)"
	echo "linux-firmware      tag 20261019, wireless-regdb 2026.09.03:"
	for f in rtw8821c_fw-20261019.bin rtl8761b_fw-20261019.bin rtl8761b_config-20261019.bin wireless-regdb-2026.09.03.tar.xz; do echo "  $(fw "$f")"; done
	echo "dropbear, musl      $(pin "$S/ssh/build-dropbear.sh" dropbear_sha)  dropbear-2026.94.tar.bz2"
	echo "                    $(pin "$S/ssh/build-dropbear.sh" musl_sha)  musl-1.2.6.tar.gz"
	echo "echo canceller      (audio/aec3-spa/source.json):"
	awk '{print "  " $3 "  " $2}' "$WORK/aec-sources.txt"
	echo "ffmpeg-slim         $(pin "$FFS" FFMPEG_SHA)  ffmpeg-$(pin "$FFS" FFMPEG_VER).tar.xz"
	echo "                    $(pin "$FFS" GSTLIBAV_SHA)  gst-libav-$(pin "$FFS" GSTLIBAV_VER).tar.xz"
	echo "debian root         base $(pin "$K/rootfs/build.sh" BASE)"
	echo "                    snapshot.debian.org $(cat "$B/rootfs/debian-snapshot.txt") (packages.txt, packages-source.txt)"
	echo "base images and Debian snapshots of the build images:"
	for f in kernel-boot/k419/Dockerfile docker_build/Dockerfile.rootfs-tools docker_build/Dockerfile.livi-base ssh/Dockerfile.toolchain audio/aec3-spa/Dockerfile; do
		echo "  $f: $(sed -n 's/^FROM //p' "$S/$f" | head -n 1)$(sed -n 's/^ARG DEBIAN_SNAPSHOT=/, snapshot /p' "$S/$f")"
	done
	echo "  (fork) platform/p2000/Dockerfile: $(sed -n 's/^FROM //p' "$L/platform/p2000/Dockerfile"), its packages from that image's snapshot"
	echo
	echo "[build images]"
	cat "$WORK/images.txt"
	echo
	echo "[outputs]"
	echo "zImage              $(size "$OUT/zImage") bytes, sha256 $(sha "$OUT/zImage") (zImage-install-nand-mcutx)"
	echo "                    kernel id $KID; limit 4063232, $((4063232 - $(size "$OUT/zImage"))) to spare"
	echo "kernel build        $(from_cache "$KREUSED") (key $KKEY)"
	echo "zImage-spike        $SPIKE (= kernel-boot/k612/cars/$CAR/BASE)"
	echo "rootfs.img          $(size "$OUT/rootfs.img") bytes = $PEBS of 688 PEBs, sha256 $(sha "$OUT/rootfs.img")"
	echo "p2000-root-nand.sqsh $(size "$NO/p2000-root-nand.sqsh") bytes, sha256 $(sha "$NO/p2000-root-nand.sqsh")"
	echo "stick root          $(size "$ROOT") bytes, sha256 $(sha "$ROOT") (the NAND root's source)"
	echo "kernel modules      p2000-kmod-nand.tar $(sha "$B/install/nand/p2000-kmod-nand.tar"), p2000-modules.sqsh $(sha "$B/install/p2000-modules.sqsh") (install kernel id $(cat "$B/install/p2000-kernel-id" 2>/dev/null || echo ?))"
	echo "dropbear            $(sha "$DROPBEAR") (ssh/owner/build.sh)"
	echo "web interface       $(sha "$K/webui/build/armv7/openp2000-webui") openp2000-webui, $(sha "$K/webui/build/armv7/openp2000-testsignal") openp2000-testsignal"
	echo "echo canceller      $(sha "$AEC") libspa-aec-p2000.so"
	echo "ffmpeg-slim         $(sha "$B/ffmpeg-slim/ffmpeg-slim.tar") ffmpeg-slim.tar${FFREUSED:+ (reused from the cache, key $FFKEY: built by $FFREUSED)}"
	echo "first Debian root   $(from_cache "$R1REUSED") (key $R1KEY; only linked against, not shipped)"
	echo "LIVI binaries       (/opt/openp2000)"
	sed 's/^/  /' "$B/rootfs/openp2000-binaries.sha256"
	echo
	echo "[gates]"
	cat "$WORK/gates.txt"
	echo "verify.txt          spike, install and NAND install kernels: VERIFIED"
	echo "nand root checks    $(grep -c '^ok' "$NO/check-ubi.txt") check-ubi.py ok; check-inside: $(grep '^FAILED CHECKS' "$NO/check-inside.txt")"
} > "$OUT/BUILDINFO"
(cd "$OUT" && for f in zImage rootfs.img update BUILDINFO packages.txt packages-source.txt \
	"openp2000-$FULL-src.tar.gz" "openp2000-livi-$FULL-src.tar.gz"; do echo "$(sha "$f")  $f"; done) > "$WORK/SHA256SUMS"
mv "$WORK/SHA256SUMS" "$OUT/SHA256SUMS"
step done
printf '%-14s %5d s\n' total $(( $(now) - T0 )) >> "$WORK/times.txt"
echo
cat "$OUT/SHA256SUMS"
echo
cat "$WORK/times.txt"
[ -z "$DEV" ] || echo "DEV BUILD, NOT A RELEASE"
[ -z "$ASSETS" ] || echo "OWN PICTURES, NOT A RELEASE: do not publish or pass on"
echo "OpenP2000 $FULL: $OUT ($PEBS of 688 PEBs; built, not confirmed on the car)"
exit 0
}
