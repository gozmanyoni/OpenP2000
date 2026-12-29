#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
# release/build-cache-test.sh - offline test of the cache of build outputs (release/cache-keys.sh):
# what changes the keys of the kernel and of the first Debian root and what does not, that a damaged
# entry is not reused, that the switches turn reuse off, and that the kernel's file list covers what
# its build scripts name. Works on a copy of HEAD in a temporary repository. No Docker, no network.
set -eu
R=$(cd "$(dirname "$0")/.." && pwd)
. "$R/release/cache-keys.sh"
unset RELEASE_REUSE RELEASE_TOOLS_REUSE RELEASE_WAIT RELEASE_CACHE RELEASE_CACHE_KEEP GITHUB_ACTIONS RELEASE_KERNEL_REUSE RELEASE_ROOT1_REUSE RELEASE_FFSLIM_REUSE RELEASE_IMAGES_REUSE $ROOT1_VARS 2>/dev/null || true
T=$(mktemp -d "${TMPDIR:-/tmp}/build-cache.XXXXXX"); trap 'rm -rf "$T"' EXIT
fail=0
ok() { echo "ok   $1"; }
bad() { echo "FAIL $1"; fail=1; }
is() { n=$1; shift; if "$@" 2>/dev/null; then ok "$n"; else bad "$n"; fi; }
no() { n=$1; shift; if "$@" 2>/dev/null; then bad "$n"; else ok "$n"; fi; }

G=$T/repo
mkdir "$G" && git -C "$R" archive HEAD | tar -C "$G" -xf -
g() { git -C "$G" -c user.name=t -c user.email=t@example.invalid -c commit.gpgsign=false -c core.hooksPath=/dev/null "$@"; }
g init -q; g add -A -f; g commit -q -m base
FIRST=$(g rev-parse HEAD)
echo plugin > "$T/plugin.so"; echo web > "$T/webui"
kk() { kernel_key "$G" HEAD "${1:-MCU_TX=1 NAND=1}" "${2:-linux/arm64}"; }
rk() { root1_key "$G" HEAD "${1:-AAC_FFMPEG=1}" linux/arm64 "$T/plugin.so" "$T/webui"; }
K0=$(kk) R0=$(rk)
is "the kernel key is the same when asked twice" [ "$K0" = "$(kk)" ]
is "the first root's key is the same when asked twice" [ "$R0" = "$(rk)" ]
# changed WHAT kernel|- root1|- FILE: after a change to FILE exactly the named keys differ
changed() {
	[ -f "$G/$4" ] || { bad "$1: no file $4"; return; }
	echo "# changed" >> "$G/$4"; g commit -q -a -m "$1"
	if [ "$(kk)" = "$K0" ]; then a=-; else a=kernel; fi
	if [ "$(rk)" = "$R0" ]; then b=-; else b=root1; fi
	if [ "$a $b" = "$2 $3" ]; then ok "$1: new key for: $2 $3"; else bad "$1: new key for: $a $b, expected $2 $3"; fi
	g reset -q --hard "$FIRST"
}
X=kernel-boot/k612
one() { (cd "$G" && ls $1 | head -n 1); }
changed "a kernel patch" kernel - "$(one "$X/patches/0016-*.patch")"
changed "a 4.19 display driver patch" kernel - "$(one "kernel-boot/k419/patches/0002-*.patch")"
changed "the toolchain Dockerfile" kernel root1 kernel-boot/k419/Dockerfile
changed "the SDK commit's script" kernel - kernel-boot/k419/build.sh
changed "the Linux version's script" kernel - $X/build.sh
changed "the firmware hashes' script" kernel - $X/inner.sh
changed "the kernel configuration" kernel - $X/install/config.fragment
changed "the NAND configuration" kernel - $X/install/nand.fragment
changed "a script packed into the initramfs from install/" kernel - $X/install/wifi-watch.sh
changed "a script packed into the initramfs from rootfs/outer/" kernel root1 $X/rootfs/outer/carplay-config.sh
changed "the OTA tool in the initramfs" kernel - $X/ota/p2000-ota.c
changed "a check the kernel build runs" kernel - $X/install/nand-test.sh
changed "the UI patch install/nand-test.sh reads" kernel - "$(one "$X/research/patches-proposed/openp2000-0011-*.patch")"
changed "a file of the root" kernel root1 $X/rootfs/files/usr/local/sbin/openp2000-services
changed "the call helper" - root1 audio/aec3-spa/call-aec/openp2000-call-aec
changed "a licence notice in the root" - root1 SOURCE.md
changed "a UI patch" - - "$(one "$X/research/patches-proposed/openp2000-0005-*.patch")"
changed "the last UI patch" - - "$(cd "$G" && ls $X/research/patches-proposed/openp2000-0*.patch | tail -n 1)"
changed "a research note" - - "$(one "$X/research/*.md")"
changed "a kernel README" - - $X/README.md
changed "a document" - - docs/BUILDING.md
changed "the changelog" - - CHANGELOG.md
changed "the version" - - VERSION
cp "$G/$(one "$X/research/patches-proposed/openp2000-0005-*.patch")" "$G/$X/research/patches-proposed/openp2000-0999-new.patch"
g add -f -A; g commit -q -m "new UI patch"
is "a new UI patch changes neither key" [ "$(kk) $(rk)" = "$K0 $R0" ]; g reset -q --hard "$FIRST"
echo x > "$G/$X/new-file"; g add -f -A; g commit -q -m new
no "a new file beside the kernel scripts changes the kernel key" [ "$(kk)" = "$K0" ]; g reset -q --hard "$FIRST"
no "other MCU_TX/NAND settings change the kernel key" [ "$(kk "MCU_TX=0 NAND=1")" = "$K0" ]
no "another build host architecture changes the kernel key" [ "$(kk "" linux/amd64)" = "$K0" ]
no "a failed file list gives no key" kernel_key "$G" nosuchcommit x y
echo plugin2 > "$T/plugin.so"
no "another built plugin changes the first root's key" [ "$(rk)" = "$R0" ]; echo plugin > "$T/plugin.so"
no "another Debian snapshot in the environment changes the first root's key" [ "$(DEBIAN_SNAPSHOT=none; rk)" = "$R0" ]
no "a missing built file gives no key" root1_key "$G" HEAD x linux/arm64 "$T/nothing"

# the copy the kernel is built from holds the listed files and nothing else
kernel_tree "$G" HEAD "$G" "$T/tree"
is "the kernel's source copy holds exactly the files in the key" \
	[ "$(cd "$T/tree" && find . -type f | sed 's/^\.\///' | LC_ALL=C sort)" = "$(kernel_inputs "$G" HEAD | cut -f2 | LC_ALL=C sort)" ]
is "with the same contents" sh -c "cd '$T/tree' && find . -type f | while read -r f; do cmp -s \"\$f\" '$G'/\"\$f\" || exit 1; done"
# UI patches named by a script the kernel build runs (a new one belongs in kernel_inputs)
miss=
for p in $(cd "$T/tree/$X" && grep -hoE 'patches-proposed/openp2000-[0-9*]+[^" ]*\.patch' install/*.sh initramfs/* verify.sh inner.sh | sort -u); do
	(cd "$T/tree/$X/research" && ls $p >/dev/null 2>&1) || miss="$miss $p"
done
is "every UI patch the kernel's scripts name is in the key${miss:+ (missing:$miss)}" [ -z "$miss" ]
miss=
for d in $(sed -e 's/#.*//' "$G/$X/install/extra-modules.txt"); do [ -d "$T/tree/$d" ] || miss="$miss $d"; done
is "every directory in install/extra-modules.txt is in the key${miss:+ (missing:$miss)}" [ -z "$miss" ]

# entries
mkdir -p "$T/from/sub"; echo one > "$T/from/a"; echo two > "$T/from/sub/b"
C=$T/cache/kernel-out
cache_store "$C" key1 "$T/from" "build 1" a sub/b
is "a stored entry is reusable" cache_ok "$C/key1" a sub/b
is "it says which build made it" [ "$(cat "$C/key1/built-by")" = "build 1" ]
cache_load "$C/key1" "$T/to" a sub/b
is "a loaded entry equals what was stored" sh -c "cmp '$T/from/a' '$T/to/a' && cmp '$T/from/sub/b' '$T/to/sub/b'"
no "another key is not reusable" cache_ok "$C/key2" a sub/b
no "an entry with fewer files than wanted is not reused" cache_ok "$C/key1" a sub/b c
printf 'onf\n' > "$C/key1/a"
no "a corrupted file is not reused" cache_ok "$C/key1" a sub/b
cp "$T/from/a" "$C/key1/a"; rm "$C/key1/sub/b"
no "a missing file is not reused" cache_ok "$C/key1" a sub/b
cache_store "$C" key2 "$T/from" "build 2" a sub/b
is "entries of several keys stay side by side" [ "$(ls "$C" | tr '\n' ' ')" = "key1 key2 " ]
mkdir "$C/tmp.999"; touch -t 202001010000 "$C/key1"
(CACHE_KEEP=1; cache_store "$C" key2 "$T/from" "build 2" a sub/b)
is "over the limit the one not used for longest goes, and leftovers of a broken build" [ "$(ls "$C")" = key2 ]
cache_store "$C" key4 "$T/from" "build 4" a sub/b; touch -t 202001010000 "$C/key2"; touch -t 202101010000 "$C/key4"
cache_ok "$C/key2" a sub/b
(CACHE_KEEP=2; cache_store "$C" key5 "$T/from" "build 5" a sub/b)
is "using an entry keeps it" [ "$(ls "$C" | tr '\n' ' ')" = "key2 key5 " ]
rm "$C/key2/SHA256SUMS"
no "an entry without recorded hashes is not reused" cache_ok "$C/key2" a sub/b
no "storing fails when an output is missing" cache_store "$C" key3 "$T/from" "build 3" a nothing
no "and leaves no entry" cache_ok "$C/key3" a

# switches
is "reuse is on by default" reuse_on KERNEL
no "RELEASE_KERNEL_REUSE=0 turns the kernel's off" sh -c ". '$R/release/cache-keys.sh'; RELEASE_KERNEL_REUSE=0 reuse_on KERNEL"
is "and only the kernel's" sh -c ". '$R/release/cache-keys.sh'; RELEASE_KERNEL_REUSE=0; reuse_on ROOT1"
for w in KERNEL ROOT1 FFSLIM TOOLS IMAGES; do
	no "RELEASE_REUSE=0 turns $w off" sh -c ". '$R/release/cache-keys.sh'; RELEASE_REUSE=0; reuse_on $w"
	is "build-release.sh asks before it reuses $w" grep -q "reuse_on $w\( \|\$\|;\)" "$R/release/build-release.sh"
done
B=$R/release/build-release.sh
is "the BASE and VERIFIED checks follow the copy from the cache" sh -c "sed -n '/^cache_load .*kernel-out/,/^KERNEL=/p' '$B' | grep -q '^check_spike' && sed -n '/^cache_load .*kernel-out/,/^KERNEL=/p' '$B' | grep -q 'nand/verify.txt.* die'"

# one cache for all worktrees
g worktree add -q --detach "$T/wt with space" HEAD
real=$(cd "$G" && pwd -P); mkdir -p "$G/.local"
is "a clone's cache is in its .local/" [ "$(cd "$(dirname "$(default_cache "$G")")" && pwd -P)/release-cache" = "$real/.local/release-cache" ]
is "its worktrees use the same one" [ "$(cd "$(dirname "$(default_cache "$T/wt with space")")/.." && pwd -P)" = "$real" ]
is "git ignores it" sh -c "cd '$G' && git check-ignore -q .local/release-cache/x"

# one build at a time
L=$T/lock
hold() { sh -c '. "$1/release/cache-keys.sh"; build_lock "$2" first-checkout || exit 1; echo held > "$2.held"; while [ -f "$2.held" ]; do sleep 0.1; done' sh "$R" "$L" & }
take() { sh -c '. "$1/release/cache-keys.sh"; build_lock "$2" second-checkout' sh "$R" "$L"; }
hold; while [ ! -f "$L.held" ]; do sleep 0.1; done
out=$(take 2>&1) && rc=0 || rc=$?
is "a second build stops" [ "$rc" != 0 ]
is "and names the first one's checkout" sh -c "printf '%s' '$out' | grep -q 'first-checkout'"
(sleep 1; rm "$L.held") &
is "RELEASE_WAIT=1 waits for it" env RELEASE_WAIT=1 sh -c '. "$1/release/cache-keys.sh"; build_lock "$2" second-checkout' sh "$R" "$L"
wait
is "the lock is free again when the build has ended" take
hold; h=$!; while [ ! -f "$L.held" ]; do sleep 0.1; done
kill -9 $h; wait $h 2>/dev/null || true; rm -f "$L.held"; sleep 0.3
is "also when it was killed" take

# --dev-ui
br() { env RELEASE_WORK="$T/w" RELEASE_OUT="$T/o" RELEASE_CACHE="$T/ca" "$@"; }
no "--dev-ui is refused on CI" br GITHUB_ACTIONS=true sh "$B" --dev-ui
no "--livi without --dev-ui is refused" br sh "$B" --livi "$G"
no "--livi without a directory is refused" br sh "$B" --dev-ui --livi "$T/nothing"
no "an unknown argument is refused" br sh "$B" --fast
is "and none of them started" [ ! -e "$T/w" ]
is "a dev build has its own version and output directory" sh -c "grep -q '^FULL=.*DEV:+-dev}\$' '$B' && grep -q '^OUT=.*DEV:+-dev}}\$' '$B'"
is "CI does not publish a dev build" grep -q "! grep -q '^DEV BUILD' out/BUILDINFO" "$R/.github/workflows/release.yml"
is "no own pictures on CI" sh -c '! GITHUB_ACTIONS=true ASSETS=/tmp sh "$1" 2>/dev/null' sh "$B"
is "BUILDINFO of a build with own pictures says so" grep -q 'echo "OWN PICTURES, NOT A RELEASE: made' "$B"
is "BUILDINFO of a dev build says so" grep -q '^		echo "DEV BUILD, NOT A RELEASE' "$B"
# the snapshot of a checkout with uncommitted work
D=$T/livi; mkdir "$D" "$T/store"; git init -q "$D"; git init -q "$T/store"
d() { git -C "$D" -c user.name=t -c user.email=t@example.invalid -c commit.gpgsign=false -c core.hooksPath=/dev/null "$@"; }
echo ign > "$D/.gitignore"; echo 1 > "$D/one"; echo 2 > "$D/two"; d add -A; d commit -q -m x
s1=$(snapshot_checkout "$D" "$T/store")
is "a snapshot of a clean checkout holds its files" [ "$(git -C "$T/store" rev-parse "$s1^{tree}")" = "$(d rev-parse 'HEAD^{tree}')" ]
is "equal files give the same snapshot" [ "$(snapshot_checkout "$D" "$T/store")" = "$s1" ]
echo changed > "$D/one"; rm "$D/two"; echo new > "$D/three"; echo x > "$D/ign"
st=$(d status --porcelain; cksum < "$D/.git/index")
s2=$(snapshot_checkout "$D" "$T/store")
is "changed, deleted and new files are in it, ignored ones are not" \
	[ "$(git -C "$T/store" ls-tree --name-only "$s2" | tr '\n' ' ')$(git -C "$T/store" show "$s2:one")" = ".gitignore one three changed" ]
is "the checkout itself is not touched" [ "$(d status --porcelain; cksum < "$D/.git/index")" = "$st" ]

# On Linux a file a container writes is root's, and this script (on CI not root) cannot touch it:
# containers only read the cache itself (LIVI's build directories below it are mounted on their own)
no "no container writes into the cache directory" grep -nE '"\$CACHE":/[a-z]+( |$)' "$R/release/build-release.sh"

# CI's cache keys
# (with the scripts as they are here, committed or not)
cp "$R/release/cache-keys.sh" "$R/release/ci-cache-keys.sh" "$R/release/build-release.sh" "$G/release/"
g add -A -f release; g commit -q --allow-empty -m scripts; FIRST=$(g rev-parse HEAD)
ck() { sh "$G/release/ci-cache-keys.sh"; }
c0=$(ck)
is "ci-cache-keys.sh gives three keys" [ "$(printf '%s\n' "$c0" | grep -cE '^(downloads|built|images)=[0-9a-f]{64}$')" = 3 ]
f=$(cd "$G" && grep -LE '^diff --git a/(native/([^ ]*/)?Cargo\.|platform/p2000/Dockerfile)' $X/research/patches-proposed/openp2000-00[1-9]*.patch | grep -v 'openp2000-0011-' | head -n 1)
echo "# changed" >> "$G/$f"; g commit -q -a -m ui
is "a UI patch without crate or Dockerfile changes keeps all of CI's keys" [ "$(ck)" = "$c0" ]; g reset -q --hard "$FIRST"
echo "# changed" >> "$G/$X/inner.sh"; g commit -q -a -m kernel
is "a kernel change makes a new key for the build outputs only" [ "$(ck | grep -c -xF "$c0")" = 2 ]
no "(the outputs' key)" sh -c "sh '$G/release/ci-cache-keys.sh' | grep -qxF '$(printf '%s\n' "$c0" | grep '^built=')'"
[ "$fail" = 0 ] && echo "build-cache-test: all ok" || { echo "build-cache-test: FAILED" >&2; exit 1; }
