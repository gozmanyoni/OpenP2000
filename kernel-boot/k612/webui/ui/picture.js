/* OpenP2000: the owner's picture of the car, made to fit the unit. Runs in the
 * browser. The unit keeps the pictures in its small flash state (HOME_MAX in
 * src/carplay.c), so they are packed here until they fit, whatever was chosen:
 * the best of these that is small enough is taken.
 *   as it is; then a photo as a JPEG, and a cut-out car, as a JPEG has no transparency, in 256
 *   colours down to 64; then the same at the next smaller size;
 *   16 colours at the smallest size: 400 x 186 of them are 37 KB even unpacked, so that always fits.
 * A canvas does not write a PNG with a palette, so that is done here.
 * The parts without a canvas are also loaded by tests/test_picture.mjs under node.
 * SPDX-License-Identifier: GPL-2.0
 * Copyright (C) 2026 Thomas Hack */
(function (root) {
  'use strict';

  /* ---- colours ---- */

  /* The n colours that stand for the RGBA pixels px best: {colours: RGBA bytes, index: one byte a
   * pixel}. The colours are compared multiplied by their alpha, as they are seen. */
  function reduce(px, n) {
    var pixels = px.length / 4, at = new Map(), of = new Uint32Array(pixels), sums = [], i, j, k, c, e;
    for (i = 0; i < pixels; i++) {
      var a = px[4 * i + 3], v = [px[4 * i] * a / 255, px[4 * i + 1] * a / 255, px[4 * i + 2] * a / 255, a];
      var key = (v[0] >> 2) << 18 | (v[1] >> 2) << 12 | (v[2] >> 2) << 6 | v[3] >> 2;
      e = at.get(key);
      if (e === undefined) { e = at.size; at.set(key, e); sums.push(0, 0, 0, 0, 0); }
      of[i] = e;
      for (c = 0; c < 4; c++) sums[5 * e + c] += v[c];
      sums[5 * e + 4]++;
    }
    var m = at.size, mean = new Float64Array(4 * m), count = new Float64Array(m);
    for (e = 0; e < m; e++) { count[e] = sums[5 * e + 4]; for (c = 0; c < 4; c++) mean[4 * e + c] = sums[5 * e + c] / count[e]; }

    /* a box of colours: its middle, and the channel in which it is widest */
    function box(list) {
      var s = [0, 0, 0, 0], q = [0, 0, 0, 0], w = 0, b = { list: list, axis: 0, error: 0 };
      list.forEach(function (e) { w += count[e]; for (var c = 0; c < 4; c++) { var x = mean[4 * e + c]; s[c] += x * count[e]; q[c] += x * x * count[e]; } });
      b.middle = s.map(function (x) { return x / w; });
      for (var c = 0; c < 4; c++) { var err = q[c] - s[c] * s[c] / w; if (err > b.error) { b.error = err; b.axis = c; } }
      return b;
    }
    var all = []; for (e = 0; e < m; e++) all.push(e);
    var boxes = [box(all)];
    while (boxes.length < n) {
      for (k = 0, j = 1; j < boxes.length; j++) if (boxes[j].error > boxes[k].error) k = j;
      var b = boxes[k], low = [], high = [];
      b.list.forEach(function (e) { (mean[4 * e + b.axis] <= b.middle[b.axis] ? low : high).push(e); });
      if (b.error < 1e-6 || !low.length || !high.length) break;	/* fewer colours than n */
      boxes[k] = box(low); boxes.push(box(high));
    }

    /* each colour to the nearest middle, and the middles to their colours, a few times */
    var size = boxes.length, mid = new Float64Array(4 * size), to = new Uint8Array(m);
    boxes.forEach(function (b, k) { mid.set(b.middle, 4 * k); });
    function nearest() {
      for (e = 0; e < m; e++) {
        var best = Infinity;
        for (k = 0; k < size; k++) {
          var d0 = mean[4 * e] - mid[4 * k], d1 = mean[4 * e + 1] - mid[4 * k + 1], d2 = mean[4 * e + 2] - mid[4 * k + 2], d3 = mean[4 * e + 3] - mid[4 * k + 3];
          var d = d0 * d0 + d1 * d1 + d2 * d2 + d3 * d3;
          if (d < best) { best = d; to[e] = k; }
        }
      }
    }
    for (j = 0; j < 4; j++) {
      nearest();
      var s = new Float64Array(5 * size);
      for (e = 0; e < m; e++) { k = to[e]; for (c = 0; c < 4; c++) s[5 * k + c] += mean[4 * e + c] * count[e]; s[5 * k + 4] += count[e]; }
      for (k = 0; k < size; k++) if (s[5 * k + 4]) for (c = 0; c < 4; c++) mid[4 * k + c] = s[5 * k + c] / s[5 * k + 4];
    }
    nearest();
    var colours = new Uint8Array(4 * size), index = new Uint8Array(pixels);
    for (k = 0; k < size; k++) {
      var alpha = Math.round(mid[4 * k + 3]);
      colours[4 * k + 3] = alpha;
      for (c = 0; c < 3; c++) colours[4 * k + c] = alpha ? Math.min(255, Math.round(mid[4 * k + c] * 255 / mid[4 * k + 3])) : 0;
    }
    for (i = 0; i < pixels; i++) index[i] = to[of[i]];
    return { colours: colours, index: index };
  }

  /* ---- PNG ---- */

  var CRC = new Uint32Array(256);
  for (var t = 0; t < 256; t++) { for (var r = t, b = 0; b < 8; b++) r = r & 1 ? r >>> 1 ^ 0xedb88320 : r >>> 1; CRC[t] = r; }

  function join(parts) {
    var n = 0, out;
    parts.forEach(function (p) { n += p.length; });
    out = new Uint8Array(n); n = 0;
    parts.forEach(function (p) { out.set(p, n); n += p.length; });
    return out;
  }
  function be32(v) { return [v >>> 24, v >>> 16 & 255, v >>> 8 & 255, v & 255]; }
  function chunk(name, data) {
    var body = join([name.split('').map(function (c) { return c.charCodeAt(0); }), data]), r = 0xffffffff;
    for (var i = 0; i < body.length; i++) r = r >>> 8 ^ CRC[(r ^ body[i]) & 255];
    return join([be32(data.length), body, be32((r ^ 0xffffffff) >>> 0)]);
  }

  /* zlib data that is not packed at all, for a browser without CompressionStream */
  function stored(data) {
    var parts = [[0x78, 0x01]], a = 1, b = 0, i, n;
    for (i = 0; i < data.length; i += n) {
      n = Math.min(65535, data.length - i);
      parts.push([i + n === data.length ? 1 : 0, n & 255, n >> 8, ~n & 255, ~n >> 8 & 255], data.subarray(i, i + n));
    }
    for (i = 0; i < data.length; i++) { a = (a + data[i]) % 65521; b = (b + a) % 65521; }
    parts.push(be32((b << 16 | a) >>> 0));
    return join(parts);
  }
  function zlib(data) {
    if (typeof CompressionStream === 'undefined') return Promise.resolve(stored(data));
    return new Response(new Blob([data]).stream().pipeThrough(new CompressionStream('deflate'))).arrayBuffer()
      .then(function (b) { return new Uint8Array(b); });
  }

  /* the RGBA pixels as a PNG of at most n colours (up to 256): a promise of its bytes */
  function palettePng(px, w, h, n) {
    var few = reduce(px, n), size = few.colours.length / 4, bits = size <= 16 ? 4 : 8;
    var line = 1 + Math.ceil(w * bits / 8), rows = new Uint8Array(line * h), rgb = new Uint8Array(3 * size), alpha = new Uint8Array(size), x, y, k;
    for (k = 0; k < size; k++) { rgb.set(few.colours.subarray(4 * k, 4 * k + 3), 3 * k); alpha[k] = few.colours[4 * k + 3]; }
    for (y = 0; y < h; y++) for (x = 0; x < w; x++) {
      k = few.index[y * w + x];
      if (bits === 8) rows[y * line + 1 + x] = k;
      else rows[y * line + 1 + (x >> 1)] |= x & 1 ? k : k << 4;
    }
    return zlib(rows).then(function (packed) {
      return join([[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], chunk('IHDR', join([be32(w), be32(h), [bits, 3, 0, 0, 0]])),
                   chunk('PLTE', rgb), chunk('tRNS', alpha), chunk('IDAT', packed), chunk('IEND', [])]);
    });
  }

  /* ---- the picture ---- */

  function base64(bytes) {
    for (var s = '', i = 0; i < bytes.length; i += 8192) s += String.fromCharCode.apply(null, bytes.subarray(i, i + 8192));
    return btoa(s);
  }
  function length(b) { return b.length * 3 / 4 - b.match(/=*$/)[0].length; }
  function canvas(w, h) {
    var c = document.createElement('canvas'), g;
    c.width = w; c.height = h; g = c.getContext('2d', { willReadFrequently: true }); g.imageSmoothingQuality = 'high';
    return [c, g];
  }
  /* the part sx,sy,sw,sh of img at x,y,w,h of a canvas W x H, scaled down in halving steps */
  function draw(img, sx, sy, sw, sh, x, y, w, h, W, H) {
    var c;
    while (sw / 2 >= w && sh / 2 >= h) {
      c = canvas(Math.round(sw / 2), Math.round(sh / 2)); c[1].drawImage(img, sx, sy, sw, sh, 0, 0, c[0].width, c[0].height);
      img = c[0]; sx = sy = 0; sw = img.width; sh = img.height;
    }
    c = canvas(W, H); c[1].drawImage(img, sx, sy, sw, sh, x, y, w, h);
    return c;
  }
  /* A photo fills W x H, cut from its centre; a car on a transparent ground is fitted in whole. */
  function scaled(img, clear, W, H) {
    var w = img.naturalWidth, h = img.naturalHeight, s = clear ? Math.max(w / W, h / H) : Math.min(w / W, h / H);
    return clear ? draw(img, 0, 0, w, h, (W - w / s) / 2, (H - h / s) / 2, w / s, h / s, W, H)
                 : draw(img, (w - W * s) / 2, (h - H * s) / 2, W * s, H * s, 0, 0, W, H, W, H);
  }
  function transparent(img) {
    var d = draw(img, 0, 0, img.naturalWidth, img.naturalHeight, 0, 0, 64, 64, 64, 64)[1].getImageData(0, 0, 64, 64).data;
    for (var i = 3; i < d.length; i += 4) if (d[i] < 250) return true;
    return false;
  }

  /* What the unit gets of an image element: a promise of {type, image (base64), width, height, bytes},
   * at most max bytes. sizes: [width, height] the unit takes, the best first. */
  function make(img, sizes, max) {
    var clear = transparent(img), tries = [];
    sizes.forEach(function (size) {
      var W = size[0], H = size[1], c = null;
      function result(type, image) { return { type: type, image: image, width: W, height: H, bytes: length(image) }; }
      function whole(type, q) { return result(type, c[0].toDataURL('image/' + type, q).split(',')[1]); }
      function colours(n) { return palettePng(c[1].getImageData(0, 0, W, H).data, W, H, n).then(function (b) { return result('png', base64(b)); }); }
      tries.push(function () { c = scaled(img, clear, W, H); return whole('png'); });
      if (clear) [256, 192, 128, 96, 64].forEach(function (n) { tries.push(function () { return colours(n); }); });
      else [.95, .85, .75, .65, .55, .45].forEach(function (q) { tries.push(function () { return whole('jpeg', q); }); });
      if (size === sizes[sizes.length - 1]) tries.push(function () { return colours(16); });
    });
    return tries.reduce(function (before, next) {
      return before.then(function (made) { return made && made.bytes <= max ? made : next(); });
    }, Promise.resolve(null));
  }

  var api = { reduce: reduce, palettePng: palettePng, stored: stored, make: make };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.Picture = api;
})(this);
