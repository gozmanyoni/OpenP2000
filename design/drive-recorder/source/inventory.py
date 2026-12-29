# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
from pathlib import Path
from struct import unpack

lines = ["path\tbytes\tpixels"]
for p in sorted(Path('.').rglob('*')):
    if not p.is_file() or p.name == 'FILES.tsv':
        continue
    size = '-'
    if p.suffix == '.png':
        size = '%dx%d' % unpack('>II', p.read_bytes()[16:24])
    if p.suffix == '.svg':
        size = '390x844'
    lines.append(f'{p}\t{p.stat().st_size}\t{size}')
Path('FILES.tsv').write_text('\n'.join(lines)+'\n')
