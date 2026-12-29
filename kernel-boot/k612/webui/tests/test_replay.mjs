// SPDX-License-Identifier: GPL-2.0-only
// Copyright (C) 2026 Yoni Gozman
// The replay of a drive: what the recorder's bytes mean, a fetch in parts, and the saved file.
// usage: node tests/test_replay.mjs
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';
import assert from 'node:assert/strict';
const require = createRequire(import.meta.url);
const R = require('../ui/replay.js');
let n = 0;
const ok = (name) => { n++; console.log('ok', n, name); };

const head = (o) => {
  const b = new Uint8Array(128), v = new DataView(b.buffer);
  const d = { id: 7, start: 1798480680, seconds: 3, metres: 31400, fuel: 4100, first: 0, oil: 101, power: 212, peak: 38, ...o };
  [d.id, d.start, d.seconds, d.metres, d.fuel, d.first].forEach((x, i) => v.setUint32(4 * i, x, true));
  v.setInt16(24, d.oil, true); v.setUint16(26, d.power, true); v.setUint16(28, d.peak, true);
  return b;
};
const second = (s, flags = 9) => {
  const b = new Uint8Array(128), v = new DataView(b.buffer);
  for (let i = 0; i < 10; i++) {
    v.setUint16(12 * i, 10 * s + i, true); v.setInt16(12 * i + 2, 40, true); v.setInt16(12 * i + 4, -80, true);
    v.setUint16(12 * i + 6, 3512, true); v.setInt16(12 * i + 8, 400, true); b[12 * i + 10] = 60; b[12 * i + 11] = flags;
  }
  b.set([48 + 92, 48 + 101, 105, 255], 120); v.setUint16(124, 1385, true);
  return b;
};
const reply = (h, ...s) => Uint8Array.from([h, ...s].flatMap((b) => [...b]));

const UNKNOWN = 0xffffffff, none = R.summary(head({ id: 12, start: UNKNOWN, fuel: UNKNOWN, oil: -32768, power: 65535 }));
assert.deepEqual([none.start, none.fuel, none.oil, none.power, none.peak], [null, null, null, null, 0.38]);
assert.equal(R.name(none), 'Drive 12');
assert.equal(R.short(none), '3 s, 31.4 km');
assert.equal(R.more(none), 'peak 0.38 g');
const start = Date.UTC(2026, 11, 28, 17, 58) / 1000, at = (h, m) => new Date(2026, 11, h, m);
const day = R.summary(head({ start, seconds: 2640 }));
assert.equal(R.name(day, at(28, 1)), 'Today, 17:58');
assert.equal(R.name(day, at(29, 23)), 'Yesterday, 17:58');
assert.equal(R.name(day, at(31, 1)), 'Mon 28 Dec, 17:58');
assert.equal(R.short(day), '44 min, 31.4 km, 4.1 L');
assert.equal(R.short(R.summary(head({ seconds: 5460, metres: 142300 }))), '1:31 h, 142 km, 4.1 L');
ok('a summary, its name and its figures');

let d = new R.Drive(reply(head({ start }), second(0)));
assert.equal(d.add(reply(head({ start }), second(0))), false);
assert.equal(d.next, 1);
assert.equal(d.add(reply(head({ start }), second(1), second(2), second(3))), true, 'one that goes on ends where it was opened');
const s = d.at(23);
assert.deepEqual([s.speed, s.rpm, s.torque, Math.round(s.power), s.pedal], [2.3, 3512, 200, 100, 60]);
assert.deepEqual([s.coolant, s.oil, s.outside, s.tank, s.battery, s.warning], [92, 101, 12.5, null, 13.85, null]);
assert.deepEqual([d.at(-1), d.at(30)], [null, null]);
assert.equal(d.time(23), '17:58:02');
ok('fetched in parts');

d = new R.Drive(head({ seconds: 4, first: 2 }));
assert.equal(d.add(reply(head({ first: 2, seconds: 4 }), second(2))), false);
assert.deepEqual([d.at(5), d.at(25).speed, d.at(35)], [null, 2.5, null]);
assert.equal(d.add(reply(head({ first: 2, seconds: 4 }))), true, 'no more came');
const quiet = new R.Drive(head({ seconds: 1 }));
quiet.add(reply(head({ seconds: 1 }), second(0, 1)));
assert.deepEqual([quiet.at(0).rpm, quiet.at(0).power, quiet.at(0).speed], [null, null, 0]);
ok('what is missing is missing');

const f = (along, across) => { const r = R.force({ along, across }); return [r.g.toFixed(2), r.x.toFixed(2), r.y.toFixed(2), r.words]; };
assert.deepEqual(f(0.3, 0.2), ['0.36', '0.20', '0.30', 'speeding up, turning right']);
assert.deepEqual(f(-0.9, -1.2), ['1.50', '-0.80', '-0.60', 'slowing down, turning left']);
assert.deepEqual(f(0.02, -0.03), ['0.04', '-0.03', '0.02', 'steady']);
ok('the circle: 1 g at its rim, beyond it the point stays there');

d = new R.Drive(head({ start, seconds: 3 }));
d.add(reply(head({ start }), second(0), second(1)));
d.partial = true;
const csv = d.csv().trim().split('\r\n');
assert.equal(csv.length, 21);
assert.equal(csv[1], '0.0,17:58:00,0.0,3512,60,200.0,100,0.102,-0.204,0,92,101,12.5,,13.85,');
assert(csv.every((l) => l.split(',').length === 16));
const script = readFileSync(new URL('../ui/replay.js', import.meta.url), 'utf8'), style = readFileSync(new URL('../ui/replay.css', import.meta.url), 'utf8');
const html = R.file(d, script, style);
const parts = [...html.matchAll(/<script>([\s\S]*?)<\/script>/g)].map((m) => m[1]);
assert.equal(parts.length, 2);
assert(!/(src|href)=|https?:/.test(html), 'it needs nothing from anywhere');
let shown = null;
const world = vm.createContext({ atob, Uint8Array, DataView, Math, Date });
vm.runInContext(parts[0], world);
world.Replay.show = (drive, opt) => { shown = { drive, opt }; };
vm.runInContext(parts[1], world);
assert.deepEqual([shown.drive.csv(), shown.drive.partial, shown.opt.saved], [d.csv(), true, true]);
ok('the table, and the saved file has the same drive');
