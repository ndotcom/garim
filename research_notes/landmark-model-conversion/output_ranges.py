# SPDX-License-Identifier: GPL-3.0-or-later
"""Presence (logit and sigmoid) and the third output's range per input set, from parity.py's JSON.
usage: output_ranges.py parity.json"""
import json, math, sys
rows = json.load(open(sys.argv[1]))
for kind in ('synthetic', 'face'):
    rs = [r for r in rows if r['kind'] == kind]
    lo = [r['pres_logit_ort'] for r in rs]; t = [r['tongue_ort'] for r in rs]
    p = [1 / (1 + math.exp(-v)) for v in lo]
    print(f'{kind}: n {len(rs)} | presence logit {min(lo):.5f} .. {max(lo):.5f} | probability {min(p):.6f} .. {max(p):.6f}'
          f' | third output {min(t):.6g} .. {max(t):.6g}')
