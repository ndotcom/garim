# SPDX-License-Identifier: GPL-3.0-or-later
"""The colour check of track B3's spike (see README.md beside it).

`tables` decodes the eight bar colours `spike_b3` writes under three
readings a browser may apply (BT.601 limited, BT.709 limited, BT.601 full
range), clamps each channel to 0..255, rounds, and prints the three 8x3
sets and `d`, the smallest of the three pairwise distances (the largest
per-channel difference between two sets on any bar). The tolerance is
floor(d/2) - 1, so a reading within it of one set cannot be within it of
another. It also prints each set's transferred set (what a browser that
also applies a transfer function would show: the BT.709 inverse OETF,
then the sRGB encoding, per channel, clamped and rounded), and as
`ambiguous` every pair of the six sets closer than twice the tolerance,
where a reading can be within the tolerance of both.

`verdict r,g,b r,g,b ... (8 triples)` takes a page's logged `bars` and
prints the signed residual against each of the six sets and one result:
the nearest set (largest channel distance over the bars) when it is
within the tolerance and the second nearest is strictly farther, named
`<set>` or `transfer applied to <set>`; else `no match` (a tie included).

`selftest` checks the verdict on each plain set, each transferred set and
the flat placeholder colour; exit status 1 if any case fails.

Formulae: ITU-R BT.601-7 (Kr 0.299, Kb 0.114) and ITU-R BT.709-6 (Kr
0.2126, Kb 0.0722); limited range Y' 16..235 and Cb, Cr 16..240, full
range 0..255. Python 3 standard library only.
"""

import math
import sys

# The tool's bars, Y' Cb Cr bytes (75 % bars, BT.601 limited): white,
# yellow, cyan, green, magenta, red, blue, black. `spike_b3`'s test holds
# the same constants.
BAR_BYTES = [
    (180, 128, 128),
    (162, 44, 142),
    (131, 156, 44),
    (112, 72, 58),
    (84, 184, 198),
    (65, 100, 212),
    (35, 212, 114),
    (16, 128, 128),
]
# The colour of the placeholder image the runs load (no channel below 60).
PLACEHOLDER = (242, 180, 114)
READINGS = [
    ("bt601_limited", 0.299, 0.114, False),
    ("bt709_limited", 0.2126, 0.0722, False),
    ("bt601_full", 0.299, 0.114, True),
]


def decode(ycbcr, kr, kb, full):
    y, cb, cr = ycbcr
    if full:
        luma, pb, pr = y / 255, (cb - 128) / 255, (cr - 128) / 255
    else:
        luma, pb, pr = (y - 16) / 219, (cb - 128) / 224, (cr - 128) / 224
    r = luma + 2 * (1 - kr) * pr
    b = luma + 2 * (1 - kb) * pb
    g = (luma - kr * r - kb * b) / (1 - kr - kb)
    return tuple(min(255, max(0, round(v * 255))) for v in (r, g, b))


def sets():
    return {
        name: [decode(bar, kr, kb, full) for bar in BAR_BYTES]
        for name, kr, kb, full in READINGS
    }


def distance(a, b):
    return max(abs(x - y) for p, q in zip(a, b) for x, y in zip(p, q))


def smallest_distance(all_sets):
    names = list(all_sets)
    return min(
        distance(all_sets[a], all_sets[b])
        for i, a in enumerate(names)
        for b in names[i + 1 :]
    )


def tolerance(all_sets):
    return math.floor(smallest_distance(all_sets) / 2) - 1


def residuals(bars, expected):
    return [tuple(x - y for x, y in zip(p, q)) for p, q in zip(bars, expected)]


def transfer(channel):
    """One 8-bit channel through the BT.709 inverse OETF (BT.709-6) and the
    sRGB encoding (IEC 61966-2-1), clamped and rounded."""
    v = channel / 255
    linear = v / 4.5 if v < 0.081 else ((v + 0.099) / 1.099) ** (1 / 0.45)
    if linear <= 0.0031308:
        encoded = 12.92 * linear
    else:
        encoded = 1.055 * linear ** (1 / 2.4) - 0.055
    return min(255, max(0, round(encoded * 255)))


def transferred(all_sets):
    return {
        name: [tuple(transfer(v) for v in bar) for bar in values]
        for name, values in all_sets.items()
    }


def six_sets(all_sets):
    """The plain and the transferred sets, keyed by their verdict."""
    six = dict(all_sets)
    six.update(
        (f"transfer applied to {name}", values)
        for name, values in transferred(all_sets).items()
    )
    return six


def label_of(verdict_name):
    prefix = "transfer applied to "
    if verdict_name.startswith(prefix):
        return verdict_name[len(prefix) :] + "_transferred"
    return verdict_name


def ambiguous_pairs(all_sets, limit):
    """Pairs of the six sets closer than twice the tolerance."""
    six = six_sets(all_sets)
    names = list(six)
    return [
        (label_of(a), label_of(b), distance(six[a], six[b]))
        for i, a in enumerate(names)
        for b in names[i + 1 :]
        if distance(six[a], six[b]) < 2 * limit
    ]


def residual_line(label, bars, expected):
    res = residuals(bars, expected)
    return f"residual {label} " + " ".join(",".join(map(str, r)) for r in res)


def verdict_of(bars):
    """The nearest of the six sets, if within the tolerance and strictly
    nearer than the second nearest; else `no match`. A value midway
    between a set and its own transfer (3 or 4 off, the two 7 apart) is
    decided by nearness alone."""
    all_sets = sets()
    limit = tolerance(all_sets)
    ranked = sorted((distance(bars, values), name) for name, values in six_sets(all_sets).items())
    (nearest, name), (second, _) = ranked[0], ranked[1]
    if nearest <= limit and nearest < second:
        return name
    return "no match"


def verdict(bars):
    all_sets = sets()
    lines = [residual_line(name, bars, values) for name, values in all_sets.items()]
    lines += [
        residual_line(f"{name}_transferred", bars, values)
        for name, values in transferred(all_sets).items()
    ]
    return lines + [f"verdict {verdict_of(bars)}"]


def selftest():
    all_sets = sets()
    cases = [(name, values, name) for name, values in all_sets.items()]
    cases += [
        (f"{name}_transferred", values, f"transfer applied to {name}")
        for name, values in transferred(all_sets).items()
    ]
    for shift, expected in [(3, "bt601_limited"), (4, "transfer applied to bt601_limited")]:
        bars = [
            tuple(v + shift if v > 100 else v for v in bar)
            for bar in all_sets["bt601_limited"]
        ]
        cases.append((f"bt601_limited_75_percent_plus_{shift}", bars, expected))
    cases.append(("placeholder", [PLACEHOLDER] * 8, "no match"))
    failed = 0
    for label, bars, expected in cases:
        got = verdict_of(bars)
        failed += got != expected
        result = "pass" if got == expected else "FAIL"
        print(f"selftest {label} {result} got={got!r} expected={expected!r}")
    print(f"selftest cases {len(cases)} failed {failed}")
    return 1 if failed else 0


def parse_bars(words):
    bars = [tuple(int(v) for v in word.split(",")) for word in words]
    if len(bars) != 8 or any(len(bar) != 3 for bar in bars):
        raise ValueError("verdict needs eight r,g,b triples")
    return bars


def main(argv):
    if argv[:1] == ["tables"] and len(argv) == 1:
        all_sets = sets()
        for name, values in all_sets.items():
            print(name + " " + " ".join(",".join(map(str, v)) for v in values))
        limit = tolerance(all_sets)
        print(f"d {smallest_distance(all_sets)} tolerance {limit}")
        for name, values in transferred(all_sets).items():
            print(f"{name}_transferred " + " ".join(",".join(map(str, v)) for v in values))
        for plain, moved, gap in ambiguous_pairs(all_sets, limit):
            print(f"ambiguous {plain} {moved} distance {gap} (under {2 * limit})")
        return 0
    if argv == ["selftest"]:
        return selftest()
    if argv[:1] == ["verdict"]:
        try:
            bars = parse_bars(argv[1:])
        except ValueError as error:
            print(f"colours.py: {error}", file=sys.stderr)
            return 2
        print("\n".join(verdict(bars)))
        return 0
    print("usage: colours.py tables | selftest | verdict <r,g,b x8>", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
