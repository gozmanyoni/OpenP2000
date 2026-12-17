#!/bin/sh
# Offline tests of the helper's Bluetooth and Bonjour start (OpenP2000): livi-helper-stack's
# tests built for the P2000 (armv7) and run inside the P2000 root under qemu, which has the
# dbus-daemon that tests/bluez_late.rs needs for its private bus (late bus, late bluetoothd,
# no bluetoothd, a restarted one). Nothing is flashed or sent anywhere; no network.
#   OPENP2000_STICK_ROOT=<p2000-root.sqsh> sh platform/p2000/test-helper-bus.sh
# Exit status: that of the last failing test binary, 0 when all pass.
set -eu
port=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
source=${OPENP2000_SOURCE:-$(CDPATH= cd -- "$port/../.." && pwd)}
repo=${OPENP2000_P2000_REPO:-$(CDPATH= cd -- "$source/../.." && pwd)}
cache=${OPENP2000_BUILD:-$repo/.local/mrlivi-build}
sqsh=${OPENP2000_STICK_ROOT:?set OPENP2000_STICK_ROOT to a p2000-root.sqsh}
tag=p2000-helper-bus-test:$$
trap 'docker rmi -f "$tag" > /dev/null 2>&1 || true' EXIT
docker run --rm --network none -v "$sqsh:/in.sqsh:ro" p2000-k419:0.3 sh -ec \
	'unsquashfs -no-progress -d /tmp/r /in.sqsh > /dev/null 2>&1 || true; test -x /tmp/r/usr/bin/dbus-daemon; tar -C /tmp/r -c .' |
	docker import --platform linux/arm/v7 - "$tag" > /dev/null
list=$(docker run --rm --network none \
	-v "$source:/src" -v "$cache/cargo:/cargo" -v "$cache/rustup:/rustup" -v "$cache/target:/target" \
	-e CARGO_HOME=/cargo -e RUSTUP_HOME=/rustup -e CARGO_TARGET_DIR=/target \
	-e CC_armv7_unknown_linux_gnueabihf=arm-linux-gnueabihf-gcc \
	-e CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER=arm-linux-gnueabihf-gcc \
	-w /src mrlivi-builder:0.1 cargo +beta-2026-10-18 test --offline --manifest-path native/Cargo.toml \
	-p livi-helper-stack --target armv7-unknown-linux-gnueabihf --no-run 2>&1 |
	sed -n 's|.*Executable .*(/target/\(.*\))$|\1|p')
[ -n "$list" ] || { echo "no test binaries built" >&2; exit 1; }
rc=0
for t in $list; do
	echo "== $t"
	docker run --rm --network none --platform linux/arm/v7 -v "$cache/target:/target:ro" \
		--tmpfs /run --tmpfs /tmp "$tag" "/target/$t" || rc=$?
done
exit "$rc"
