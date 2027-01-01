// SPDX-License-Identifier: GPL-2.0-only
// Copyright (C) 2026 Thomas Hack
// The owner's picture of the car: the PNG with a palette that the page writes itself
// must be a valid one, look like the original and always fit in its last form.
// (The scaling and the order of the attempts need a canvas: not tested here.)
// usage: node tests/test_picture.mjs
import { createRequire } from 'node:module';
import { inflateSync, crc32 } from 'node:zlib';
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
const require = createRequire(import.meta.url);
const P = require('../ui/picture.js');
let n = 0;
const ok = (name) => { n++; console.log('ok', n, name); };

/* the RGBA pixels of a palette PNG, every chunk checked */
function decode(png) {
  const b = Buffer.from(png), parts = {};
  assert.equal(b.subarray(0, 8).toString('latin1'), '\x89PNG\r\n\x1a\n');
  let at = 8;
  while (at < b.length) {
    const len = b.readUInt32BE(at), name = b.toString('latin1', at + 4, at + 8);
    if (crc32) assert.equal(b.readUInt32BE(at + 8 + len), crc32(b.subarray(at + 4, at + 8 + len)), name + ': CRC');
    parts[name] = b.subarray(at + 8, at + 8 + len);
    at += 12 + len;
  }
  assert.deepEqual(Object.keys(parts), ['IHDR', 'PLTE', 'tRNS', 'IDAT', 'IEND']);
  const w = parts.IHDR.readUInt32BE(0), h = parts.IHDR.readUInt32BE(4), bits = parts.IHDR[8], colours = parts.PLTE.length / 3;
  assert.equal(parts.IHDR[9], 3); assert.equal(parts.tRNS.length, colours);
  const line = 1 + Math.ceil(w * bits / 8), rows = inflateSync(parts.IDAT), px = new Uint8Array(4 * w * h);
  assert.equal(rows.length, line * h);
  for (let y = 0; y < h; y++) {
    assert.equal(rows[y * line], 0);
    for (let x = 0; x < w; x++) {
      const v = rows[y * line + 1 + (bits === 8 ? x : x >> 1)], k = bits === 8 ? v : x & 1 ? v & 15 : v >> 4;
      assert.ok(k < colours);
      px.set([...parts.PLTE.subarray(3 * k, 3 * k + 3), parts.tRNS[k]], 4 * (y * w + x));
    }
  }
  return { w, h, bits, colours, px };
}
/* the mean difference as it is seen on black, of 255 */
const away = (a, b) => { let d = 0; for (let i = 0; i < a.length; i++) if (i % 4 < 3) d += Math.abs(a[i] * a[i | 3] - b[i] * b[i | 3]) / 255; return d / (a.length * 3 / 4); };

// a few colours stay exactly as they are, transparent ones too
{ const px = new Uint8Array(4 * 5 * 3), three = [[200, 10, 20, 255], [0, 0, 0, 0], [250, 250, 250, 255]];
  for (let i = 0; i < 15; i++) px.set(three[i % 3], 4 * i);
  const d = decode(await P.palettePng(px, 5, 3, 256));
  assert.deepEqual([d.w, d.h, d.bits, d.colours], [5, 3, 4, 3]); assert.deepEqual(d.px, px); ok('few colours: unchanged, an odd width'); }

// a cut-out with a shaded body and a soft edge
const W = 650, H = 302, car = new Uint8Array(4 * W * H);
for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
  const r = Math.hypot((x - W / 2) / 300, (y - H / 2) / 130), alpha = Math.max(0, Math.min(1, (1 - r) * 40));
  if (alpha) car.set([40 + 200 * (1 - r) * y / H, 60 + 120 * x / W, 90 + 100 * (1 - r), 255 * alpha], 4 * (y * W + x));
}
for (const [colours, most] of [[256, 4], [64, 7], [16, 14]]) {
  const d = decode(await P.palettePng(car, W, H, colours));
  assert.ok(d.colours <= colours && d.colours > colours / 2, colours + ' asked, ' + d.colours + ' used');
  assert.equal(d.bits, colours === 16 ? 4 : 8);
  assert.ok(away(car, d.px) < most, colours + ' colours: ' + away(car, d.px).toFixed(2) + ' away');
  assert.equal(d.px[3], 0); assert.equal(d.px[4 * (150 * W + 325) + 3], 255);
}
ok('a shaded cut-out in 256, 64 and 16 colours');

// the last attempt fits whatever the picture is, also where the browser packs nothing
{ const px = new Uint8Array(4 * 400 * 186);
  for (let i = 0, s = 1; i < px.length; i++) { s = Math.imul(s, 48271) >>> 0; px[i] = s >>> 24; }
  const max = Number(/^#define HOME_MAX (\d+)/m.exec(readFileSync(new URL('../src/carplay.c', import.meta.url), 'utf8'))[1]);
  const packed = globalThis.CompressionStream;
  for (const has of [true, false]) {
    if (!has) globalThis.CompressionStream = undefined;
    const png = await P.palettePng(px, 400, 186, 16);
    assert.equal(decode(png).colours, 16); assert.ok(png.length <= max, png.length + ' bytes');
  }
  globalThis.CompressionStream = packed;
  ok('noise at 400 x 186 in 16 colours is under the limit of ' + max + ' bytes'); }

// more than one stored block
{ const data = new Uint8Array(150000).map((_, i) => i * 7);
  assert.deepEqual(new Uint8Array(inflateSync(P.stored(data))), data); ok('unpacked zlib data over 64 KB'); }
