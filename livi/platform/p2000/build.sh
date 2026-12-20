#!/bin/sh
# Isolated OpenP2000 builds; never alter a firmware image or the working Rust fork.
set -eu
port=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
source=${OPENP2000_SOURCE:-$(CDPATH= cd -- "$port/../.." && pwd)}
repo=${OPENP2000_P2000_REPO:-$(CDPATH= cd -- "$source/../.." && pwd)}
cache=${OPENP2000_BUILD:-$repo/.local/mrlivi-build}
mode=${1:-ui}
test -f "$source/native/crates/livi-ui/examples/openp2000_simulator.rs"
mkdir -p "$cache/target" "$cache/artifacts"
# Shown in Settings > System > About: the fork commit (with -dirty for uncommitted
# changes) and its date (the commit's, so equal sources give equal binaries).
# Set OPENP2000_BUILD_SHA / OPENP2000_BUILD_DATE to override; empty without git.
build_sha=${OPENP2000_BUILD_SHA:-$(git -C "$source" rev-parse --short=8 HEAD 2>/dev/null || true)}
if [ -z "${OPENP2000_BUILD_SHA:-}" ] && [ -n "$build_sha" ] && [ -n "$(git -C "$source" status --porcelain 2>/dev/null)" ]; then build_sha=$build_sha-dirty; fi
build_date=${OPENP2000_BUILD_DATE:-$(git -C "$source" log -1 --format=%cs 2>/dev/null || true)}
# OpenP2000's own version (LIVI's crate versions stay untouched for rebasing).
openp2000_version=${OPENP2000_VERSION:-0.2.0}
# Source address shown in About. PLACEHOLDER: OpenP2000's own repository does not
# exist yet; change this default (the one place besides the code fallback) then.
openp2000_source_url=${OPENP2000_SOURCE_URL:-https://github.com/gozmanyoni/OpenP2000}
set -- docker run --rm --network none \
    -v "$source:/src" -v "$cache/cargo:/cargo" -v "$cache/rustup:/rustup" \
    -v "$cache/target:/target" -v "$cache/artifacts:/artifacts" \
    -v "$repo:/repo:ro" -v "$port:/port:ro" \
    -v "$repo/firmware/extracted/rootfs/1659688843/rootfs:/vendor-root:ro" \
    -e CARGO_HOME=/cargo -e RUSTUP_HOME=/rustup -e CARGO_TARGET_DIR=/target \
    -e "OPENP2000_VERSION=$openp2000_version" -e "OPENP2000_BUILD_SHA=$build_sha" -e "OPENP2000_BUILD_DATE=$build_date" \
    -e "OPENP2000_SOURCE_URL=$openp2000_source_url" \
    -e SLINT_EMBED_RESOURCES=true -e RUST_FONTCONFIG_DLOPEN=1 -w /src
case "$mode" in
    ui)
        # The code the UI runs up to its first frame is linked first, in the
        # order it runs (ui-link-order.ld, made by `order`): read from the
        # NAND's squashfs in 64 KiB blocks, it then takes about 25 blocks
        # instead of over 100. Only the layout changes; a section the file
        # names that the link does not have is skipped. The link map says
        # whether the file still fits this toolchain and these dependencies.
        "$@" -e CC_armv7_unknown_linux_musleabihf=arm-linux-gnueabihf-gcc \
            -e CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_LINKER=arm-linux-gnueabihf-gcc \
            -e 'CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_RUSTFLAGS=-C target-cpu=cortex-a5 -C link-self-contained=yes -C target-feature=+crt-static' \
            mrlivi-builder:0.1 sh -c 'set -e
                # Cargo does not see the order file: its hash in the map name
                # (an argument) links again when it changes. The map stays
                # beside the build, as an unchanged build is not linked again.
                order=none
                if [ -f /port/ui-link-order.ld ]; then order=$(sha256sum /port/ui-link-order.ld | cut -c1-16); fi
                map=/target/armv7-unknown-linux-musleabihf/embedded/openp2000-ui-order-$order.map
                link="-C link-arg=-Wl,-Map=$map"
                if [ -f /port/ui-link-order.ld ]; then link="$link -C link-arg=-Wl,--section-ordering-file=/port/ui-link-order.ld"; fi
                cargo +beta-2026-10-18 rustc --offline --manifest-path native/Cargo.toml -p livi-ui --example openp2000_simulator --no-default-features --target armv7-unknown-linux-musleabihf --profile embedded -- $link
                if [ -f /port/ui-link-order.ld ] && ! python3 /port/ui_order.py check $map /port/ui-link-order.ld; then
                    echo "WARNING: platform/p2000/ui-link-order.ld no longer fits this build (slower start on the P2000): run build.sh order" >&2
                fi
                cp /target/armv7-unknown-linux-musleabihf/embedded/examples/openp2000_simulator /artifacts/openp2000-ui-armv7
                gcc -static -Os -Wall -Wextra -Werror /port/activate_virtual_fb.c -o /artifacts/openp2000-activate-virtual-fb'
        ;;
    order)
        # Rewrite ui-link-order.ld: link without it, run that binary under
        # qemu-arm as the P2000 starts it (no core yet; first frame, a few
        # knob turns on Home), and list the functions it ran, in that order;
        # then, if `app` was built (core and the stick root's libraries are
        # in the cache), the functions it adds as core's client, after them.
        # Needed after a toolchain or dependency update (`ui` warns then).
        mkdir -p "$cache/stickroot"
        "$@" -v "$cache/stickroot:/stickroot:ro" \
            -e CC_armv7_unknown_linux_musleabihf=arm-linux-gnueabihf-gcc \
            -e CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_LINKER=arm-linux-gnueabihf-gcc \
            -e 'CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_RUSTFLAGS=-C target-cpu=cortex-a5 -C link-self-contained=yes -C target-feature=+crt-static' \
            mrlivi-builder:0.1 sh -c 'set -e
                cargo +beta-2026-10-18 rustc --offline --manifest-path native/Cargo.toml -p livi-ui --example openp2000_simulator --no-default-features --target armv7-unknown-linux-musleabihf --profile embedded -- -C link-arg=-Wl,-Map=/target/armv7-unknown-linux-musleabihf/embedded/openp2000-ui-unordered.map
                ui=/target/armv7-unknown-linux-musleabihf/embedded/examples/openp2000_simulator
                python3 /port/ui_order.py trace $ui /tmp/start.trace
                traces=/tmp/start.trace
                if [ -x /artifacts/openp2000-app/livi-core ] && [ -d /stickroot/usr/lib/arm-linux-gnueabihf ]; then
                    python3 /port/ui_order.py trace $ui /tmp/core.trace /artifacts/openp2000-app/livi-core /stickroot
                    traces="$traces /tmp/core.trace"
                else
                    echo "no livi-core app build in the cache: the order covers the start-up only" >&2
                fi
                python3 /port/ui_order.py order /target/armv7-unknown-linux-musleabihf/embedded/openp2000-ui-unordered.map platform/p2000/ui-link-order.ld $traces'
        ;;
    art|art-check)
        # Rasterise the home SVGs at the P2000 screen's sizes with the same code
        # (and ARM build, run under qemu-arm) that used to do it at start-up.
        # `art` rewrites examples/p2000-art/svg-*.omart; `art-check` rebakes
        # into a scratch directory and fails if any committed file differs.
        # Both first verify the pinned SVG sources.
        if [ "$mode" = art ]; then dest=/src/native/crates/livi-ui/examples/p2000-art; else dest=/tmp/art; fi
        "$@" -e CC_armv7_unknown_linux_musleabihf=arm-linux-gnueabihf-gcc \
            -e CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_LINKER=arm-linux-gnueabihf-gcc \
            -e 'CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_RUSTFLAGS=-C target-cpu=cortex-a5 -C link-self-contained=yes -C target-feature=+crt-static' \
            -e "ART_MODE=$mode" -e "ART_DEST=$dest" \
            mrlivi-builder:0.1 sh -c 'set -e
                (cd native/crates/livi-ui && sha256sum -c examples/p2000-art/svg-sources.sha256)
                cargo +beta-2026-10-18 build --offline --manifest-path native/Cargo.toml -p livi-ui --example openp2000_simulator --no-default-features --target armv7-unknown-linux-musleabihf --profile embedded
                qemu-arm-static -cpu cortex-a7 /target/armv7-unknown-linux-musleabihf/embedded/examples/openp2000_simulator --bake-art "$ART_DEST" --output /tmp/openp2000-ui-bake
                if [ "$ART_MODE" = art-check ]; then
                    for f in "$ART_DEST"/*.omart; do
                        if cmp -s "$f" "native/crates/livi-ui/examples/p2000-art/$(basename "$f")"; then echo "$(basename "$f"): ok"; else echo "$(basename "$f"): DIFFERS"; exit 1; fi
                    done
                fi'
        ;;
    video)
        "$@" -e CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER=/port/vendor-linker.sh \
            -e 'CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_RUSTFLAGS=-C target-cpu=cortex-a5' \
            mrlivi-builder:0.1 sh -c 'set -e
                cargo +beta-2026-10-18 build --offline --manifest-path native/Cargo.toml -p openp2000-ark-video --bin openp2000-h264 --target armv7-unknown-linux-gnueabihf --profile embedded
                cp /target/armv7-unknown-linux-gnueabihf/embedded/openp2000-h264 /artifacts/openp2000-h264-armv7'
        ;;
    app)
        # The real application processes (core with the P2000 profile, the
        # root helper, the GStreamer host), dynamically linked for the stick
        # root's Debian trixie armhf userspace; see app-sysroot.sh. The UI
        # stays `ui` (the LIVI binary needs Wayland and GL).
        sqsh=${OPENP2000_STICK_ROOT:-$repo/kernel-boot/build/k612/rootfs/p2000-root.sqsh}
        test -f "$sqsh" || { echo "no stick root image at $sqsh (set OPENP2000_STICK_ROOT)" >&2; exit 1; }
        sum=$(shasum -a 256 "$sqsh" | cut -d' ' -f1)
        if [ "$(cat "$cache/stickroot/.sqsh-sha256" 2>/dev/null)" != "$sum" ]; then
            rm -rf "$cache/stickroot" && mkdir -p "$cache/stickroot"
            # unsquashfs comes from the kernel builder image (k419/build.sh).
            docker run --rm --network none -v "$sqsh:/in.sqsh:ro" -v "$cache/stickroot:/out" p2000-k419:0.3 sh -ec '
                unsquashfs -q -n -no-xattrs -d /tmp/r /in.sqsh usr/lib/arm-linux-gnueabihf etc/p2000-root >/dev/null
                tar -C /tmp/r -cf - . | tar -C /out -xf -'
            echo "$sum" > "$cache/stickroot/.sqsh-sha256"
        fi
        mkdir -p "$cache/sysroot"
        lib=/sysroot/usr/lib/arm-linux-gnueabihf
        # AWS_LC_SYS_NO_JITTER_ENTROPY=1: aws-lc seeds its random generator from the kernel
        # (getrandom, which blocks until the kernel's pool is ready, ~5 s into a boot) and
        # not also from CPU jitter. The jitter collector ran on core's first random draw, the
        # phone's pair-verify M1 (X25519 key), and held that reply 2-8 s on the Cortex-A5
        # under the start-up load (car logs 2026-12-16/17); offline it is ~490 ms of qemu-arm
        # time against 2.4 ms for the M2 crypto itself.
        "$@" -v "$cache/stickroot:/stickroot:ro" -v "$cache/sysroot:/sysroot" \
            -e AWS_LC_SYS_NO_JITTER_ENTROPY=1 -e "OPENP2000_CORE_URL_VIDEO=${OPENP2000_CORE_URL_VIDEO:-0}" \
            -e CC_armv7_unknown_linux_gnueabihf=arm-linux-gnueabihf-gcc \
            -e CXX_armv7_unknown_linux_gnueabihf=arm-linux-gnueabihf-g++ \
            -e CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER=arm-linux-gnueabihf-gcc \
            -e "CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_RUSTFLAGS=-C target-cpu=cortex-a5 -C link-arg=-Wl,-rpath-link,$lib" \
            -e PKG_CONFIG_ALLOW_CROSS=1 -e PKG_CONFIG_SYSROOT_DIR=/sysroot -e "PKG_CONFIG_LIBDIR=$lib/pkgconfig" \
            -e "ARMV7_UNKNOWN_LINUX_GNUEABIHF_OPENSSL_LIB_DIR=$lib" \
            -e ARMV7_UNKNOWN_LINUX_GNUEABIHF_OPENSSL_INCLUDE_DIR=/sysroot/usr/include \
            mrlivi-builder:0.1 sh -c 'set -e
                sh /port/app-sysroot.sh
                # OPENP2000_CORE_URL_VIDEO=0: core without the phone-video-from-a-URL path (livi-cp
                # feature url-video), so without OpenSSL: no libssl/libcrypto to map and relocate
                # at start (about 0.5-1 MB read from the flash; the P2000 profile has that path
                # off anyway). Every other feature stays as in the default. This is the default
                # of the P2000 build; OPENP2000_CORE_URL_VIDEO=1 builds core with url-video
                # (and OpenSSL) as before.
                if [ "$OPENP2000_CORE_URL_VIDEO" != 1 ]; then
                    echo "core: without url-video (OPENP2000_CORE_URL_VIDEO=1 builds it with)"
                    cargo +beta-2026-10-18 build --offline --manifest-path native/Cargo.toml --target armv7-unknown-linux-gnueabihf --profile embedded \
                        -p livi-core --no-default-features --features livi-core/p2000,livi-core/sdr,livi-core/mutter,livi-core/net,livi-core/video-files
                    core=""
                else
                    core="-p livi-core --features livi-core/p2000"
                fi
                cargo +beta-2026-10-18 build --offline --manifest-path native/Cargo.toml --target armv7-unknown-linux-gnueabihf --profile embedded \
                    $core -p livi-helperd -p livi-output --features livi-output/arkfb-sink \
                    -p openp2000-keys
                # Video path alone, without a phone: clip -> Player -> ARK video layer.
                cargo +beta-2026-10-18 build --offline --manifest-path native/Cargo.toml --target armv7-unknown-linux-gnueabihf --profile embedded \
                    -p livi-video-player --features arkfb-sink --example arkfb_smoke
                mkdir -p /artifacts/openp2000-app
                for b in livi-core livi-helperd openp2000-keys examples/arkfb_smoke; do cp /target/armv7-unknown-linux-gnueabihf/embedded/$b /artifacts/openp2000-app/; done
                # Upstream renamed livi-gst-host to livi-output; installed systems keep the old name.
                cp /target/armv7-unknown-linux-gnueabihf/embedded/livi-output /artifacts/openp2000-app/livi-gst-host
                cd /artifacts/openp2000-app && sha256sum livi-core livi-helperd livi-gst-host openp2000-keys arkfb_smoke > SHA256SUMS && cat SHA256SUMS'
        ;;
    tests)
        "$@" mrlivi-builder:0.1 sh -c 'set -e
            cargo +beta-2026-10-18 test --offline --manifest-path native/Cargo.toml -p openp2000-ark-video
            cargo +beta-2026-10-18 test --offline --manifest-path native/Cargo.toml -p openp2000-arkfb
            cargo +beta-2026-10-18 test --offline --manifest-path native/Cargo.toml -p openp2000-keys
            cargo +beta-2026-10-18 test --offline --manifest-path native/Cargo.toml -p livi-core-proto
            cargo +beta-2026-10-18 test --offline --manifest-path native/Cargo.toml -p livi-video-player --features arkfb-sink --lib --examples
            cargo +beta-2026-10-18 test --offline --manifest-path native/Cargo.toml -p livi-ui --example openp2000_simulator --no-default-features'
        ;;
    *) echo "usage: $0 ui|order|art|art-check|video|app|tests" >&2; exit 2 ;;
esac
