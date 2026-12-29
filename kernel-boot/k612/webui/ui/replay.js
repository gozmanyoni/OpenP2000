// SPDX-License-Identifier: GPL-2.0-only
// Copyright (C) 2026 Yoni Gozman
// OPENP2000-REPLAY: a drive of the drive recorder, replayed: what its bytes mean, four graphs
// with one cursor, the acceleration, and saving it. The saved file holds this same script,
// so nothing here may need the unit or anything else of the page.
// The bytes: research/drive-recorder-20261229.md, the fork's openp2000/drives.rs.
(function (root) {
'use strict';
var RECORD = 128, VALID = 1, BACKWARDS = 4, ENGINE = 8, G = 0.025 / 9.80665;
var DAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
var MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

function view(b) { return new DataView(b.buffer, b.byteOffset, b.byteLength); }
function unhex(s) { return Uint8Array.from((s.match(/../g) || []).map(function (h) { return parseInt(h, 16); })); }

/* a summary's bytes; null for what is not known */
function summary(b) {
  var v = view(b), u = function (i) { var x = v.getUint32(i, true); return x === 0xffffffff ? null : x; };
  var oil = v.getInt16(24, true), power = v.getUint16(26, true);
  return { id: u(0), start: u(4), seconds: u(8), metres: u(12), fuel: u(16), first: u(20),
           oil: oil === -32768 ? null : oil, power: power === 65535 ? null : power, peak: v.getUint16(28, true) / 100 };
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
function more(d) {
  var out = [];
  if (d.oil !== null) out.push('oil up to ' + d.oil + ' °C');
  if (d.power !== null) out.push('peak ' + d.power + ' hp est.');
  return out.concat('peak ' + d.peak.toFixed(2) + ' g').join(', ');
}

/* A drive: its summary's bytes, and room for each of its seconds; what never came is all zeros. */
function Drive(head) {
  this.head = head.slice(0, 32);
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
Drive.prototype.time = function (n) {
  var s = Math.floor(n / 10);
  return this.info.start !== null ? clock(this.info.start + s, true) : Math.floor(s / 3600) + ':' + two(Math.floor(s / 60) % 60) + ':' + two(s % 60);
};
Drive.prototype.csv = function () {
  var out = ['time_s,clock,speed_kmh,engine_rpm,pedal_percent,torque_nm,power_hp_est,accel_g,sideways_g,backwards,coolant_c,oil_c,outside_c,fuel_l,battery_v,warning'];
  var f = function (x, d) { return x === null ? '' : x.toFixed(d); };
  for (var n = 0; n < this.count(); n++) {
    var s = this.at(n);
    if (s) out.push([(n / 10).toFixed(1), this.time(n), f(s.speed, 1), f(s.rpm, 0), f(s.pedal, 0), f(s.torque, 1), f(s.power, 0), f(s.along, 3), f(s.across, 3),
                     s.backwards ? 1 : 0, f(s.coolant, 0), f(s.oil, 0), f(s.outside, 1), f(s.tank, 0), f(s.battery, 2), s.warning || ''].join(','));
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
  var cv = make(pg, 'canvas'), cx = cv.getContext('2d'), W = 0, place = 0.55, seen = null, lines = null;
  if (!opt.saved) make(pg, 'button', 'bk', '\u2039 Drives').addEventListener('click', close);
  make(pg, 'h1', '', name(info, opt.saved ? new Date(0) : undefined));
  make(pg, 'div', 'sm', short(info));
  ROWS.forEach(function (r, i) {
    make(pg, 'div', 'nm', r.name).style.top = 124 + 128 * i + 'px';
    r.el = make(pg, 'div', 'rd data'); r.el.style.top = 123 + 128 * i + 'px';
  });
  var g = make(pg, 'div', 'g data'), gw = make(pg, 'div', 'gw data');
  var sv = make(pg, 'button', 'sv data', 'Save to phone'), ck = make(pg, 'div', 'ck data'), ft = make(pg, 'div', 'ft data');
  var cs = make(pg, 'button', 'cs data', 'Save as a table (CSV)'), ld = make(pg, 'div', 'ld', 'Fetching the drive');
  if (opt.saved) sv.className += ' hide', sv.hidden = true, sv.style.display = 'none';
  function as(ext) { return 'drive-' + (info.start === null ? info.id : new Date(info.start * 1000).toISOString().slice(0, 16).replace(/[T:]/g, '-')) + ext; }
  sv.addEventListener('click', function () { if (d) save(file(d, opt.script, opt.style), 'text/html', as('.html')); });
  cs.addEventListener('click', function () { if (d) save(d.csv(), 'text/csv', as('.csv')); });

  function sample(x) { return Math.round(x / (W - 40) * (d.count() - 1)); }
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
      if (d) work();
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
  }
  function move(e) { if (d) { place = Math.min(1, Math.max(0, (e.clientX - pg.getBoundingClientRect().left - 20) / (W - 40))); draw(); } }
  cv.addEventListener('pointerdown', function (e) { if (cv.setPointerCapture) cv.setPointerCapture(e.pointerId); move(e); });
  cv.addEventListener('pointermove', function (e) { if (e.buttons || e.pointerType === 'touch') move(e); });
  function fetched(drive) {
    d = drive; seen = null;
    ft.className = 'ft data' + (d.partial ? ' pt' : '');
    ft.textContent = d.partial ? 'The unit is off. Only part of this drive was fetched.' : opt.saved ? 'A saved drive.' : 'Fetched. Works without the unit.';
    box.className = 'rp'; draw();
  }
  function say(text) { ld.textContent = text; }
  function close() { window.removeEventListener('resize', draw); box.remove(); if (opt.closed) opt.closed(); }
  window.addEventListener('resize', draw);
  if (d) fetched(d); else { box.className = 'rp wait'; draw(); }
  return { drive: fetched, say: say, close: close, box: box };
}

var api = { RECORD: RECORD, unhex: unhex, summary: summary, name: name, short: short, more: more, Drive: Drive, force: force, file: file, restore: restore, show: show };
if (typeof module !== 'undefined' && module.exports) module.exports = api;
else root.Replay = api;
})(this);
