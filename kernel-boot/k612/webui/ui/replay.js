// SPDX-License-Identifier: GPL-2.0-only
// Copyright (C) 2026 Yoni Gozman
// OPENP2000-REPLAY: a drive of the drive recorder, replayed: what its bytes mean, the way it
// took, its laps, four graphs with one cursor, the acceleration, and saving it. The saved file holds this same script,
// so nothing here may need the unit or anything else of the page.
// The bytes: research/drive-recorder-20261229.md, the fork's openp2000/drives.rs.
(function (root) {
'use strict';
var RECORD = 144, VALID = 1, BACKWARDS = 4, ENGINE = 8, PLACED = 16, LAP = 32, NOWHERE = -2147483648, HEAD = 40, G = 0.025 / 9.80665;
var DAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
var MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

function view(b) { return new DataView(b.buffer, b.byteOffset, b.byteLength); }
function unhex(s) { return Uint8Array.from((s.match(/../g) || []).map(function (h) { return parseInt(h, 16); })); }

/* a summary's bytes; null for what is not known */
function summary(b) {
  var v = view(b), u = function (i) { var x = v.getUint32(i, true); return x === 0xffffffff ? null : x; };
  var oil = v.getInt16(24, true), power = v.getUint16(26, true);
  return { id: u(0), start: u(4), seconds: u(8), metres: u(12), fuel: u(16), first: u(20),
           oil: oil === -32768 ? null : oil, power: power === 65535 ? null : power, peak: v.getUint16(28, true) / 100,
           laps: v.getUint16(30, true), best: v.getUint16(32, true) || null };
}

/* the car's clock is its local time: read as if it were UTC, and today is this phone's */
function two(n) { return (n < 10 ? '0' : '') + n; }
function clock(t, s) { var d = new Date(t * 1000); return two(d.getUTCHours()) + ':' + two(d.getUTCMinutes()) + (s ? ':' + two(d.getUTCSeconds()) : ''); }
function name(d, now) {
  if (d.start === null) return 'Drive ' + d.id;
  var t = new Date(d.start * 1000), n = now || new Date();
  var ago = Math.round(Date.UTC(n.getFullYear(), n.getMonth(), n.getDate()) / 864e5) - Math.floor(d.start / 86400);
  return (ago === 0 ? 'Today' : ago === 1 ? 'Yesterday' : DAYS[t.getUTCDay()] + ' ' + t.getUTCDate() + ' ' + MONTHS[t.getUTCMonth()]) + ', ' + clock(d.start);
}
function short(d) {
  var s = d.seconds, km = d.metres / 1000;
  var out = [s < 60 ? s + ' s' : s < 3600 ? Math.floor(s / 60) + ' min' : Math.floor(s / 3600) + ':' + two(Math.floor(s / 60) % 60) + ' h',
             km.toFixed(km < 99.95 ? 1 : 0) + ' km'];
  if (d.fuel !== null) out.push((d.fuel / 1000).toFixed(1) + ' L');
  return out.join(', ');
}
/* tenths of a second: "1:42.3" */
function lap(t) { return Math.floor(t / 600) + ':' + two(Math.floor(t / 10) % 60) + '.' + t % 10; }
function more(d) {
  var out = [];
  if (d.laps) out.push(d.laps + (d.laps === 1 ? ' lap' : ' laps') + (d.best ? ', best ' + lap(d.best) : ''));
  if (d.oil !== null) out.push('oil up to ' + d.oil + ' °C');
  if (d.power !== null) out.push('peak ' + d.power + ' hp est.');
  return out.concat('peak ' + d.peak.toFixed(2) + ' g').join(', ');
}

/* A drive: its summary's bytes, and room for each of its seconds; what never came is all zeros. */
function Drive(head) {
  this.head = head.slice(0, HEAD);
  this.info = summary(head);
  this.bytes = new Uint8Array(this.info.seconds * RECORD);
  this.next = 0;		/* the second to ask for */
  this.partial = false;
}
/* a reply of the unit: the summary as it is now, then records; true when there is no more */
Drive.prototype.add = function (reply) {
  var first = summary(reply).first, at = Math.max(this.next, first), rest = reply.subarray(RECORD);
  var room = Math.max(0, this.info.seconds - at) * RECORD, part = rest.subarray(0, Math.min(rest.length, room));
  if (part.length) this.bytes.set(part, at * RECORD);
  this.next = at + Math.floor(part.length / RECORD);
  return !part.length || this.next >= this.info.seconds;
};
Drive.prototype.count = function () { return this.info.seconds * 10; };
/* one sample, a tenth of a second; null where there is none */
Drive.prototype.at = function (n) {
  var b = this.bytes, s = Math.floor(n / 10) * RECORD, i = s + n % 10 * 12;
  if (n < 0 || i + 12 > b.length || !(b[i + 11] & VALID)) return null;
  var v = view(b), engine = b[i + 11] & ENGINE, temp = function (x) { return x === 255 ? null : x - 48; };
  var rpm = engine ? v.getUint16(i + 6, true) : null, torque = engine ? v.getInt16(i + 8, true) / 2 : null, volts = v.getUint16(s + 124, true);
  return { speed: v.getUint16(i, true) / 10, along: v.getInt16(i + 2, true) * G, across: v.getInt16(i + 4, true) * G,
           rpm: rpm, torque: torque, power: engine ? Math.max(0, torque) * rpm / 7024 : null, pedal: engine ? b[i + 10] : null,
           backwards: !!(b[i + 11] & BACKWARDS), coolant: temp(b[s + 120]), oil: temp(b[s + 121]),
           outside: b[s + 122] === 255 ? null : b[s + 122] / 2 - 40, tank: b[s + 123] === 255 ? null : b[s + 123],
           battery: volts === 65535 ? null : volts / 100, warning: v.getUint16(s + 126, true) || null };
};
/* where it was, and when it went over the line: `fixes`, `laps`; once all is there */
Drive.prototype.track = function () {
  if (this.fixes && this.tracked === this.next) return this;
  this.tracked = this.next; this.fixes = []; this.laps = [];
  var v = view(this.bytes), from = null;
  for (var n = 0; n < this.count(); n++) {
    var s = Math.floor(n / 10) * RECORD, f = this.bytes[s + n % 10 * 12 + 11], p = s + 128 + (n % 10 > 4 ? 8 : 0);
    if (f & PLACED && v.getInt32(p, true) !== NOWHERE)
      this.fixes.push({ n: n, lat: v.getInt32(p, true) * 180 / 2147483648, lng: v.getInt32(p + 4, true) * 180 / 2147483648 });
    if (f & LAP) { if (from !== null) this.laps.push({ from: from, to: n }); from = n; }
  }
  return this;
};
/* between two places not more than 3 s apart the way is taken as straight; heading in degrees */
Drive.prototype.place = function (n) {
  var f = this.track().fixes, a = 0, b = f.length - 1;
  if (b < 1 || n < f[0].n || n > f[b].n) return null;
  while (b - a > 1) { var m = (a + b) >> 1; if (f[m].n <= n) a = m; else b = m; }
  var p = f[a], q = f[b], k = (n - p.n) / (q.n - p.n);
  if (q.n - p.n > 30) return null;
  var east = (q.lng - p.lng) * Math.cos(p.lat * Math.PI / 180), north = q.lat - p.lat;
  return { lat: p.lat + north * k, lng: p.lng + (q.lng - p.lng) * k, heading: (Math.atan2(east, north) * 180 / Math.PI + 360) % 360 };
};
Drive.prototype.time = function (n) {
  var s = Math.floor(n / 10);
  return this.info.start !== null ? clock(this.info.start + s, true) : Math.floor(s / 3600) + ':' + two(Math.floor(s / 60) % 60) + ':' + two(s % 60);
};
Drive.prototype.csv = function () {
  var out = ['time_s,clock,speed_kmh,engine_rpm,pedal_percent,torque_nm,power_hp_est,accel_g,sideways_g,backwards,coolant_c,oil_c,outside_c,fuel_l,battery_v,warning,latitude,longitude,lap'];
  var f = function (x, d) { return x === null ? '' : x.toFixed(d); };
  var laps = this.track().laps, which = 0;
  for (var n = 0; n < this.count(); n++) {
    var s = this.at(n), p = this.place(n);
    while (which < laps.length && n >= laps[which].to) which++;
    if (s) out.push([(n / 10).toFixed(1), this.time(n), f(s.speed, 1), f(s.rpm, 0), f(s.pedal, 0), f(s.torque, 1), f(s.power, 0), f(s.along, 3), f(s.across, 3),
                     s.backwards ? 1 : 0, f(s.coolant, 0), f(s.oil, 0), f(s.outside, 1), f(s.tank, 0), f(s.battery, 2), s.warning || '',
                     f(p && p.lat, 6), f(p && p.lng, 6), laps[which] && n >= laps[which].from ? which + 1 : ''].join(','));
  }
  return out.join('\r\n') + '\r\n';
};

/* Racelogic's text file, which RaceChrono and other lap timers read (developers.racelogic.co.uk,
 * "VBO file structure"): minutes, to the west positive. Only where there is a position. */
Drive.prototype.vbo = function () {
  var pad = function (x, w, d, sign) { var t = Math.abs(x).toFixed(d); while (t.length < w) t = '0' + t; return (sign ? (x < 0 ? '-' : '+') : '') + t; };
  var t0 = this.info.start === null ? 0 : this.info.start, day = new Date(t0 * 1000), heading = 0;
  var out = ['File created on ' + two(day.getUTCDate()) + '/' + two(day.getUTCMonth() + 1) + '/' + day.getUTCFullYear() + ' at ' + clock(t0, true), '',
    '[header]', 'satellites', 'time', 'latitude', 'longitude', 'velocity kmh', 'heading', 'height', 'accel_g', 'sideways_g', 'engine_rpm', 'pedal_percent', '',
    '[channel units]', 'g', 'g', 'rpm', '%', '',
    '[comments]', 'OpenP2000 drive recorder', 'Position about twice a second, between that straight lines; speed from the wheels, ten a second',
    'Not known: the number of satellites (written as 4) and the height (written as 0)', 'The time is the car\'s own clock', '',
    '[column names]', 'sats time lat long velocity heading height accel sideways rpm pedal', '', '[data]'];
  for (var n = 0; n < this.count(); n++) {
    var s = this.at(n), p = s && this.place(n);
    if (!p) continue;
    if (s.speed >= 3) heading = p.heading;
    out.push(['004', clock(t0 + Math.floor(n / 10), true).replace(/:/g, '') + '.' + n % 10 + '00', pad(p.lat * 60, 11, 5, true), pad(-p.lng * 60, 11, 5, true),
              pad(s.speed, 7, 3), pad(heading, 6, 2), '+00000.00', pad(s.along, 5, 3, true), pad(s.across, 5, 3, true), pad(s.rpm || 0, 5, 0), pad(s.pedal || 0, 3, 0)].join(' '));
  }
  return out.join('\r\n') + '\r\n';
};

/* what the acceleration is called; the rim of the circle is 1 g */
function force(s) {
  var g = Math.hypot(s.along, s.across), words = [], k = g > 1 ? 1 / g : 1;
  if (Math.abs(s.along) >= 0.05) words.push(s.along > 0 ? 'speeding up' : 'slowing down');
  if (Math.abs(s.across) >= 0.05) words.push(s.across > 0 ? 'turning right' : 'turning left');
  return { g: g, x: s.across * k, y: s.along * k, words: words.join(', ') || 'steady' };
}

function pack(b) { var s = ''; for (var i = 0; i < b.length; i += 8192) s += String.fromCharCode.apply(null, b.subarray(i, i + 8192)); return btoa(s); }
function unpack(s) { return Uint8Array.from(atob(s), function (c) { return c.charCodeAt(0); }); }
function restore(head, bytes, partial) {
  var d = new Drive(unpack(head));
  d.bytes.set(unpack(bytes).subarray(0, d.bytes.length));
  d.partial = partial;
  return d;
}
/* the file to keep: this script, its style and the drive; it may load nothing from anywhere */
function file(d, script, style) {
  var end = '</' + 'script>', b = d.bytes, n = b.length;
  while (n && !b[n - 1]) n--;		/* (what was not fetched) */
  return '<!doctype html>\n<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">\n' +
    '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; script-src \'unsafe-inline\'; style-src \'unsafe-inline\'">\n' +
    '<title>' + name(d.info, new Date(0)) + '</title>\n<sty' + 'le>' + style + '</sty' + 'le></head><body>\n<script>' + script + end + '\n<script>Replay.show(Replay.restore("' +
    pack(d.head) + '","' + pack(b.subarray(0, n)) + '",' + d.partial + '),{saved:true})' + end + '\n</body></html>\n';
}

/* ---- the page -------------------------------------------------------------- */
var ROWS = [
  { name: 'Speed', lines: [['speed', '#ff922f']], shade: true, text: function (s) { return Math.round(s.speed) + ' km/h'; } },
  { name: 'Engine', lines: [['rpm', '#f3f1ed']], text: function (s) { return s.rpm === null ? '--' : s.rpm.toLocaleString('en-US') + ' rpm'; } },
  { name: 'Power (est.)', lines: [['power', '#ff922f']], text: function (s) { return s.power === null ? '--' : Math.round(s.power) + ' hp'; } },
  { name: 'Oil and coolant', lines: [['oil', '#4da3ff'], ['coolant', '#f3f1ed']], span: 40, text: function (s) {
    return s.oil === null && s.coolant === null ? '--' : (s.oil === null ? '--' : s.oil) + ' / ' + (s.coolant === null ? '--' : s.coolant) + ' °C'; } }
];
function save(text, type, as) {
  var a = document.createElement('a'), url = URL.createObjectURL(new Blob([text], { type: type }));
  a.href = url; a.download = as; document.body.appendChild(a); a.click(); a.remove();
  setTimeout(function () { URL.revokeObjectURL(url); }, 60000);
}
function make(to, tag, cls, text) {
  var e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  to.appendChild(e);
  return e;
}

/* d null: it is being fetched, opt.info says of which. Returns {drive(d), say(text), close()}. */
function show(d, opt) {
  var box = make(document.body, 'div', 'rp'), pg = make(box, 'div', 'pg'), info = d ? d.info : opt.info;
  var cv = make(pg, 'canvas'), cx = cv.getContext('2d'), W = 0, place = 0.55, seen = null, lines = null, T = 0, range = null, map = null, way = null;
  if (!opt.saved) make(pg, 'button', 'bk', '\u2039 Drives').addEventListener('click', close);
  make(pg, 'h1', '', name(info, opt.saved ? new Date(0) : undefined));
  make(pg, 'div', 'sm', short(info));
  ROWS.forEach(function (r, i) {
    r.nm = make(pg, 'div', 'nm', r.name);
    r.el = make(pg, 'div', 'rd data');
  });
  var g = make(pg, 'div', 'g data'), gw = make(pg, 'div', 'gw data');
  var sv = make(pg, 'button', 'sv data', 'Save to phone'), ck = make(pg, 'div', 'ck data'), ft = make(pg, 'div', 'ft data');
  var mp = make(pg, 'canvas', 'mp data'), mx = mp.getContext('2d'), lp = make(pg, 'div', 'laps data');
  var cs = make(pg, 'button', 'cs data', 'Table (CSV)'), vb = make(pg, 'button', 'cs vb data', 'For lap timer apps (VBO)'), ld = make(pg, 'div', 'ld', 'Fetching the drive');
  if (opt.saved) sv.className += ' hide', sv.hidden = true, sv.style.display = 'none';
  function as(ext) { return 'drive-' + (info.start === null ? info.id : new Date(info.start * 1000).toISOString().slice(0, 16).replace(/[T:]/g, '-')) + ext; }
  sv.addEventListener('click', function () { if (d) save(file(d, opt.script, opt.style), 'text/html', as('.html')); });
  cs.addEventListener('click', function () { if (d) save(d.csv(), 'text/csv', as('.csv')); });

  vb.addEventListener('click', function () { if (d) save(d.vbo(), 'application/octet-stream', as('.vbo')); });

  /* all of it, or one lap */
  function sample(x) { var a = range ? range.from : 0, b = range ? range.to : d.count() - 1; return a + Math.round(x / (W - 40) * (b - a)); }
  function room() {
    var there = d && d.track().fixes.length > 1, laps = d ? d.laps.length : 0;
    vb.hidden = !there; mp.hidden = !there; lp.hidden = !laps;
    T = (there ? 280 : 0) + (laps ? 52 : 0);
    pg.style.setProperty('--t', T + 'px'); lp.style.top = 121 + (there ? 280 : 0) + 'px';
    ROWS.forEach(function (r, i) { r.nm.style.top = 124 + T + 128 * i + 'px'; r.el.style.top = 123 + T + 128 * i + 'px'; });
    lp.textContent = '';
    if (laps) [null].concat(d.laps).forEach(function (l, i) {
      var b = make(lp, 'button', l && l.to - l.from === info.best ? 'bt' : '', l ? i + '  ' + lap(l.to - l.from) : 'All');
      b.setAttribute('aria-pressed', l === range);
      b.addEventListener('click', function () {
        range = l; seen = null;
        [].forEach.call(lp.children, function (o) { o.setAttribute('aria-pressed', o === b); });
        draw();
      });
    });
  }
  /* the way it took, north up, blue where it was slow and orange where fast */
  function shape() {
    var f = d.track().fixes, H = 264, ratio = window.devicePixelRatio || 1, w = W - 32;
    if (f.length < 2) { way = null; return; }
    var c = Math.cos(f[0].lat * Math.PI / 180), xs = f.map(function (p) { return p.lng * c; }), ys = f.map(function (p) { return -p.lat; });
    var few = function (g, a) { return a.reduce(function (x, y) { return g(x, y); }); };
    var x0 = few(Math.min, xs), y0 = few(Math.min, ys), x1 = few(Math.max, xs), y1 = few(Math.max, ys);
    /* (at least some 50 m, or a car park would look like a track) */
    var k = Math.min((w - 48) / Math.max(x1 - x0, 5e-4), (H - 60) / Math.max(y1 - y0, 5e-4));
    way = { at: function (p) { return [w / 2 + (p.lng * c - (x0 + x1) / 2) * k, 12 + (H - 36) / 2 + (-p.lat - (y0 + y1) / 2) * k]; } };
    mp.width = Math.round(w * ratio); mp.height = Math.round(H * ratio);
    map = document.createElement('canvas'); map.width = mp.width; map.height = mp.height;
    var m = map.getContext('2d'), top = 1, low = Infinity;
    m.scale(ratio, ratio); m.lineCap = 'round';
    m.fillStyle = '#151517'; m.beginPath(); round(m, 0, 0, w, H, 8); m.fill();
    way.points = f.map(function (p) { var s = d.at(p.n), v = s ? s.speed : 0, on = !range || p.n >= range.from && p.n <= range.to;
      if (on) { top = Math.max(top, v); low = Math.min(low, v); } return { n: p.n, on: on, v: v, xy: way.at(p) }; });
    [false, true].forEach(function (on) {
      way.points.forEach(function (q, i) {
        var p = way.points[i - 1];
        if (!p || (p.on && q.on) !== on || q.n - p.n > 30) return;
        m.strokeStyle = on ? colour((p.v + q.v - 2 * low) / 2 / Math.max(1, top - low)) : '#3a3b40'; m.lineWidth = on ? 4 : 2;
        m.beginPath(); m.moveTo(p.xy[0], p.xy[1]); m.lineTo(q.xy[0], q.xy[1]); m.stroke();
      });
    });
    m.font = '13px Roboto,-apple-system,system-ui,sans-serif'; m.textBaseline = 'middle'; m.fillStyle = '#a8a8aa';
    var a = Math.round(Math.min(low, top)) + '', b = Math.round(top) + ' km/h', x = 14;
    m.fillText(a, x, H - 14); x += m.measureText(a).width + 8;
    for (var i = 0; i < 48; i++) { m.fillStyle = colour(i / 47); m.fillRect(x + i, H - 17, 1, 5); }
    m.fillStyle = '#a8a8aa'; m.fillText(b, x + 56, H - 14);
  }
  function colour(k) {
    var a = k < 0.5 ? [77, 163, 255] : [243, 241, 237], b = k < 0.5 ? [243, 241, 237] : [255, 146, 47], t = k < 0.5 ? 2 * k : 2 * k - 1;
    return 'rgb(' + a.map(function (v, i) { return Math.round(v + (b[i] - v) * t); }).join(',') + ')';
  }
  function here(n) {
    if (!way) return;
    mx.setTransform(1, 0, 0, 1, 0, 0); mx.drawImage(map, 0, 0);
    var ratio = window.devicePixelRatio || 1, p = d.place(n);
    if (!p) return;
    mx.scale(ratio, ratio);
    var xy = way.at(p);
    [[9, '#151517'], [7, '#f3f1ed'], [3.5, '#ff922f']].forEach(function (c) { mx.beginPath(); mx.arc(xy[0], xy[1], c[0], 0, 2 * Math.PI); mx.fillStyle = c[1]; mx.fill(); });
  }
  mp.addEventListener('click', function (e) {
    var r = mp.getBoundingClientRect(), x = e.clientX - r.left, y = e.clientY - r.top, best = null, far = 1600;
    way.points.forEach(function (p) { var q = Math.pow(p.xy[0] - x, 2) + Math.pow(p.xy[1] - y, 2); if (p.on && q < far) { far = q; best = p; } });
    if (!best) return;
    var a = range ? range.from : 0, b = range ? range.to : d.count() - 1;
    place = (best.n - a) / (b - a); draw();
  });
  /* one sample for each pixel, as the cursor stands on pixels too: its marks are on the lines */
  function work() {
    var all = [];
    for (var x = 0; x <= W - 40; x++) all.push(d.at(sample(x)));
    lines = ROWS.map(function (r) {
      var lo = r.span ? Infinity : 0, hi = r.span ? -Infinity : 1;
      r.lines.forEach(function (l) { all.forEach(function (s) { if (s && s[l[0]] !== null) { lo = Math.min(lo, s[l[0]]); hi = Math.max(hi, s[l[0]]); } }); });
      if (r.span) lo = Math.min(lo, hi - r.span);
      return function (v) { return (v - lo) / (hi - lo); };
    });
    lines.all = all;
  }
  function draw() {
    var ratio = window.devicePixelRatio || 1, w = pg.clientWidth, D = Math.trunc((w - 390) / 2);
    if (w !== W || !seen) {
      W = w; cv.width = Math.round(w * ratio); cv.height = Math.round(844 * ratio);
      g.style.left = gw.style.left = sv.style.left = 164 + D + 'px';
      if (d) { work(); shape(); }
      seen = document.createElement('canvas'); seen.width = cv.width; seen.height = cv.height;
      var still = seen.getContext('2d'); still.scale(ratio, ratio); graphs(still);
    }
    cx.setTransform(1, 0, 0, 1, 0, 0); cx.clearRect(0, 0, cv.width, cv.height); cx.drawImage(seen, 0, 0); cx.scale(ratio, ratio);
    if (d) cursor(D);
  }
  function graphs(c) {
    ROWS.forEach(function (r, i) {
      var B = 140 + 128 * i;
      c.fillStyle = '#151517'; c.beginPath(); round(c, 16, B + 10, W - 32, 92, 8); c.fill();
      if (!d) return;
      c.fillStyle = '#27272a'; c.fillRect(16, B + 56, W - 32, 1);
      r.lines.forEach(function (l) {
        var on = false, from = 0, y = 0;
        var end = function (x) {
          if (!on) return;
          c.strokeStyle = l[1]; c.lineWidth = 2.2; c.lineJoin = 'round'; c.stroke();
          if (r.shade) {
            c.lineTo(20 + x - 1, B + 96); c.lineTo(20 + from, B + 96); c.closePath();
            var f = c.createLinearGradient(0, B + 16, 0, B + 96); f.addColorStop(0, 'rgba(255,146,47,.32)'); f.addColorStop(1, 'rgba(255,146,47,0)');
            c.fillStyle = f; c.fill();
          }
          on = false;
        };
        lines.all.forEach(function (s, x) {
          if (!s || s[l[0]] === null) { end(x); return; }
          y = B + 96 - 80 * lines[i](s[l[0]]);
          if (on) c.lineTo(20 + x, y); else { c.beginPath(); c.moveTo(20 + x, y); from = x; on = true; }
        });
        end(lines.all.length);
      });
    });
  }
  function round(c, x, y, w, h, r) { c.moveTo(x + r, y); c.arcTo(x + w, y, x + w, y + h, r); c.arcTo(x + w, y + h, x, y + h, r); c.arcTo(x, y + h, x, y, r); c.arcTo(x, y, x + w, y, r); }
  function dot(x, y, r, colour) { cx.beginPath(); cx.arc(x, y, r, 0, 2 * Math.PI); cx.fillStyle = colour; cx.fill(); }
  function cursor(D) {
    var at = Math.round(place * (W - 40)), n = sample(at), s = lines.all[at], X = 20 + at;
    ROWS.forEach(function (r, i) {
      var B = 140 + 128 * i;
      cx.fillStyle = '#f3f1ed'; cx.fillRect(X, B + 10, 1.5, 92);
      r.el.textContent = s ? r.text(s) : '--';
      r.lines.forEach(function (l) {
        if (!s || s[l[0]] === null) return;
        var y = B + 96 - 80 * lines[i](s[l[0]]);
        dot(X + 0.75, y, 5.5, '#151517'); dot(X + 0.75, y, 4, l[1]);
      });
    });
    var f = s ? force(s) : null, x = 86 + D;
    dot(x, 726, 56, '#151517');
    cx.strokeStyle = '#404045'; cx.lineWidth = 1; cx.beginPath(); cx.arc(x, 726, 28, 0, 2 * Math.PI); cx.moveTo(x - 56, 726); cx.lineTo(x + 56, 726); cx.moveTo(x, 670); cx.lineTo(x, 782); cx.stroke();
    if (f) dot(x + 56 * f.x, 726 - 56 * f.y, 7, '#ff922f');
    g.textContent = f ? f.g.toFixed(2) + ' g' : '--';
    gw.textContent = f ? f.words : 'no data';
    ck.textContent = d.time(n);
    here(n);
  }
  function move(e) { if (d) { place = Math.min(1, Math.max(0, (e.clientX - pg.getBoundingClientRect().left - 20) / (W - 40))); draw(); } }
  cv.addEventListener('pointerdown', function (e) { if (cv.setPointerCapture) cv.setPointerCapture(e.pointerId); move(e); });
  cv.addEventListener('pointermove', function (e) { if (e.buttons || e.pointerType === 'touch') move(e); });
  function fetched(drive) {
    d = drive; seen = null; range = null; room();
    ft.className = 'ft data' + (d.partial ? ' pt' : '');
    ft.textContent = d.partial ? 'The unit is off. Only part of this drive was fetched.' : opt.saved ? 'A saved drive.' : 'Fetched. Works without the unit.';
    box.className = 'rp'; draw();
  }
  function say(text) { ld.textContent = text; }
  function close() { window.removeEventListener('resize', draw); box.remove(); if (opt.closed) opt.closed(); }
  window.addEventListener('resize', draw);
  if (d) fetched(d); else { room(); box.className = 'rp wait'; draw(); }
  return { drive: fetched, say: say, close: close, box: box };
}

var api = { RECORD: RECORD, unhex: unhex, summary: summary, name: name, short: short, more: more, lap: lap, Drive: Drive, force: force, file: file, restore: restore, show: show };
if (typeof module !== 'undefined' && module.exports) module.exports = api;
else root.Replay = api;
})(this);
