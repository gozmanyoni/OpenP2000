#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
"""How exact a 0-100 can be through the MCU relay (../drive-recorder-20261229.md).

A made-up launch, 0-100 in 4.6 s. The car sends its speed every 0.1 s in steps of
0.1 km/h, the MCU looks every 0.1 s, and Linux gets it up to some 12 ms (sigma) late.
Compared: the time of arrival against the message's own count, and the start taken
as the last sample at rest against a line through the first two moving ones.
"""
import math
import random

T, K = 4.6, 1.6
FULL = 1 - math.exp(-K)


def speed(t):
    return 0 if t <= 0 else 100 * (1 - math.exp(-K * t / T)) / FULL


def when(v):
    return -T / K * math.log(1 - v / 100 * FULL)


def run(rng, count, line):
    start, first, look = 5 + rng.random(), rng.random() * .1, rng.random() * .1
    period = .1 * (1 + rng.uniform(-2e-4, 2e-4))
    car = [first + n * period + rng.gauss(0, .001) for n in range(140)]
    got, last, j = [], -1, 0
    for m in range(140):
        now = look + m * .1
        while j < len(car) and car[j] <= now:
            j += 1
        if j and j - 1 != last:
            last = j - 1
            got.append((last * .1 if count else now + abs(rng.gauss(0, .012)), round(speed(car[last] - start), 1)))

    def cross(v):
        return next(a[0] + (v - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) for a, b in zip(got, got[1:]) if a[1] < v <= b[1])

    if line:
        a, b = [g for g in got if g[1] > 0][:2]
        zero = a[0] - a[1] * (b[0] - a[0]) / (b[1] - a[1])
    else:
        zero = next(a[0] for a, b in zip(got, got[1:]) if a[1] == 0 < b[1])
    return cross(99.9) - zero - when(99.9), cross(99.9) - cross(50) - when(99.9) + when(50)


rng = random.Random(1)
for count in (False, True):
    for line in (False, True):
        runs = [run(rng, count, line) for _ in range(20000)]
        for at, name in enumerate(("0-100", "50-100")):
            e = sorted(r[at] for r in runs)
            print(f"{'count' if count else 'arrival':8}{'line' if line else 'last at rest':13}{name:7}"
                  f"mean {sum(e) / len(e):+.3f} s, 95 % from {e[500]:+.3f} to {e[-501]:+.3f} s")
