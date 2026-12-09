#!/bin/sh
# Link ARM32 Rust binaries to the retained firmware glibc, without replacing it.
set -eu
vendor=${OPENP2000_VENDOR_ROOT:-/vendor-root}/lib
links=${OPENP2000_LINK_DIR:-/target/openp2000-vendor-link}
mkdir -p "$links"
for name in c m pthread dl rt util; do
    test -f "$vendor/lib$name-2.27.so"
    ln -sf "$vendor/lib$name-2.27.so" "$links/lib$name.so"
done
ln -sf "$vendor/libgcc_s.so.1" "$links/libgcc_s.so"
arm-linux-gnueabihf-gcc -O2 -fPIC -mcpu=cortex-a5 -Wall -Wextra -Werror \
    -c /port/vendor-compat.c -o "$links/vendor-compat.o"
exec arm-linux-gnueabihf-gcc -L"$links" \
    -Wl,-rpath-link,"$vendor" -Wl,--dynamic-linker=/lib/ld-linux-armhf.so.3 \
    "$links/vendor-compat.o" "$@" -lgcc
