# SPDX-License-Identifier: GPL-3.0-or-later
"""Generate the mesh of a generic three-panel folded mask, draped on MediaPipe's canonical face.

The mask is the common folded shape: a MIDDLE panel across the nose, mouth and chin, an UPPER panel above it that
seals over the nose bridge and the cheeks, and a LOWER panel below it that folds in under the chin. Positions are in
the canonical face's frame in cm (x to the face's right as seen from the front, y up, z out of the face), as read from
`geometry_pipeline_metadata_landmarks.pbtxt`. The result is fully determined by the constants below and that file;
there is no randomness and no picture is read.

How the shape is made, in the order of this file:

1. The stand-in skin. The canonical face and an ellipsoid head behind it are rasterised onto a vertical cylinder
   (axis at z = ZC), holes filled, valleys closed and softened: the "closed skin", a radius per (angle, height).
   Below the chin a second ellipsoid (the head proxy) stands in for the underside of the jaw. The panels are kept
   off this stand-in by a gap.
2. The flat pattern. Each panel is cut from a flat sheet (cm; X across from the centre line, V up). The middle
   panel's top and bottom edges are its seams with the outer panels: a straight run with the centre rounded
   (`seam_sag`). Each outer panel's far edge runs level over the centre and down to the side (`far_edge`).
3. The middle panel worn. Every horizontal section of the middle panel is draped in its own plane round the closed
   skin: a round front, then the skin's convex outline offset outward (`section_heading`, `middle_table`). Lengths along the section
   are kept exactly (it is laid by its heading), so the panel is one sheet with no crease.
4. The outer panels worn. Along each seam the middle panel gives a frame (tangent, the direction into the middle,
   the middle's normal). Each outer panel is a fan of straight rulings ("columns"): welded flat on the middle up to
   an arc (the crease), then turned off the middle by a fold angle that varies across the face, with smooth bends:
   the nose clip's bend in the upper panel, its flank turned toward the cheek, its columns splayed outward near the
   centre (so the edge over the nose does not bunch into a tent), and a small pleat across the lower panel under the
   chin (its slack).
5. Seating. The whole mask is tilted back and placed in front of the face; the outer panels' bodies are then draped
   (a smoothed displacement, pushed out of the stand-in skin and their far edges pressed onto it), and every vertex
   is kept just outside the head proxy.
6. The exported grid. Steps 3 to 5 run on dense working grids: the outer panels' drape smooths in grid-index space,
   so their worn shape is defined on that grid (BODY_ROWS x BODY_COLS), and the middle panel, a lookup into its
   draped table, is sampled at its own dense grid. The mesh keeps a subset of those grid lines (`KEPT`): every kept
   vertex is a vertex of the dense surface, and the lines left out are those whose chords sag least, so the mesh
   lies within about 0.75 mm of the dense surface. Always kept: each panel's edges (the free edges, the side tab, the
   centre line), the lower panel's rows across the chin pleat, and the first TIED_COLS columns, which the three
   panels share so the middle panel's edges and the outer panels' first rows are sampled at the same X along the
   seams. A middle row and column are kept at the side of the upper seam: there the upper panel lies less than a
   millimetre behind the middle one, and a coarser middle panel would cut in front of it.
7. The weld. Over the first WELD_COLS columns (inside X_c, where the crease lies on the seam) the outer panel's first
   row IS the seam: it was built from the same point of the middle panel. The middle panel's edge takes those very
   values, so the two panels' seam vertices are identical and no sliver opens between their edges. Each panel keeps
   its own vertex there, with its own normal, because the seam is a fold.
8. Export. The middle, upper and lower panels, each mirrored to the -x side, each with its own vertices so the folds
   stay crisp; normals point away from the face (a vertex shared by a panel's two halves on the centre line takes
   their sum; nothing is summed across panels); tangents run along the rows.
9. The ear cords (`--rs` only). Four cords of CORD_N points, from tabs on the middle panel's side edges to anchors
   behind the ears, made as `maskgen.py` makes the dental mask's: the same constants, anchors and wrapping, its
   arithmetic copied here (this file imports nothing of `maskgen.py`); only the tabs are this mask's.

Output, either or both: `--out`, a binary file of the mesh (little-endian: u32 vertex count, u32 triangle count, then
positions, normals and tangents as float32 (n, 3) each, then triangles as u16 (m, 3)); `--rs`, the same numbers and the
ear cords as the Rust constants `crates/garim-render/src/three_panel_mask/mesh.rs`, each float written as the shortest
decimal that reads back as the same f32 (the rule of `maskgen.py`).

    python -I three_panel_maskgen.py --landmarks <geometry_pipeline_metadata_landmarks.pbtxt> --out <mask.bin>
    python -I three_panel_maskgen.py --landmarks <geometry_pipeline_metadata_landmarks.pbtxt> --rs <mesh.rs>
"""
import sys

OPENED = []


def _log_open(event, args):
    # Every file this process opens, other than Python's own modules, is listed at the end, so a reader can see that
    # only the landmark file is read and only the output is written.
    if event == 'open' and args and isinstance(args[0], str) and not args[0].endswith(('.py', '.pyc', '.so')):
        if args[0] not in OPENED:
            OPENED.append(args[0])


sys.addaudithook(_log_open)

import argparse  # noqa: E402
import hashlib  # noqa: E402
import math  # noqa: E402
import re  # noqa: E402

import numpy as np  # noqa: E402

# =====================================================================================================================
# Constants. Lengths in cm, angles in degrees unless named _RAD.
# =====================================================================================================================
LANDMARKS_SHA256 = '55ca7c4c7bf195673b9d12a1b5d49d4b9c82b5ade8fed4b565496590866e359d'   # MediaPipe's file at dd1d0716
CHIN_LANDMARK = 152

# The cylinder the closed skin is sampled on: axis vertical through z = ZC; angle TH0..TH1 (rad), height YG0..YG1.
ZC = -3.0
TH0, TH1, YG0, YG1, NG = -1.9, 1.9, -13.0, 6.0, 760
DTH, DY = (TH1 - TH0) / NG, (YG1 - YG0) / NG
HEAD_C, HEAD_R, HEAD_SHRINK = (0.0, 1.0, -4.5), (7.35, 10.0, 10.5), 0.97   # the skull behind the face mesh
NECK_R = 4.5                    # the closed skin below the jaw where nothing was rasterised (radius from the axis)
CLOSE_TH, CLOSE_Y = 2.0, 1.0    # valleys closed by an ellipse this wide (arc at radius 10) and this tall
SKIN_SMOOTH = 0.15              # the closed skin's final blur (sigma)
PROXY_C, PROXY_R = (0.0, -0.75, -2.5), (7.15, 11.5, 6.9)   # the head proxy: the jaw's underside below the chin

# The flat pattern (one half; X from the centre line to the side, V up; the upper seam's centre at V = 0).
HALF_WIDTH = 10.33              # L: half the folded width
MIDDLE_H = 7.25                 # the middle panel's height at the centre
MIDDLE_END_H = 4.6              # ... and at the side
SEAM_ROUND = 1.9                # w: the seams' centre kink rounded over +-w
UPPER_H, UPPER_END_H, UPPER_FLAT = 4.765, 1.9, 8.0    # upper panel: height at the centre, at the side, level width
LOWER_H, LOWER_END_H, LOWER_FLAT = 4.4, 1.9, 14.2   # lower panel: the same
CREASE_FROM, CREASE_TO = 2.2, 10.33   # the crease leaves the seam at X_c and reaches the side at X_n ...
CREASE_END_H = 1.9                    # ... this far from the seam (measured along the flat ruling)
CREASE_RAMP = 0.15                    # the crease's departure rounded over this fraction of its run
END_GAP = 0.06                  # the welded strip lies this far off the middle panel (three layers of cloth)
EDGE_CUT_DROP = 0.4             # upper panel's free edge lowered by this much ...
EDGE_CUT_IN, EDGE_CUT_OUT = (0.0, 1.5), (6.0, 8.0)   # ... rising over EDGE_CUT_IN, falling back over EDGE_CUT_OUT

# The worn shape.
UPPER_FOLD = ([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10], [142, 140, 137, 141, 148, 152, 162, 170, 176, 178, 178])
LOWER_FOLD = ([0, 2, 4, 6, 8, 10], [120, 116, 118, 135, 155, 175])   # body fold by |X| (0 lies on the middle)
CLIP_FROM_TOP = 1.85            # the nose clip's bend: this far below the upper free edge ...
CLIP_SPAN = 1.0                 # ... spread over this length of the column ...
CLIP_BEND = 60.0                # ... turning the column this much toward the face ...
CLIP_HALF, CLIP_FADE = 3.0, 6.0  # ... in full over |X| <= CLIP_HALF, fading to 0 over CLIP_FADE beyond
FLANK_BEND = 10.0               # the upper flank turned toward the cheek over its first FLANK_LEN of each column
FLANK_LEN = 0.5
FLANK_IN, FLANK_OUT = (2.0, 3.5), (8.5, 10.0)
SPLAY = 30.0                    # the upper columns turned outward ...
SPLAY_IN, SPLAY_OUT = (0.0, 1.5), (3.5, 6.0)   # ... by a window in X rising over SPLAY_IN and falling over SPLAY_OUT
PLEAT_THETA, PLEAT_SIGN = 80.0, -1.0   # the lower panel's pleat: the cloth turns away from the face by theta ...
PLEAT_AT, PLEAT_W = 1.2, 0.3           # ... centred PLEAT_AT from the seam, over PLEAT_W and back over the next
PLEAT_HALF, PLEAT_FADE = 2.5, 3.5      # full over |X| <= PLEAT_HALF, fading over PLEAT_FADE beyond

# The middle panel's sections draped on the face.
DRAPE_CENTRE_Z = -8.0           # rays to find the skin's outline leave this point (section frame, behind the face)
DRAPE_GAP = 0.4                 # the outline's offset outward
FRONT_R_TOP, FRONT_R_BOTTOM = 3.0, 7.0   # the round front's radius at the top, at the bottom (by depth squared)
HEADING_SIGMA = 1.0             # the heading along a section smoothed over this arc length ...
ACROSS_SIGMA = 1.5              # ... and across the sections over this height

# Seating.
TILT = 15.0                     # the whole mask turned back about x
FRONT_Y, FRONT_Z = -0.83, 7.92    # where the upper seam's centre goes
GAP = 0.32                      # the bodies kept this far outside the stand-in skin
PRESS_UPPER, PRESS_LOWER = 0.5, 1.0   # the far edges (two rows) pulled onto the skin by this fraction per round
DRAPE_WEIGHT = 0.5              # Laplacian weight of the draped displacement per round
DRAPE_ROUNDS = 2000
SETTLE_UPPER, SETTLE_LOWER = 20, 10   # the last rounds smooth only (no push): sharp single-point pushes settle
PIN_FROM = 7.0                  # body columns at X >= PIN_FROM lie behind the side tab and are held as built
CHIN_FILL = 0.7                 # lower panel: below the chin the closed skin fades into the proxy over this height

# The dense working grids (one half).
MIDDLE_COLS, MIDDLE_ROWS = 27, 14   # the middle panel's column step is HALF_WIDTH / (MIDDLE_COLS - 1) beyond TIE_X
SEAM_SAMPLES = 4001
BODY_COLS, BODY_ROWS = 40, 16
SECTION_SAMPLES, SECTION_HEIGHTS = 4001, 33
TIE_X = 4.0                     # the three panels share their columns up to this flat X ...
TIED_COLS = 10                  # ... which is the outer panels' first ten columns
WELD_COLS = 6                   # the columns inside CREASE_FROM, where the outer panel's first row is the seam

# The exported grid: the dense grid lines each panel keeps (indices into the dense rows and columns; the middle
# panel's rows run from the lower seam to the upper, the outer panels' from the crease to the free edge).
KEPT = dict(
    middle=dict(rows=[0, 4, 7, 9, 13], cols=[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 15, 19, 22, 24, 26]),
    upper=dict(rows=[0, 4, 6, 8, 9, 10, 13, 15],
               cols=[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 15, 16, 17, 19, 22, 26, 29, 39]),
    lower=dict(rows=[0, 3, 4, 5, 6, 7, 8, 9, 15], cols=[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 13, 17, 19, 23, 39]),
)


def smooth01(u):
    u = np.clip(u, 0.0, 1.0)
    return u * u * (3 - 2 * u)


def window(x, rise, fall):
    """1 between the rise and the fall, 0 outside, smoothstep on each side (x is |X| in the flat)."""
    return smooth01((x - rise[0]) / (rise[1] - rise[0])) * (1 - smooth01((x - fall[0]) / (fall[1] - fall[0])))


# =====================================================================================================================
# 1. The stand-in skin
# =====================================================================================================================
def load_landmarks(path):
    """The canonical face's 468 vertices (cm) and 898 triangles."""
    with open(path, 'rb') as f:
        raw = f.read()
    sha = hashlib.sha256(raw).hexdigest()
    if sha != LANDMARKS_SHA256:
        sys.exit(f'{path}: SHA-256 {sha}, expected {LANDMARKS_SHA256}')
    txt = raw.decode('utf-8')
    vb = np.array([float(v) for v in re.findall(r'vertex_buffer:\s*([-0-9.eE+]+)', txt)])
    ib = np.array([int(v) for v in re.findall(r'index_buffer:\s*(\d+)', txt)])
    assert vb.size == 468 * 5 and ib.size == 898 * 3, (vb.size, ib.size)
    return vb.reshape(468, 5)[:, :3].copy(), ib.reshape(-1, 3)


def head_ellipsoid(nu=36, nv=18):
    th, ph = np.meshgrid(np.linspace(0, 2 * np.pi, nu, endpoint=False), np.linspace(0.05, np.pi - 0.05, nv))
    P = np.stack([np.sin(ph) * np.cos(th), np.cos(ph), np.sin(ph) * np.sin(th)], -1).reshape(-1, 3)
    P = np.asarray(HEAD_C) + HEAD_SHRINK * np.asarray(HEAD_R) * P
    tris = []
    for j in range(nv - 1):
        for i in range(nu):
            a, b, c, d = j * nu + i, j * nu + (i + 1) % nu, (j + 1) * nu + i, (j + 1) * nu + (i + 1) % nu
            tris += [[a, b, c], [b, d, c]]
    return P, np.array(tris)


def zbuffer(V2, z, tris, w, h):
    """The largest z of the triangles covering each pixel centre (x + 0.5, y + 0.5), edges included; -1e9 where
    none. Triangles are expanded to the pixels of their boxes in chunks of about four million."""
    zb = np.full((h, w), -1e9)
    best = np.full(h * w, -np.inf)
    p = V2[tris]
    lo = np.clip(np.floor(p.min(1)).astype(np.int64), 0, [w - 1, h - 1])
    hi = np.clip(np.ceil(p.max(1)).astype(np.int64), 0, [w - 1, h - 1])
    vis = (p.max(1) >= 0).all(1) & (p[:, :, 0].min(1) <= w - 1) & (p[:, :, 1].min(1) <= h - 1)
    cnt = np.where(vis, (hi[:, 0] - lo[:, 0] + 1) * (hi[:, 1] - lo[:, 1] + 1), 0)
    for chunk in np.array_split(np.arange(len(tris)), max(1, int(cnt.sum() // 4_000_000) + 1)):
        c = cnt[chunk]
        t = np.repeat(chunk, c)
        loc = np.arange(c.sum()) - np.repeat(np.cumsum(c) - c, c)
        bw = (hi[t, 0] - lo[t, 0] + 1)
        xs = lo[t, 0] + loc % bw
        ys = lo[t, 1] + loc // bw
        a, b, cc = p[t, 0], p[t, 1], p[t, 2]
        den = (b[:, 1] - cc[:, 1]) * (a[:, 0] - cc[:, 0]) + (cc[:, 0] - b[:, 0]) * (a[:, 1] - cc[:, 1])
        ok = np.abs(den) >= 1e-9
        den = np.where(ok, den, 1.0)
        dx, dy = xs + 0.5 - cc[:, 0], ys + 0.5 - cc[:, 1]
        l1 = ((b[:, 1] - cc[:, 1]) * dx + (cc[:, 0] - b[:, 0]) * dy) / den
        l2 = ((cc[:, 1] - a[:, 1]) * dx + (a[:, 0] - cc[:, 0]) * dy) / den
        l3 = 1 - l1 - l2
        keep = ok & (l1 >= -1e-4) & (l2 >= -1e-4) & (l3 >= -1e-4)
        t, xs, ys = t[keep], xs[keep], ys[keep]
        L = np.stack([l1[keep], l2[keep], l3[keep]], 1)
        zz = (z[tris[t]] * L).sum(1)
        pix = ys * w + xs
        o = np.lexsort((np.arange(len(zz)), zz, pix))
        pix, zz = pix[o], zz[o]
        last = np.r_[pix[1:] != pix[:-1], True]
        pix, zz = pix[last], zz[last]
        win = zz >= best[pix]
        best[pix[win]] = zz[win]
    hit = np.isfinite(best)
    zb.ravel()[hit] = best[hit]
    return zb


def to_cyl(P):
    return np.arctan2(P[:, 0], P[:, 2] - ZC), P[:, 1], np.hypot(P[:, 0], P[:, 2] - ZC)


def from_cyl(th, y, r):
    return np.stack([r * np.sin(th), y, ZC + r * np.cos(th)], 1)


def radius_map(P, tris):
    """The mesh's largest radius from the axis per cylinder cell (-1 where it does not reach); only triangles in
    front of the axis and within the grid's angles count."""
    th, y, r = to_cyl(P)
    keep = (np.abs(th[tris]) < 1.85).all(1) & ((P[tris, 2] - ZC) > 0).all(1)
    zb = zbuffer(np.c_[(th - TH0) / DTH, (YG1 - y) / DY], r, tris[keep], NG, NG)
    return np.where(zb < -1e8, -1.0, zb)


def ellipse_element(w, h):
    r, c = h // 2, w // 2
    se = np.zeros((h, w), bool)
    for i in range(h):
        dy = i - r
        if abs(dy) <= r:
            dx = int(round(c * math.sqrt((r * r - dy * dy) / (r * r)))) if r else c
            se[i, max(c - dx, 0):min(c + dx + 1, w)] = True
    return se


def morph(a, se, op):
    """Grey dilation ('max') or erosion ('min') by the boolean element se; outside the image does not count."""
    h, w = se.shape
    ry, rx = h // 2, w // 2
    fill = -np.inf if op == 'max' else np.inf
    p = np.pad(a.astype(np.float64), ((ry, ry), (rx, rx)), constant_values=fill)
    out = np.full(a.shape, fill)
    f = np.maximum if op == 'max' else np.minimum
    for i, j in zip(*np.nonzero(se)):
        out = f(out, p[i:i + a.shape[0], j:j + a.shape[1]])
    return out


def blur_axis(a, sigma, axis):
    """Gaussian blur along one axis (sigma in samples, 4 sigma each side), mirrored border."""
    n = int(round(sigma * 8 + 1)) | 1
    x = np.arange(-(n // 2), n // 2 + 1, dtype=np.float64)
    k = np.exp(-x * x / (2 * sigma * sigma))
    k = k / k.sum()
    r = len(k) // 2
    pad = [(0, 0)] * a.ndim
    pad[axis] = (r, r)
    p = np.pad(a, pad, mode='reflect')
    out = np.zeros(a.shape, np.float64)
    for i, wk in enumerate(k):
        sl = [slice(None)] * a.ndim
        sl[axis] = slice(i, i + a.shape[axis])
        out += wk * p[tuple(sl)]
    return out


def closed_skin(face_P, face_T):
    """The radius of the stand-in skin over the cylinder grid: face and skull, holes filled, a neck below the jaw,
    valleys (beside the nose, under the lip) closed, softened. A cloth lies across such valleys, it does not dip in."""
    HP, HI = head_ellipsoid()
    R = np.maximum(radius_map(face_P, face_T), radius_map(HP, HI))
    for _ in range(40):
        hole = R < 0
        if not hole.any():
            break
        R = np.where(hole, morph(R, np.ones((3, 3), bool), 'max'), R)
    R = np.where(R < 0, NECK_R, R)
    se = ellipse_element(int(CLOSE_TH / 10.0 / DTH) | 1, int(CLOSE_Y / DY) | 1)
    R = morph(morph(R, se, 'max'), se, 'min')
    R = np.asarray(R, np.float64)
    R = blur_axis(R, SKIN_SMOOTH / 10.0 / DTH, 1)
    return blur_axis(R, SKIN_SMOOTH / DY, 0)


class StandIn:
    """The obstacle the panels are kept off: the closed skin or the head proxy, whichever is further out."""

    def __init__(self, face_P, face_T):
        self.skin = closed_skin(face_P, face_T)
        self.chin_y = float(face_P[CHIN_LANDMARK][1])

    def skin_radius(self, th, y):
        """The closed skin sampled bilinearly (cell centres at integers; the edge repeats outside)."""
        img = self.skin
        h, w = img.shape[:2]
        x = np.clip(np.asarray((np.asarray(th) - TH0) / DTH - 0.5, np.float64), 0, w - 1)
        yy = np.clip(np.asarray((YG1 - np.asarray(y)) / DY - 0.5, np.float64), 0, h - 1)
        x0 = np.minimum(np.floor(x).astype(np.int64), w - 2)
        y0 = np.minimum(np.floor(yy).astype(np.int64), h - 2)
        fx, fy = x - x0, yy - y0
        return ((img[y0, x0] * (1 - fx) + img[y0, x0 + 1] * fx) * (1 - fy)
                + (img[y0 + 1, x0] * (1 - fx) + img[y0 + 1, x0 + 1] * fx) * fy)

    @staticmethod
    def proxy_radius(th, y):
        """Distance from the axis to the head proxy along the ray at angle th and height y; 0 where it misses."""
        C, R = np.array(PROXY_C), np.array(PROXY_R)
        D = np.stack([np.sin(th), np.zeros_like(th), np.cos(th)], 1) / R
        A = (np.stack([np.zeros_like(th), y, np.full_like(th, ZC)], 1) - C) / R
        a, b, c = (D * D).sum(1), 2 * (A * D).sum(1), (A * A).sum(1) - 1
        disc = b * b - 4 * a * c
        return np.where(disc > 0, (-b + np.sqrt(np.maximum(disc, 0))) / (2 * a), 0.0)

    def base_radius(self, th, y):
        return np.maximum(self.skin_radius(th, y), self.proxy_radius(th, y))

    def radius(self, th, y, lower):
        """For the lower panel, below the chin the closed skin is a made-up neck going straight down; the proxy
        stands in there, with the closed skin fading into it over CHIN_FILL (a chamfer, not a square shelf the
        pressed edge would ride). The obstacle only grows by this, so no face point comes through."""
        r = self.base_radius(th, y)
        if not lower:
            return r
        r = np.where(y < self.chin_y, self.proxy_radius(th, y), r)
        y = np.asarray(y, float)
        k = smooth01((y - (self.chin_y - CHIN_FILL)) / CHIN_FILL)
        return np.where(y < self.chin_y, np.maximum(r, r + (self.base_radius(th, y) - r) * k), r)


def tilt_matrix(deg):
    a = -np.radians(deg)
    return np.array([[1, 0, 0], [0, np.cos(a), np.sin(a)], [0, -np.sin(a), np.cos(a)]])


SEAT_R, SEAT_T = tilt_matrix(TILT), np.array([0.0, FRONT_Y, FRONT_Z])


# =====================================================================================================================
# 2. The flat pattern
# =====================================================================================================================
def seam_slope_scale():
    """The seams fall (MIDDLE_H - MIDDLE_END_H) / 2 from the centre to the side along s (sqrt(X^2 + w^2) - w)."""
    d = (MIDDLE_H - MIDDLE_END_H) / 2
    return d / (np.sqrt(HALF_WIDTH ** 2 + SEAM_ROUND ** 2) - SEAM_ROUND)


def seam_sag(X):
    """How far the seam lies from the panel's centre line edge at X (the same for both seams)."""
    X = np.asarray(X, float)
    return seam_slope_scale() * (np.sqrt(X ** 2 + SEAM_ROUND ** 2) - SEAM_ROUND)


def seam_slope(X):
    return seam_slope_scale() * X / np.sqrt(X ** 2 + SEAM_ROUND ** 2)


def far_edge(name, X):
    """The outer panel's free edge in its own flat frame (seam centre at (0, 0), panel toward +V). The upper edge is
    cut lower between the centre and the side: splaying the columns outward carries the tall central ones outward,
    which would stand the front outline above the line from the centre to the side."""
    h, e, flat = (UPPER_H, UPPER_END_H, UPPER_FLAT) if name == 'upper' else (LOWER_H, LOWER_END_H, LOWER_FLAT)
    ye = seam_sag(HALF_WIDTH) + e
    edge = np.interp(X, [0, flat / 2, HALF_WIDTH], [h, h, ye])
    if name != 'upper':
        return edge
    X = np.abs(np.asarray(X, float))
    return edge - EDGE_CUT_DROP * smooth01((X - EDGE_CUT_IN[0]) / (EDGE_CUT_IN[1] - EDGE_CUT_IN[0])) * (
        1 - smooth01((X - EDGE_CUT_OUT[0]) / (EDGE_CUT_OUT[1] - EDGE_CUT_OUT[0])))


def crease_depth(X):
    """How far the crease lies from the seam along the flat ruling at X: 0 inside X_c, then a rounded ramp (no kink
    where it leaves the seam) to CREASE_END_H at the side."""
    if X <= CREASE_FROM:
        return 0.0
    t = min((X - CREASE_FROM) / (CREASE_TO - CREASE_FROM), 1.0)
    w = CREASE_RAMP
    s = (np.sqrt(t * t + w * w) - w) / (np.sqrt(1 + w * w) - w)
    return float(CREASE_END_H * s)


# =====================================================================================================================
# 3. The middle panel worn: each horizontal section draped round the closed skin
# =====================================================================================================================
def convex_hull(P):
    """Monotone chain (Andrew 1979) over 2D points."""
    P = sorted(map(tuple, P))

    def half(Q):
        h = []
        for q in Q:
            while len(h) >= 2 and (h[-1][0] - h[-2][0]) * (q[1] - h[-2][1]) - (h[-1][1] - h[-2][1]) * (q[0] - h[-2][0]) >= 0:
                h.pop()
            h.append(q)
        return h
    return np.array(half(P)[:-1] + half(P[::-1])[:-1])


def gauss_smooth(a, sig, ds, axis=-1, odd_start=False):
    """Gaussian smoothing along one axis (sigma in the axis' units, samples ds apart); the end repeats, or with
    odd_start the start is continued as the point mirror (the heading's centre is an odd function's zero)."""
    k = np.arange(-int(3 * sig / ds) - 1, int(3 * sig / ds) + 2) * ds
    k = np.exp(-0.5 * (k / sig) ** 2)
    k /= k.sum()
    pad = len(k) // 2
    a = np.moveaxis(a, axis, -1)
    head = 2 * a[..., :1] - a[..., pad:0:-1] if odd_start else np.repeat(a[..., :1], pad, -1)
    ap = np.concatenate([head, a, np.repeat(a[..., -1:], pad, -1)], -1)
    out = np.apply_along_axis(lambda r: np.convolve(r, k, 'valid'), -1, ap)
    return np.moveaxis(out, -1, axis)


def by_arc(C, n):
    """C resampled at n points equally spaced along its length."""
    s = np.r_[0, np.cumsum(np.linalg.norm(np.diff(C, axis=0), axis=1))]
    u = np.linspace(0, s[-1], n)
    return np.c_[np.interp(u, s, C[:, 0]), np.interp(u, s, C[:, 1])]


def by_angle(C, zc):
    return C[np.argsort(np.arctan2(C[:, 0], C[:, 1] - zc))]


def skin_outline(stand_in, V):
    """The stand-in skin's outline (+x half) in the section at height V of the seated middle panel, section frame
    (x across, z forward): per ray from (0, DRAPE_CENTRE_Z), the farthest sample inside the stand-in."""
    zc = DRAPE_CENTRE_Z
    phi = np.radians(np.linspace(0, 125, 251))
    rs = np.linspace(0, 13, 1301)
    loc = np.stack(np.broadcast_arrays(rs[None] * np.sin(phi)[:, None], V, zc + rs[None] * np.cos(phi)[:, None]), -1)
    w = loc.reshape(-1, 3) @ SEAT_R.T + SEAT_T
    th, y, rr = to_cyl(w)
    inside = (rr < stand_in.radius(th, y, True)).reshape(loc.shape[:2])
    last = np.where(inside.any(1), inside.shape[1] - 1 - np.argmax(inside[:, ::-1], 1), 0)
    return np.c_[rs[last] * np.sin(phi), zc + rs[last] * np.cos(phi)]


def offset_hull(pts):
    """The outline's convex hull (bridging the nose and the valleys beside it), offset outward by DRAPE_GAP, and
    that offset's own hull (no loops at the corners); +x half, ordered from the front round to the side."""
    zc = DRAPE_CENTRE_Z
    H = convex_hull(np.r_[pts, pts * [-1, 1], [[0.0, zc]]])
    H = by_angle(H[H[:, 1] > zc + 0.5], zc)
    C = by_arc(H, 3000)
    C = C[C[:, 0] >= 0]
    T = np.gradient(C, axis=0)
    T /= np.linalg.norm(T, axis=1, keepdims=True)
    Nn = np.c_[-T[:, 1], T[:, 0]]
    Nn *= np.sign((Nn * (C - [0, zc])).sum(1))[:, None]
    C = C + DRAPE_GAP * Nn
    C = convex_hull(np.r_[C, C * [-1, 1], [[0.0, zc]]])
    C = by_angle(C[(C[:, 1] > zc + 0.5) & (C[:, 0] >= 0)], zc)
    return by_arc(C, 2000)


def front_radius(V):
    """The round front's radius: FRONT_R_TOP at the top, FRONT_R_BOTTOM at the bottom, by the square of the depth
    (the top keeps its value longer: the nose needs the tight front, the chin a broad one)."""
    w = float(np.clip(-V / MIDDLE_H, 0, 1)) ** 2
    return (1 - w) * FRONT_R_TOP + w * FRONT_R_BOTTOM


def section_heading(stand_in, V):
    """The heading (rad, turning back from level) along the section at height V, at SECTION_SAMPLES arc lengths
    over the half width: a round front from the section's own front point (local z = 0, level) until it meets the
    offset hull, then the hull."""
    zc = DRAPE_CENTRE_Z
    C = offset_hull(skin_outline(stand_in, V))
    r0 = front_radius(V)
    ang = np.linspace(0, np.pi * 0.75, 3000)
    A = np.c_[r0 * np.sin(ang), -r0 * (1 - np.cos(ang))]
    po = np.arctan2(C[:, 0], C[:, 1] - zc)
    ro = np.hypot(C[:, 0], C[:, 1] - zc)
    pa = np.arctan2(A[:, 0], A[:, 1] - zc)
    ra = np.hypot(A[:, 0], A[:, 1] - zc)
    inside = ra <= np.interp(pa, po, ro)
    k = int(np.argmax(inside)) if inside.any() else len(A) - 1
    C = np.r_[A[:k + 1], C[po > pa[k]]]
    keep = np.r_[True, np.linalg.norm(np.diff(C, axis=0), axis=1) > 1e-4]   # zero-length steps have no heading
    C = C[keep]
    s = np.r_[0, np.cumsum(np.linalg.norm(np.diff(C, axis=0), axis=1))]
    hd = np.unwrap(np.arctan2(-np.diff(C[:, 1]), np.diff(C[:, 0])))
    sg = section_arcs()
    th_s = np.interp(sg, 0.5 * (s[1:] + s[:-1]), hd)
    th_s = gauss_smooth(th_s - th_s[0], HEADING_SIGMA, sg[1] - sg[0], odd_start=True)
    return th_s - th_s[0]


def section_arcs():
    return np.linspace(0, HALF_WIDTH * 1.001, SECTION_SAMPLES)


def middle_table(stand_in):
    """The draped sections as a table over (height V, arc length s): local (x, z). The headings are smoothed across
    the height before they are integrated, so neighbouring sections do not part; lengths along each section are kept
    exactly by laying it from its heading."""
    Vs = np.linspace(0.6, -MIDDLE_H - 0.6, SECTION_HEIGHTS)
    TH = np.array([section_heading(stand_in, v) for v in Vs])
    sg = section_arcs()
    TH = gauss_smooth(TH, ACROSS_SIGMA, abs(Vs[1] - Vs[0]), axis=0)
    ds = np.diff(sg)[None]
    x = np.c_[np.zeros(len(Vs)), np.cumsum(0.5 * (np.cos(TH[:, 1:]) + np.cos(TH[:, :-1])) * ds, 1)]
    z = np.c_[np.zeros(len(Vs)), np.cumsum(-0.5 * (np.sin(TH[:, 1:]) + np.sin(TH[:, :-1])) * ds, 1)]
    return Vs[::-1], sg, np.stack([x, z], 1)[::-1]


def middle_map(table, X, V):
    """A point (X, V) of the middle panel's flat pattern on the worn panel (mask frame), bilinear in the table."""
    Vl, s_, tab = table
    X, V = np.asarray(X, float), np.asarray(V, float)
    shp = np.broadcast(X, V).shape
    X, V = np.broadcast_to(X, shp), np.broadcast_to(V, shp)
    a = np.abs(X).ravel()
    vv = np.clip(V.ravel(), Vl[0], Vl[-1])
    i = np.clip(np.searchsorted(Vl, vv) - 1, 0, len(Vl) - 2)
    w = (vv - Vl[i]) / (Vl[i + 1] - Vl[i])
    j = np.clip(np.searchsorted(s_, a) - 1, 0, len(s_) - 2)
    u = (a - s_[j]) / (s_[j + 1] - s_[j])

    def bil(k):
        T = tab[:, k]
        return (1 - w) * ((1 - u) * T[i, j] + u * T[i, j + 1]) + w * ((1 - u) * T[i + 1, j] + u * T[i + 1, j + 1])
    out = np.stack([np.sign(X).ravel() * bil(0), V.ravel(), bil(1)], -1)
    return out.reshape(shp + (3,))


def middle_columns(seam_x):
    """The middle panel's dense columns (flat X): the outer panels' first TIED_COLS columns, each at its seam-frame
    sample `seam_x` (the X at which the outer panel's first row was built), then even steps to the side."""
    step = HALF_WIDTH / (MIDDLE_COLS - 1)
    x0 = seam_x[TIED_COLS - 1]
    n_out = int(round((HALF_WIDTH - x0) / step))
    return np.r_[seam_x[:TIED_COLS], np.linspace(x0, HALF_WIDTH, n_out + 1)[1:]]


def middle_panel(table, X):
    """The middle panel's dense grid (+x half) at columns X, worn (mask frame, before seating): MIDDLE_ROWS rows
    evenly from the lower seam to the upper."""
    Vt = -seam_sag(X)
    Vb = -MIDDLE_H - Vt
    a = np.linspace(0, 1, MIDDLE_ROWS)[:, None]
    V2 = Vb[None] + a * (Vt - Vb)[None]
    X2 = np.broadcast_to(X[None], V2.shape)
    return middle_map(table, X2, V2)


# =====================================================================================================================
# 4. The outer panels worn
# =====================================================================================================================
def seam_frames(table, name):
    """Along the whole seam: its point S on the worn middle, unit tangent T, U_m in the middle's tangent plane
    across the seam into the middle, N_f the middle's normal toward the face. Derivatives are taken numerically."""
    X = np.linspace(-HALF_WIDTH, HALF_WIDTH, SEAM_SAMPLES)
    V = -seam_sag(X) if name == 'upper' else -MIDDLE_H + seam_sag(X)
    S = middle_map(table, X, V)
    S1 = np.gradient(S, X, axis=0)
    v = np.linalg.norm(S1, axis=1)
    T = S1 / v[:, None]
    e = 1e-4
    PX = (middle_map(table, X + e, V) - middle_map(table, X - e, V)) / (2 * e)
    PV = (middle_map(table, X, V + 0.05) - middle_map(table, X, V - 0.05)) / 0.1
    Nf = -np.cross(PX, PV)
    Nf /= np.linalg.norm(Nf, axis=1)[:, None]
    Um = np.cross(Nf, T)
    want = -1.0 if name == 'upper' else 1.0
    Um *= np.sign(Um[:, 1] * want)[:, None]
    return dict(X=X, S=S, T=T, Um=Um, Nf=Nf)


def crease_point(f, name, Xi):
    """The crease at flat X on the middle's face side: from the seam along the welded strip's ruling (the outer
    panel's vertical laid flat on the middle, at the seam's flat angle b), END_GAP off the middle where the strip is
    full depth. Returns the point and the seam frame there."""
    j = int(np.argmin(np.abs(f['X'] - Xi)))
    S, T, Um, Nf = f['S'][j], f['T'][j], f['Um'][j], f['Nf'][j]
    tf = np.array([1.0, float(seam_slope(Xi))])
    tf /= np.linalg.norm(tf)
    b = np.pi / 2 - np.arctan2(tf[1], tf[0])
    h = min(crease_depth(Xi), float(far_edge(name, Xi) - seam_sag(Xi)))
    re = np.cos(b) * T + np.sin(b) * Um
    gap = END_GAP * min(h / 0.3, 1.0)
    return S + h * re + gap * Nf, Um, Nf, h


def body_fold(name, X):
    kx, kv = UPPER_FOLD if name == 'upper' else LOWER_FOLD
    return np.radians(np.interp(np.abs(X), kx, kv))


def column_bends(name, Xi, ts, L):
    """The bend (rad, toward the face) along a column at distances ts from the crease, of length L."""
    if name == 'lower':
        return np.zeros_like(ts) + pleat(Xi, ts)   # + 0.0 turns -0.0 into 0.0, as the sum of bends does
    tw = L - CLIP_FROM_TOP
    u = np.clip((ts - (tw - CLIP_SPAN / 2)) / CLIP_SPAN, 0, 1)
    clip = float(np.clip(1 - (abs(Xi) - CLIP_HALF) / CLIP_FADE, 0, 1))
    ph = np.radians(CLIP_BEND) * clip * u * u * (3 - 2 * u)
    fl = FLANK_LEN * L
    u = np.clip(ts / max(fl, 1e-6), 0, 1)
    s = lambda q: np.clip(q, 0, 1) ** 2 * (3 - 2 * np.clip(q, 0, 1))
    flank = float(s((abs(Xi) - FLANK_IN[0]) / (FLANK_IN[1] - FLANK_IN[0]))
                  * (1 - s((abs(Xi) - FLANK_OUT[0]) / (FLANK_OUT[1] - FLANK_OUT[0]))))
    return ph + np.radians(FLANK_BEND) * flank * u * u * (3 - 2 * u)


def pleat(Xi, ts):
    """The lower panel's pleat: across the middle width the cloth turns away from the face by PLEAT_THETA over
    PLEAT_W and back over the next PLEAT_W, a ridge across the width that takes up the chin's slack."""
    k = float(np.clip(1 - (abs(Xi) - PLEAT_HALF) / PLEAT_FADE, 0, 1))
    k = k * k * (3 - 2 * k)
    s = lambda u: np.clip(u, 0, 1) ** 2 * (3 - 2 * np.clip(u, 0, 1))
    c, w = PLEAT_AT, PLEAT_W
    g = s((ts - (c - w)) / (0.3 * w)) - 2 * s((ts - c + 0.15 * w) / (0.3 * w)) + s((ts - (c + w) + 0.3 * w) / (0.3 * w))
    return PLEAT_SIGN * np.radians(PLEAT_THETA) * k * g


def column_samples(name, Xi, L, nr):
    """Where the column's nr grid rows lie along it. In the lower panel's middle width the rows gather at the pleat
    so its ridge is drawn."""
    t = np.linspace(0, L, nr)
    if name == 'lower' and L > PLEAT_AT + PLEAT_W + 0.6:
        c, w = PLEAT_AT, PLEAT_W
        a, b = max(c - w - 0.1, 0.05), min(c + w + 0.1, L - 0.2)
        k = 7
        tg = np.r_[np.linspace(0, a, 4)[:-1], np.linspace(a, b, k), np.linspace(b, L, nr - 3 - k + 1)[1:]]
        kw = float(np.clip(1 - (abs(Xi) - PLEAT_HALF) / PLEAT_FADE, 0, 1))
        kw = kw * kw * (3 - 2 * kw)
        t = (1 - kw) * t + kw * tg
    return t


def body_column(f, name, Xi, nr):
    """One column of an outer panel's body at flat X = Xi: worn points (nr x 3) and flat points (nr x 2).

    The body folds about the crease, not about the seam: the crease's 3D tangent Tc, Uc across it in the middle's
    tangent plane, and the column's direction D = cos(beta) Tc + sin(beta) (cos(phi) Uc + sin(phi) Nf), beta the
    angle between the column and the crease in the flat, phi the body fold (0 = lying on the middle). The column is
    then bent toward the face along its length (column_bends) and integrated, so its length is kept."""
    dx = 0.02
    Q, Um, Nf, h = crease_point(f, name, Xi)
    Qa = crease_point(f, name, max(Xi - dx, 0.0))[0]
    Qb = crease_point(f, name, Xi + dx)[0]
    Tc = Qb - Qa
    if Xi < dx:
        Tc = Qb - Qa * [-1, 1, 1]   # across the centre line: the mirror point
    Tc /= np.linalg.norm(Tc)
    Uc = np.cross(Nf, Tc)
    Uc /= np.linalg.norm(Uc)
    if Uc @ Um < 0:
        Uc = -Uc
    yc = lambda x: float(seam_sag(x)) + crease_depth(x)
    cp = (yc(Xi + dx) - yc(max(Xi - dx, 0.0))) / (Xi + dx - max(Xi - dx, 0.0))
    beta = np.arctan2(1.0, cp)
    phi = float(body_fold(name, Xi))
    Ub = np.cos(phi) * Uc + np.sin(phi) * Nf
    D = np.cos(beta) * Tc + np.sin(beta) * Ub
    ell = float(far_edge(name, Xi) - seam_sag(Xi))
    L = max(ell - h, 1e-6)
    ts = np.linspace(0, L, 400)
    ph = column_bends(name, Xi, ts, L)
    n = Nf - (Nf @ D) * D
    n /= np.linalg.norm(n) + 1e-12
    dd = np.cos(ph)[:, None] * D[None] + np.sin(ph)[:, None] * n[None]
    P = np.r_[[np.zeros(3)], np.cumsum(0.5 * (dd[1:] + dd[:-1]) * np.diff(ts)[:, None], 0)]
    t = column_samples(name, Xi, L, nr)
    P3 = Q[None] + np.stack([np.interp(t, ts, P[:, k]) for k in range(3)], -1)
    o = np.array([Xi, float(seam_sag(Xi)) + h])
    P2 = o[None] + t[:, None] * np.array([0.0, 1.0])[None]
    if name == 'upper':
        P3 = splayed(P3, Xi)
    return P3, P2


def turn(v, k, a):
    """Rodrigues: v turned by a about the unit axis k."""
    return v * np.cos(a) + np.cross(k, v) * np.sin(a) + np.outer(v @ k, k) * (1 - np.cos(a))


def splayed(P3, Xi):
    """The upper column turned outward near the centre: its rulings leave the seam's V and lean back, so near the
    centre they would run inward and bunch the free edge into a tent over the nose. Segment by segment about the
    axis across the column and x, the turn growing along the column; of the two senses the one that moves the end
    toward +x. Lengths are kept."""
    psi = np.radians(SPLAY) * float(window(abs(Xi), SPLAY_IN, SPLAY_OUT))
    if psi == 0.0:
        return P3
    d = np.diff(P3, axis=0)
    Nf = np.cross(P3[-1] - P3[0], [1.0, 0.0, 0.0])
    Nf /= np.linalg.norm(Nf) + 1e-12
    t = np.r_[0, np.cumsum(np.linalg.norm(d, axis=1))]
    w = smooth01(0.5 * (t[1:] + t[:-1]) / max(t[-1], 1e-9))
    best = None
    for sg in (1, -1):
        dd = np.array([turn(v[None], Nf, sg * psi * wk)[0] for v, wk in zip(d, w)])
        Q = P3[0] + np.r_[[np.zeros(3)], np.cumsum(dd, 0)]
        if best is None or Q[-1, 0] > best[-1, 0]:
            best = Q
    return best


def body_columns_x():
    """The outer panels' dense columns (flat X): denser toward the side (equal steps of the angle in
    X = X_n sin a), the last one at the notch."""
    Xs = CREASE_TO * np.sin(np.linspace(0, np.pi / 2, BODY_COLS))
    Xs[0] = 0.0
    return [*Xs[Xs < CREASE_TO - 1e-3], CREASE_TO - 1e-3]


def outer_body(f, name):
    """An outer panel's body (+x half) on its dense grid, from its seam frames f: worn grid (rows from the crease
    to the free edge) and flat grid."""
    cols = [body_column(f, name, X, BODY_ROWS) for X in body_columns_x()]
    return np.stack([c[0] for c in cols], 1), np.stack([c[1] for c in cols], 1)


# =====================================================================================================================
# 5. Seating: tilt and place, drape the bodies on the face
# =====================================================================================================================
def push_out(stand_in, X, lower):
    th, y, r = to_cyl(X)
    need = stand_in.radius(th, y, lower) + GAP - r
    return np.where((need > 0)[:, None], from_cyl(th, y, r + np.maximum(need, 0)), X)


def press_edge(stand_in, X, idx, lower, strength):
    """The far edge (two rows) pulled radially toward the skin + GAP: the nose clip pinched over the bridge and the
    ear loops' pull on the edges."""
    sel = idx[-2:].ravel()
    th, y, r = to_cyl(X[sel])
    target = stand_in.radius(th, y, lower) + GAP
    nr = np.where(r > target, r - strength * (r - target), r)
    X = X.copy()
    X[sel] = from_cyl(th, y, nr)
    return X


def smoothed_step(X, X0, nr, nc):
    """The displacement from the built shape smoothed once (weight DRAPE_WEIGHT); the centre column's neighbour
    across the symmetry plane is its mirror image."""
    G = (X - X0).reshape(nr, nc, 3)
    Pd = np.pad(G, ((1, 1), (1, 1), (0, 0)), mode='edge')
    Pd[1:-1, 0] = G[:, 1] * [-1, 1, 1]
    lap = 0.25 * (Pd[:-2, 1:-1] + Pd[2:, 1:-1] + Pd[1:-1, :-2] + Pd[1:-1, 2:]) - G
    return X + DRAPE_WEIGHT * lap.reshape(-1, 3)


def drape_body(stand_in, g3, g2, lower):
    """The body moved as one smooth surface: each round smooths the displacement, presses the far edge, pushes out
    of the stand-in; the crease row and the columns behind the side tab stay put, the centre column stays on the
    symmetry plane. No length step: the built sheet is already at its lengths."""
    nr, nc = g3.shape[:2]
    idx = np.arange(nr * nc).reshape(nr, nc)
    X = g3.reshape(-1, 3).copy()
    X0 = X.copy()
    fixed = np.union1d(idx[:1].ravel(), idx[:, g2[0, :, 0] >= PIN_FROM].ravel())
    settle = SETTLE_LOWER if lower else SETTLE_UPPER
    strength = PRESS_LOWER if lower else PRESS_UPPER
    for it in range(DRAPE_ROUNDS):
        X = smoothed_step(X, X0, nr, nc)
        if it < DRAPE_ROUNDS - settle:
            X = press_edge(stand_in, X, idx, lower, strength)
            X = push_out(stand_in, X, lower)
        X[fixed] = X0[fixed]
        X[idx[:, 0], 0] = 0.0
    return X.reshape(g3.shape)


def outside_proxy(g3):
    """Every vertex at least 0.05 % of the radii outside the head proxy (the renderer's back-face occluder)."""
    pc, pr = np.array(PROXY_C), np.array(PROXY_R)
    d = np.sqrt((((g3 - pc) / pr) ** 2).sum(-1))
    return np.where((d < 1.0005)[..., None], pc + (g3 - pc) * (1.0005 / np.maximum(d, 1e-9))[..., None], g3)


def worn_panels(stand_in):
    """The three panels seated, each on its dense grid (+x half)."""
    table = middle_table(stand_in)
    seated = {}
    for name in ('upper', 'lower'):
        f = seam_frames(table, name)
        g3, g2 = outer_body(f, name)
        seated[name] = outside_proxy(drape_body(stand_in, g3 @ SEAT_R.T + SEAT_T, g2, name == 'lower'))
    # The seam frames' samples are the same for both seams; each outer column's first row was built at the sample
    # nearest its X, so the middle panel's shared columns are taken at those samples.
    seam_x = f['X'][[int(np.argmin(np.abs(f['X'] - X))) for X in body_columns_x()]]
    seated['middle'] = middle_panel(table, middle_columns(seam_x)) @ SEAT_R.T + SEAT_T
    return seated


# =====================================================================================================================
# 6. The exported grid and 7. the weld
# =====================================================================================================================
def exported_panels(dense):
    """The dense panels welded along the seams and cut down to the KEPT grid lines (+x half each)."""
    assert int((np.array(body_columns_x()) <= TIE_X).sum()) == TIED_COLS
    assert int((np.array(body_columns_x()) <= CREASE_FROM).sum()) == WELD_COLS
    middle = dense['middle'].copy()
    middle[-1, :WELD_COLS] = dense['upper'][0, :WELD_COLS]   # the upper seam: the outer panel's own vertices
    middle[0, :WELD_COLS] = dense['lower'][0, :WELD_COLS]    # the lower seam
    panels = dict(middle=middle, upper=dense['upper'], lower=dense['lower'])
    out = {}
    for name, g3 in panels.items():
        rows, cols = KEPT[name]['rows'], KEPT[name]['cols']
        assert rows[0] == 0 and rows[-1] == g3.shape[0] - 1 and cols[0] == 0 and cols[-1] == g3.shape[1] - 1
        assert cols[:TIED_COLS] == list(range(TIED_COLS))
        out[name] = g3[rows][:, cols]
    return out


# =====================================================================================================================
# 8. Export
# =====================================================================================================================
def grid_triangles(nr, nc):
    """Two triangles per grid cell, the diagonal alternating."""
    idx = np.arange(nr * nc).reshape(nr, nc)
    out = []
    for j in range(nr - 1):
        for i in range(nc - 1):
            a, b, c, d = idx[j, i], idx[j, i + 1], idx[j + 1, i], idx[j + 1, i + 1]
            out += [(a, b, d), (a, d, c)] if (i + j) % 2 == 0 else [(a, b, c), (b, d, c)]
    return np.array(out, np.int64).reshape(-1, 3)


def vertex_normals(V, F):
    fn = np.cross(V[F[:, 1]] - V[F[:, 0]], V[F[:, 2]] - V[F[:, 0]])
    N = np.zeros_like(V)
    for j in range(3):
        np.add.at(N, F[:, j], fn)
    return N / (np.linalg.norm(N, axis=1, keepdims=True) + 1e-12)


def mesh(panels):
    """Each panel and its mirror with their own vertices (folds stay crisp). Triangles face away from a point inside
    the head, judged near the centre (the sides lie folded under the middle panel)."""
    Vs, Fs, Ns, Ts, base, spans = [], [], [], [], 0, []
    for g3 in panels.values():
        spans.append((base, base + 2 * g3.shape[0] * g3.shape[1]))
        for mirror in (False, True):
            P = g3 * ([-1, 1, 1] if mirror else [1, 1, 1])
            F = grid_triangles(*P.shape[:2])
            V = P.reshape(-1, 3)
            e = np.cross(V[F[:, 1]] - V[F[:, 0]], V[F[:, 2]] - V[F[:, 0]])
            rad = V[F].mean(1) - [0, -2.0, ZC]
            sel = np.abs(V[F].mean(1)[:, 0]) < 3.0
            if ((e * rad).sum(1)[sel] < 0).mean() > 0.5:
                F = F[:, [0, 2, 1]]
            Vs.append(V)
            Fs.append(F + base)
            Ns.append(vertex_normals(V, F))
            Ts.append(np.gradient(P, axis=1).reshape(-1, 3))
            base += len(V)
    V, F, N, T = np.vstack(Vs), np.vstack(Fs), np.vstack(Ns), np.vstack(Ts)
    T = T / (np.linalg.norm(T, axis=1, keepdims=True) + 1e-12)
    # Within one panel, vertices that coincide (its centre column and the mirror's) share one normal: the sum over
    # the coincident ones. Across panels nothing is summed: the welded seam vertices keep each panel's own normal,
    # so the fold stays sharp.
    Nout = N.copy()
    for lo, hi in spans:
        idx = np.arange(lo, hi)
        Q = V[idx]
        d2 = ((Q[:, None, :] - Q[None, :, :]) ** 2).sum(-1)
        Nout[idx] = (d2 < 1e-12).astype(float) @ N[idx]
    Nout = Nout / (np.linalg.norm(Nout, axis=1, keepdims=True) + 1e-12)
    return V, Nout, T, F


def write_bin(path, V, N, T, F):
    data = np.array([len(V), len(F)], '<u4').tobytes()
    data += b''.join(np.asarray(A, '<f4').tobytes() for A in (V, N, T)) + np.asarray(F, '<u2').tobytes()
    with open(path, 'wb') as f:
        f.write(data)
    return hashlib.sha256(data).hexdigest()


def f32(x):
    """The shortest decimal that reads back as the same f32 (as `maskgen.py` writes them; -0.0 stays -0.0)."""
    return np.format_float_positional(np.float32(x), unique=True, trim='0')


def rs_array(name, doc, ty, rows):
    # `static`, not `const`: clippy's large_const_arrays fires on a `const` array of this size
    lines = [f'/// {doc}', '#[rustfmt::skip]', f'pub(crate) static {name}: {ty} = [']
    lines += ['    [' + ', '.join(r) + '],' for r in rows]
    lines.append('];')
    return '\n'.join(lines)


RS_HEAD = """// SPDX-License-Identifier: GPL-3.0-or-later
//
// Derived from MediaPipe,
// `mediapipe/modules/face_geometry/data/geometry_pipeline_metadata_landmarks.pbtxt`,
// https://github.com/google-ai-edge/mediapipe at commit
// dd1d0716a979cc3c94803df6c65c0cde3c53726e, under this notice:
//
//   Copyright 2020 The MediaPipe Authors.
//
//   Licensed under the Apache License, Version 2.0 (the "License");
//   you may not use this file except in compliance with the License.
//   You may obtain a copy of the License at
//
//        http://www.apache.org/licenses/LICENSE-2.0
//
//   Unless required by applicable law or agreed to in writing, software
//   distributed under the License is distributed on an "AS IS" BASIS,
//   WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//   See the License for the specific language governing permissions and
//   limitations under the License.
//
// Changed from the original: none of the canonical face's numbers are kept.
// Its 468 vertices and 898 triangles are the surface a mask of Garim's own
// making is draped over, and the surface its ear cords are wrapped round, with
// their anchors set off its point 454 (mirrored in x for the other side); what
// is below is that mask's mesh (positions, normals, tangents, triangles) and
// its ear cords, each number written as the shortest decimal that reads as the
// same `f32`.
//
// Generated by crates/garim-render/tools/three_panel_maskgen.py from
// assets/covers/health-mask/geometry_pipeline_metadata_landmarks.pbtxt; do not edit.

//! The three-panel folded mask: a rigid mesh in the canonical face's frame
//! (cm; x right, y up, z out of the face), placed per frame by one rotation,
//! one translation and one scale.

/// Vertices of the mask's mesh.
pub(crate) const VERTEX_COUNT: usize = {nv};
/// Triangles of the mask's mesh.
pub(crate) const TRIANGLE_COUNT: usize = {nt};
"""


def write_rs(path, V, N, T, F, C):
    v3 = lambda M: [[f32(x) for x in r] for r in M]  # noqa: E731
    parts = [RS_HEAD.replace('{nv}', str(len(V))).replace('{nt}', str(len(F)))]
    parts.append(rs_array('POSITIONS', 'Vertex positions (cm).', '[[f32; 3]; VERTEX_COUNT]', v3(V)))
    parts.append(rs_array('NORMALS', 'The unit normal per vertex, pointing away from the face.',
                          '[[f32; 3]; VERTEX_COUNT]', v3(N)))
    parts.append(rs_array('TANGENTS', "The unit tangent along the panel's rows per vertex.",
                          '[[f32; 3]; VERTEX_COUNT]', v3(T)))
    parts.append(rs_array('TRIANGLES', 'Vertex indices, wound so that each panel faces away from the head.',
                          '[[u16; 3]; TRIANGLE_COUNT]', [[str(int(x)) for x in r] for r in F]))
    parts.append(cords_rs(C))
    data = ('\n'.join(parts) + '\n').encode('utf-8')
    with open(path, 'wb') as f:
        f.write(data)
    return hashlib.sha256(data).hexdigest()


# =====================================================================================================================
# 9. The ear cords
# =====================================================================================================================
# One loop per side, as a worn three-panel mask has it: from the middle panel's side edge near its upper corner, round
# behind the ear, back to the same edge near its lower corner. It is drawn as the dental mask's two cords per side: the
# arithmetic of `maskgen.py`'s `cord`, `_push_out`, `Face.skin_smooth` (with the height field `Face.__init__` builds)
# and `bilinear` is copied below, same expressions in the same order, from `maskgen.py` at commit 7680791 (SHA-256
# cd73938704dc92f841144171548e2b86f92e2f27c3d9e96f5593ccd8d443dcfe); its `smoothstep(0.0, 0.2, t)` is
# `smooth01(t / 0.2)` here, the same expression. The constants below are that file's of the same names and values.
# Only the tabs are this mask's: on the middle panel's side edge (its last column, from the lower seam to the upper),
# at TAB_FROM of the edge's length, TAB_IN in along the row and TAB_BEHIND behind the sheet. The anchors are the dental
# mask's (the ear does not move with the mask).
CORD_R, CORD_SAG, CORD_LIFT, CORD_N = 0.10, 0.15, 0.03, 48
TAB_FROM, TAB_IN = (0.08, 0.92), 0.3
ANCHOR_OFF = {'upper': (0.44, 2.0, -1.96), 'lower': (0.14, -2.17, -1.76)}
SKULL = ((0.0, 1.0, -4.5), (7.35, 10.0, 10.5))
JAW = ((0.0, -1.01, -3.47), (7.38, 11.9, 10.22))
OVAL_IDS = [10, 338, 297, 332, 284, 251, 389, 356, 454, 323, 361, 288, 397, 365, 379, 378, 400, 377, 152]
FACE_MARGIN, OVAL_IN, OVAL_C = 0.6, 0.3, 7.0
ANCHOR_LANDMARK = 454
# The tab lies TAB_BEHIND behind the middle panel, not the dental CORD_R (0.1 cm): this panel is flat at its side, so a
# cord 0.1 cm behind it is within the drawing's mask margin (CORD_EPS_MASK, 0.12 cm) and shows as a dot on the panel;
# 0.25 is the smallest of the values tried (0.1, 0.25, 0.30, 0.35) that does not.
TAB_BEHIND = 0.25


def bilinear(img, x, y):
    """img sampled at pixel coordinates (x, y), pixel centres at integers; the edge sample repeats outside."""
    h, w = img.shape[:2]
    x = np.clip(np.asarray(x, np.float64), 0, w - 1)
    y = np.clip(np.asarray(y, np.float64), 0, h - 1)
    x0 = np.minimum(np.floor(x).astype(np.int64), w - 2)
    y0 = np.minimum(np.floor(y).astype(np.int64), h - 2)
    fx, fy = x - x0, y - y0
    return ((img[y0, x0] * (1 - fx) + img[y0, x0 + 1] * fx) * (1 - fy)
            + (img[y0 + 1, x0] * (1 - fx) + img[y0 + 1, x0 + 1] * fx) * fy)


class CordFace:
    """The canonical face as the cords read it: its vertices and a smooth height field of it."""

    def __init__(self, P, T):
        self.P = P
        n, lo, hi = 720, -12.0, 12.0
        self.hf_k = n / (hi - lo)
        V2 = np.c_[(self.P[:, 0] - lo) * self.hf_k, (hi - self.P[:, 1]) * self.hf_k]
        self.hf = zbuffer(V2, self.P[:, 2], T, n, n)
        self._skin_field = None

    def skin_smooth(self, x, y):
        """A smooth height field of the face (for the cords): off the mesh, the nearest face z falling back 0.6 cm
        per cm, then a 0.1 cm blur."""
        if self._skin_field is None:
            z = self.hf.copy()
            known = z > -1e8
            step = 0.6 / self.hf_k
            for _ in range(60):  # grassfire: each pass extends the known values by one sample
                p = np.pad(np.where(known, z, 0.0), 1)
                k = np.pad(known.astype(np.float64), 1)
                s = sum(p[1 + i:p.shape[0] - 1 + i, 1 + j:p.shape[1] - 1 + j] for i in (-1, 0, 1) for j in (-1, 0, 1))
                c = sum(k[1 + i:k.shape[0] - 1 + i, 1 + j:k.shape[1] - 1 + j] for i in (-1, 0, 1) for j in (-1, 0, 1))
                new = (~known) & (c > 0)
                z = np.where(new, s / np.maximum(c, 1) - step, z)
                known |= new
            z = np.where(known, z, z[known].min())
            self._skin_field = blur_axis(blur_axis(np.asarray(z, np.float64), 3.0, 1), 3.0, 0)
        px = (np.ravel(x) + 12.0) * self.hf_k - 0.5
        py = (12.0 - np.ravel(y)) * self.hf_k - 0.5
        return bilinear(self._skin_field, px, py).reshape(np.shape(x))


def _push_out(P, ell, lift):
    c, r = np.asarray(ell[0]), np.asarray(ell[1])
    rl = r + np.asarray(lift).reshape(-1, 1)
    q = (P - c) / rl
    n = np.linalg.norm(q, axis=1)
    P = P.copy()
    ins = n < 1
    P[ins] = (c + q / n[:, None] * rl)[ins]
    return P


def cord(face, a, b):
    """A taut cord from the tab a to the anchor b, wrapped over the skull, the jaw, the face's side and the face
    (each a proxy), with a sag."""
    o = face.P[OVAL_IDS]
    o = o[np.argsort(o[:, 1])]

    def push(P, lift):
        P = _push_out(_push_out(P, SKULL, lift), JAW, lift)
        ax = np.interp(P[:, 1], o[:, 1], o[:, 0], left=0.0, right=0.0) - OVAL_IN + lift
        zo = np.interp(P[:, 1], o[:, 1], o[:, 2])
        okk = ax > 1.0
        q = np.sqrt((P[:, 0] / np.where(okk, ax, 1)) ** 2 + ((P[:, 2] - zo) / (OVAL_C + lift)) ** 2)
        ins = okk & (q < 1)
        P = P.copy()
        P[ins, 0] /= q[ins]
        P[ins, 2] = zo[ins] + (P[ins, 2] - zo[ins]) / q[ins]
        inside = np.abs(P[:, 0]) < np.interp(P[:, 1], o[:, 1], o[:, 0], left=0.0, right=0.0) - FACE_MARGIN
        if inside.any():
            x, y, z = P[inside, 0], P[inside, 1], P[inside, 2]
            e = 0.05
            zs = face.skin_smooth(x, y) + lift[inside]
            gxx = (face.skin_smooth(x + e, y) - face.skin_smooth(x - e, y)) / (2 * e)
            gyy = (face.skin_smooth(x, y + e) - face.skin_smooth(x, y - e)) / (2 * e)
            nrm = np.stack([-gxx, -gyy, np.ones_like(gxx)], 1)
            nrm /= np.linalg.norm(nrm, axis=1, keepdims=True)
            P[inside] += (np.clip(zs - z, 0, None) * nrm[:, 2])[:, None] * nrm
        return P
    t = np.linspace(0, 1, CORD_N)[:, None]
    lift = ((CORD_R + CORD_LIFT) * smooth01(t[:, 0] / 0.2))[1:-1]
    P = a + (b - a) * t
    for _ in range(200):
        P[1:-1] = push(P[1:-1], lift)
        P[1:-1] = 0.5 * P[1:-1] + 0.25 * (P[:-2] + P[2:])
    P[1:-1] = push(P[1:-1], lift)
    P = P + 4 * CORD_SAG * (t * (1 - t)) * np.array([0, -1.0, 0])
    P[1:-1] = push(P[1:-1], lift)
    return P


def ear_cords(panels, face):
    """The four cords in the dental order (+x lower, +x upper, -x lower, -x upper), each (CORD_N, 3) in cm."""
    m = panels['middle']                       # (+x half) rows: lower seam .. upper seam; columns: centre .. side
    edge, inner = m[:, -1], m[:, -2]
    s = np.r_[0, np.cumsum(np.linalg.norm(np.diff(edge, axis=0), axis=1))]
    out = []
    for sgn in (1, -1):
        for which, f in zip(('lower', 'upper'), TAB_FROM):
            at = lambda C: np.array([np.interp(f * s[-1], s, C[:, k]) for k in range(3)])  # noqa: E731
            e, i = at(edge), at(inner)
            row_in = (i - e) / np.linalg.norm(i - e)
            up = at(np.gradient(edge, axis=0))
            n = np.cross(up, row_in)
            n /= np.linalg.norm(n)
            if np.dot(n, e - np.array([0.0, -2.0, ZC])) < 0:   # away from the face
                n = -n
            tab = (e + TAB_IN * row_in - TAB_BEHIND * n) * [sgn, 1, 1]
            anchor = (face.P[ANCHOR_LANDMARK] * [sgn, 1, 1] + np.asarray(ANCHOR_OFF[which]) * [sgn, 1, 1])
            out.append(cord(face, tab, anchor))
    return np.array(out)


def cords_rs(C):
    rows = ['[' + ', '.join('[' + ', '.join(f32(x) for x in p) + ']' for p in P) + ']' for P in C]
    lines = ['/// The ear cords in the order +x lower, +x upper, -x lower, -x upper: each 48 points from its tab on the',
             "/// middle panel's side edge to its anchor behind the ear (cm).", '#[rustfmt::skip]',
             f'pub(crate) static CORDS: [[[f32; 3]; {CORD_N}]; 4] = [']
    return '\n'.join(lines + [f'    {r},' for r in rows] + ['];'])


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--landmarks', required=True, help="the canonical face's geometry_pipeline_metadata_landmarks.pbtxt")
    ap.add_argument('--out', help='the binary mesh file to write')
    ap.add_argument('--rs', help='the Rust constants file to write (src/three_panel_mask/mesh.rs)')
    args = ap.parse_args()
    if not (args.out or args.rs):
        ap.error('give --out, --rs or both')
    P, T = load_landmarks(args.landmarks)
    panels = exported_panels(worn_panels(StandIn(P, T)))
    V, N, Tg, F = mesh(panels)
    if args.out:
        sha = write_bin(args.out, V, N, Tg, F)
        print(f'{args.out}: {len(V)} vertices, {len(F)} triangles, SHA-256 {sha}')
    if args.rs:
        sha = write_rs(args.rs, V, N, Tg, F, ear_cords(panels, CordFace(P, T)))
        print(f'{args.rs}: {len(V)} vertices, {len(F)} triangles, SHA-256 {sha}')
    print('files opened:')
    for p in OPENED:
        print(' ', p)


if __name__ == '__main__':
    main()
