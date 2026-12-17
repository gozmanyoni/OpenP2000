#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Yoni Gozman
# SPDX-License-Identifier: GPL-3.0-or-later
"""Link order of the P2000 UI: the code its start-up runs, in one place.

The UI binary is about 16 MB, 10 MB of it code. On the P2000 it is read from a
squashfs on NAND in 64 KiB blocks as its pages are first touched, and in
the default link order the code that runs before the first frame lies in
over a hundred of those blocks. Linked first, in the order it runs, it fills
about two dozen. See `build.sh order`.

  ui_order.py trace BINARY OUT [LIVI_CORE SYSROOT]
        run BINARY (ARM) under qemu-arm-static as the P2000 starts it, with
        a few knob turns on Home, and write the start address of every block
        of code qemu translated, in that order. With LIVI_CORE (the P2000
        app build of livi-core) and SYSROOT (the stick root's armhf
        libraries), the UI runs as core's client, as from core's start on.
  ui_order.py order MAP OUT TRACE [TRACE...]
        write GNU ld's --section-ordering-file: the functions of the first
        trace in first-run order, then those only the next traces ran (a
        trace with core: what the UI runs when core connects, later in the
        P2000's start), from the -Map of the traced link
  ui_order.py check MAP ORDER
        how many entries of ORDER the link placed; fails below 90 % (the
        names carry crate hashes that a new toolchain or dependency version
        changes: then run `build.sh order`)
"""
import bisect, os, re, subprocess, sys, tempfile, time

KEYS = [('right', True), ('right', False), ('right', True), ('right', False),
        ('left', True), ('left', False), ('left', True), ('left', False)]


def start_core(livi_core, sysroot, tmp):
    """livi-core under qemu with the P2000 launcher's settings that matter
    here (no UI or compositor of its own); no Bluetooth, phone or helper."""
    root = os.path.join(tmp, 'sysroot')
    os.makedirs(os.path.join(root, 'lib'))
    os.symlink(os.path.join(sysroot, 'usr'), os.path.join(root, 'usr'))
    # Debian's /lib paths too, or qemu falls back to the container's own.
    os.symlink(os.path.join(sysroot, 'usr/lib/arm-linux-gnueabihf/ld-linux-armhf.so.3'),
               os.path.join(root, 'lib/ld-linux-armhf.so.3'))
    os.symlink(os.path.join(sysroot, 'usr/lib/arm-linux-gnueabihf'),
               os.path.join(root, 'lib/arm-linux-gnueabihf'))
    run = os.path.join(tmp, 'run')
    os.makedirs(run)
    env = dict(os.environ, HOME=tmp, XDG_RUNTIME_DIR=run, LIVI_NO_UI='1', LIVI_NO_COMPOSITOR='1',
               LIVI_HELPER_BIN='/nonexistent', LIVI_GST_HOST_BIN='/nonexistent', LIVI_DONGLE='0',
               LIVI_CAMERAS='0', LIVI_AA_WIRELESS='0', LIVI_AA_USB='0', LIVI_UPDATE='0')
    core = subprocess.Popen(['qemu-arm-static', '-L', root, livi_core], cwd=tmp, env=env,
                            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    socket = os.path.join(run, 'livi/core.sock')
    for _ in range(120):
        if os.path.exists(socket):
            return core, socket
        time.sleep(0.25)
    core.kill()
    sys.exit('livi-core did not open its socket')


def trace(binary, out, livi_core=None, sysroot=None):
    with tempfile.TemporaryDirectory() as tmp:
        core, socket = None, os.path.join(tmp, 'no-core.sock')
        if livi_core:
            core, socket = start_core(livi_core, sysroot, tmp)
        fb = os.path.join(tmp, 'fb')
        with open(fb, 'wb') as f:
            f.write(b'\0' * (1280 * 480 * 4))
        log = os.path.join(tmp, 'in_asm.log')
        p = subprocess.Popen(
            ['qemu-arm-static', '-cpu', 'cortex-a7', '-d', 'in_asm', '-D', log, binary,
             '--width', '1280', '--height', '480', '--output', os.path.join(tmp, 'out'),
             '--raw-framebuffer', fb, '--core'],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
            env=dict(os.environ, LIVI_CORE_SOCKET=socket))
        ready = p.stdout.readline()
        if b'"ready":true' not in ready:
            p.kill()
            sys.exit('the UI did not start: %r' % ready[:200])
        for name, down in KEYS:
            p.stdin.write(b'{"key":"%s","pressed":%s}\n' % (name.encode(), b'true' if down else b'false'))
            p.stdin.flush()
            time.sleep(0.3)
        time.sleep(1)
        p.kill()
        p.wait()
        if core:
            core.kill()
            core.wait()
        starts, take = [], False
        with open(log, errors='replace') as f:
            for line in f:
                if line.startswith('IN:'):
                    take = True
                elif take and line.startswith('0x'):
                    starts.append(int(line.split(':')[0], 16))
                    take = False
    with open(out, 'w') as f:
        f.write(''.join('%x\n' % a for a in starts))
    print('%d translated blocks traced' % len(starts))


def input_sections(map_path, output='.text'):
    """(address, size, name) of the input sections of OUTPUT in a GNU ld map."""
    secs, inside, pending = [], False, None
    with open(map_path, errors='replace') as f:
        for line in f:
            line = line.rstrip('\n')
            if line and not line.startswith(' '):
                inside = line.split()[0] == output
                pending = None
                continue
            if not inside:
                continue
            m = re.match(r'^ (\.\S+)(?:\s+0x([0-9a-f]+)\s+0x([0-9a-f]+)\s.*)?$', line)
            if m and m.group(2):
                secs.append((int(m.group(2), 16), int(m.group(3), 16), m.group(1)))
                pending = None
            elif m:
                pending = m.group(1)
            else:
                m = re.match(r'^\s+0x([0-9a-f]+)\s+0x([0-9a-f]+)\s', line)
                if pending and m:
                    secs.append((int(m.group(1), 16), int(m.group(2), 16), pending))
                pending = None
    return sorted(s for s in secs if s[1] > 0)


def order(map_path, out, *traces):
    secs = input_sections(map_path)
    starts = [s[0] for s in secs]
    names, seen = [], set()
    for trace_path in traces:
        with open(trace_path) as f:
            for word in f.read().split():
                at = int(word, 16)
                i = bisect.bisect_right(starts, at) - 1
                if i < 0 or at >= secs[i][0] + secs[i][1]:
                    continue
                name = secs[i][2]
                # Only a function's own section can be moved (not the plain
                # .text of an assembly object).
                if name.startswith('.text.') and name not in seen:
                    seen.add(name)
                    names.append(name)
    with open(out, 'w') as f:
        f.write('/* Generated by platform/p2000/ui_order.py (`build.sh order`): the code the */\n')
        f.write('/* P2000 UI runs up to its first frame and a knob turn, in first-run order%s */\n'
                % (',' if len(traces) > 1 else '.'))
        if len(traces) > 1:
            f.write('/* then what it runs when core connects. */\n')
        f.write('.text : {\n')
        f.write(''.join('  *(%s)\n' % n for n in names))
        f.write('}\n')
    size = sum(s[1] for s in secs if s[2] in seen)
    print('%d sections, %d bytes of code ordered' % (len(names), size))


def check(map_path, order_path):
    with open(order_path) as f:
        wanted = re.findall(r'\*\((\.text\.\S+)\)', f.read())
    placed = {s[2] for s in input_sections(map_path)}
    hit = sum(1 for n in wanted if n in placed)
    print('ui link order: %d of %d sections found' % (hit, len(wanted)))
    return bool(wanted) and hit * 10 >= len(wanted) * 9


if __name__ == '__main__':
    cmd, args = sys.argv[1], sys.argv[2:]
    if cmd == 'trace':
        trace(*args)
    elif cmd == 'order':
        order(*args)
    elif cmd == 'check':
        sys.exit(0 if check(*args) else 1)
    else:
        sys.exit(__doc__)
