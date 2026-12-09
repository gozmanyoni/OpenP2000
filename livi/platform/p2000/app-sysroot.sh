#!/bin/sh
# Link-time sysroot for the dynamically linked P2000 application binaries
# (`build.sh app`), made from the libraries of the unit's own stick root
# (Debian trixie armhf), so every NEEDED library and symbol version matches
# what the unit loads. Runs inside mrlivi-builder; reads /stickroot (the
# extracted stick root, read-only) and rewrites /sysroot.
#
# The stick root is a runtime image: it has the shared libraries but no
# development files. The -sys crates need only pkg-config metadata and the
# unversioned link names, plus OpenSSL's headers for openssl-sys's version
# probe. Those are taken from the builder's arm64 packages of the same Debian
# release (GStreamer 1.26.2, GLib 2.84.4, OpenSSL 3.5) and pointed at the armhf
# libraries. Nothing from here is copied to the unit.
set -eu
SR=/stickroot
SYS=/sysroot
ARM=arm-linux-gnueabihf
HOST=aarch64-linux-gnu
L=$SYS/usr/lib/$ARM
test -f "$SR/etc/p2000-root" || { echo "no stick root at $SR" >&2; exit 1; }
rm -rf "${SYS:?}/"*
mkdir -p "$L/pkgconfig" "$SYS/usr/include"
cp -a "$SR/usr/lib/$ARM/"*.so* "$L/"

# Unversioned link names for what the -sys crates pass to the linker.
for lib in glib-2.0 gobject-2.0 gio-2.0 gmodule-2.0 gstreamer-1.0 gstbase-1.0 gstapp-1.0 \
           gstaudio-1.0 gstvideo-1.0 gstallocators-1.0 gstpbutils-1.0 gsttag-1.0 ssl crypto; do
    real=$(cd "$L" && ls "lib$lib.so."* 2>/dev/null | sort | head -n 1)
    test -n "$real" || { echo "stick root lacks lib$lib.so.*" >&2; exit 1; }
    ln -sf "$real" "$L/lib$lib.so"
done

# libgstcontroller-1.0 (package libgstreamer1.0-0) is installed in the stick
# root but its file was removed by the image trim, because no ELF file in the
# image needed it. livi-audio (volume fades) does. For LINKING ONLY, a stub
# with the same soname and the arm64 library's exported function names; the
# stick root must regain the real library before livi-gst-host can start.
if ls "$L"/libgstcontroller-1.0.so.0* >/dev/null 2>&1; then
    ln -sf "$(cd "$L" && ls libgstcontroller-1.0.so.0* | sort | head -n 1)" "$L/libgstcontroller-1.0.so"
else
    nm -D --defined-only "/usr/lib/$HOST/libgstcontroller-1.0.so.0" |
        awk '$2 == "T" { printf "void %s(void) {}\n", $3 }' > /tmp/gstcontroller-stub.c
    $ARM-gcc -shared -fPIC -nostdlib -Wl,-soname,libgstcontroller-1.0.so.0 \
        -o "$L/libgstcontroller-1.0.so" /tmp/gstcontroller-stub.c
    echo "link-only stub: libgstcontroller-1.0.so.0 (missing from the stick root)" > "$SYS/STUBS"
fi

# pkg-config files of the same versions, moved to the armhf library directory.
# All of them, so that pkg-config can resolve the Requires.private chains; only
# the public Libs of the modules above reach the linker.
for pc in /usr/lib/$HOST/pkgconfig/*.pc /usr/share/pkgconfig/*.pc; do
    sed "s/$HOST/$ARM/g" "$pc" > "$L/pkgconfig/${pc##*/}"
done

# OpenSSL headers for openssl-sys's preprocessor probe (version and OPENSSL_NO_*
# options, which Debian configures identically on both architectures). The
# word-size part of configuration.h is set to the 32-bit ARM form.
cp -a /usr/include/openssl "$SYS/usr/include/"
cp "/usr/include/$HOST/openssl/opensslconf.h" "$SYS/usr/include/openssl/"
sed -e 's/^\(# *\)define SIXTY_FOUR_BIT_LONG$/\1define BN_LLONG/' -e 's/^\(# *\)undef THIRTY_TWO_BIT$/\1define THIRTY_TWO_BIT/' \
    "/usr/include/$HOST/openssl/configuration.h" > "$SYS/usr/include/openssl/configuration.h"
grep -q 'define THIRTY_TWO_BIT' "$SYS/usr/include/openssl/configuration.h" ||
    { echo "configuration.h layout changed; check the 32-bit edit" >&2; exit 1; }
echo "sysroot ready: $(ls "$L" | wc -l) entries in $L"
