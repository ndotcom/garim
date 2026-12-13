# SPDX-License-Identifier: GPL-3.0-or-later
"""maskgen.py: the generator of Garim's 3D dental (pleated) mask asset.

What it makes, into the directory named by GARIM_MASKGEN_OUT (required; the program exits without it, so that
nothing is written inside the repository by accident):
  mask_mesh.rs   Rust constants: the rigid mask mesh in the canonical face's frame (cm), on the grid lines `resample`
                 keeps of the computed grid: positions, the base normals and the tangents along the fabric rows (the
                 frame the normal map is written in), the texture coordinates of the maps, the baked ambient
                 occlusion per vertex, the triangles, the four ear cords (polylines) and the head proxy (an
                 ellipsoid).
  dental_detail.rgba   raw RGBA8, 512 x 388, row 0 at the top: R, G = the normal map's x (along the fabric row) and
                 y (up the column), signed, 128 = 0; B = the folds' ambient occlusion (0..1); A = the binding flag
                 (1 in the sewn bands).
  dental_horizon.rgba  raw RGBA8, 512 x 388: the sine of the fabric's horizon angle toward +row, -row, up and down
                 (0..1), for a soft self-shadow under any light direction.
  dental_albedo.gray   raw 8-bit grey, 512 x 388: the albedo factor, 0..255 mapping to ALBEDO_RANGE (0.8..1.4).
  mask_t1.png, mask_t2.png, mask_alb.png   the same three maps as PNG, viewing copies only.
  mask.npz       the same data read back FROM the shipped files above (so what is measured is what would ship).
  hashes.txt     SHA-256 of every output.
  open_log.txt   every file this process opened (Python audit hook), in order.
mask_mesh.rs is committed as crates/garim-render/src/dental_mask/mesh.rs and the three raw maps under
assets/covers/health-mask/ (see SOURCES.md there).

Input: MediaPipe's canonical face, `geometry_pipeline_metadata_landmarks.pbtxt` (Apache-2.0, Copyright 2020 The
MediaPipe Authors; `mediapipe/modules/face_geometry/data/` at commit dd1d0716a979cc3c94803df6c65c0cde3c53726e),
read from its committed copy, assets/covers/health-mask/geometry_pipeline_metadata_landmarks.pbtxt, whose SHA-256
is checked before use. Its 468 vertices (cm) and 898 triangles are the skin the mask is draped over, the occluders
of the baked occlusion and the cords' anchors. The file is not embedded here.

Everything else is this file: the constants block below (the mask's own lengths in cm in the canonical frame,
curve knots, fold shares, fabric-field parameters, seeds) and formulas. Run with Python 3.12 and numpy 2.5.5
(numpy only: no OpenCV, SciPy or PIL). The random stream is this file's own (splitmix64, normals by Box-Muller),
so the output does not depend on numpy's generators. Two runs give identical bytes.

The seeds' origin: ASYM_SEED and SOFT_SEED were chosen so that the draws' signs equal those of O5, the reviewed look
(the earlier prototype's asset, drawn with another generator); the wrinkle and tone seeds are kept from that
prototype and draw different noise here.

    GARIM_MASKGEN_OUT=/path/to/out python3 -I crates/garim-render/tools/maskgen.py
"""
import hashlib
import math
import os
import re
import struct
import sys
import zlib

_OPENED = []


def _audit(event, args):
    if event == 'open' and args and isinstance(args[0], (str, bytes, os.PathLike)):
        p = os.path.realpath(os.fsdecode(args[0]))
        if p not in _OPENED:
            _OPENED.append(p)


sys.addaudithook(_audit)

import numpy as np  # noqa: E402

# =====================================================================================================================
# The mask's own constants. Lengths in cm in the canonical face's frame (x right, y up, z out of the face).
# =====================================================================================================================
SHEET_HALF_W = 8.6        # the flat sheet: x in [-8.6, 8.6]
SHEET_H = 13.0            # and v (up the sheet) in [0, 13]
GRID_COLS, GRID_ROWS = 29, 66  # the regular grid, plus the fold rows and the soft folds' start columns
EXTRA_COLS = (1.0, 2.2, SHEET_HALF_W - 0.7)   # |x| of the soft folds' start columns

# The grid lines the shipped mesh keeps, and each kept cell's diagonal: the stored result of a search made once,
# outside this file (assets/covers/health-mask/SOURCES.md, "The resampling"). The grid above is computed whole (the
# drape, its smoothing and the clearances run on it) and then thinned by `resample`.
KEPT_ROWS = (0, 1, 3, 10, 15, 17, 20, 23, 26, 29, 32, 38, 41, 43, 51, 58, 61, 64, 68)   # of the 69 rows
KEPT_COLS = (0, 1, 3, 4, 6, 8, 10, 11, 13, 14, 15, 16, 17, 18, 19, 20, 21, 23, 24, 26, 28, 30, 31, 33, 34)  # of 35
# One character per kept cell, row-major over the 18 x 24 kept cells: which diagonal its two triangles share
# ('1': corner (row i, column j) to (i + 1, j + 1); '0': (i, j + 1) to (i + 1, j)).
KEPT_DIAGONALS = (
    '100111100101010100111100011000001011001011100011011000011111001011111111100100100001010110111100010000001111'
    '000001000001011000000011011011000011000000001110000111111111011000011011111111111011100111100000000100111100'
    '110000110000111111100000100011100111000111001100100110100001011100110111001011000000111111101111011000001100'
    '111011111011011000010111001001011011100011100100110110111100010001101100111100011001100011110110110100111100'
)

# The top edge: its height y at |x| (a monotone cubic through the knots; cm, canonical frame)
TOP_KX = [0.0, 0.15, 0.3, 0.45, 0.6, 0.75, 0.9, 1.05, 1.2, 1.35, 1.5, 1.75, 2.0, 2.5, 3.0, 3.5, 4.0, 4.5, 5.0, 5.5,
          6.0, 6.5, 7.0, 7.5, 8.0, 8.61]
TOP_KY = [2.3339, 2.3362, 2.3417, 2.3469, 2.3098, 2.1822, 2.0242, 1.9086, 1.8879, 1.9082, 1.8981, 1.8339, 1.771,
          1.7113, 1.6298, 1.591, 1.5538, 1.5044, 1.4512, 1.332, 1.157, 1.0168, 0.7535, 0.6193, 0.5813, 0.5643]
# The reference top curve the fold shares and column lengths were laid out against (yt_s + (yt_c - yt_s)
# cos(pi/2 |x|/xmax)^p); where the knotted top edge is higher, the column grows by the difference at its top
TOP_REF_SIDE, TOP_REF_CENTRE, TOP_REF_P = 0.85, 2.2, 2.0
# Fabric length of each column, top edge to bottom hem: side + (centre - side) cos(pi/2 |x|/xmax)^p
COL_LEN_CENTRE, COL_LEN_SIDE, COL_LEN_P = 12.1, 5.7, 1.3
ROW_STRETCH = 1.04        # the rows' arc on the head against the flat sheet's width
ROW_FIX_ITERS, ROW_FIX_SMOOTH = 3, 1.0
GAP = 0.3                 # the fabric's stand-off over the tent
# The pleat fan: the share of each column's length at which folds 1..3 show, at |x| / xmax = FAN_U
FAN_U = [0.0, 0.2, 0.42, 0.64, 0.86, 1.0]
FAN_S = [[0.27, 0.28, 0.34, 0.42, 0.58, 0.64], [0.415, 0.4, 0.44, 0.52, 0.72, 0.79],
         [0.57, 0.575, 0.59, 0.67, 0.9, 0.94]]
# Seeded left-right differences (+v on the +x side, -v on the -x side), drawn with the seed below
ASYM_SEED = 36658
ASYM = dict(fold=[0.004, 0.017, 0.017], fold_curv=0.008, h=0.006, yt_tilt=0.1, yt_shift=0.1, D=0.08, ww=0.1,
            ov=0.1, crease_dx=0.15)
# The turn under the chin: the lowest FOLD_LEN cm of each column bent back by FOLD_ANG degrees over radius FOLD_R
# (FOLD_SIDE of that angle at the side edges)
FOLD_ANG, FOLD_LEN, FOLD_R, FOLD_SIDE = 60.0, 0.9, 1.0, 0.5
CLEAR = 0.03              # the least clearance in front of the canonical skin
# The tent the fabric hangs on (the skin's envelope; see tent())
NECK_R = 4.5              # radius of the neck below the jaw (from the cylinder's axis)
CLOSE_TH, CLOSE_Y = 2.0, 1.0   # the skin's valleys closed by an ellipse of this arc (at r 10) and height
SKIN_SMOOTH = 0.15
T_GROW, T_RING, T_RA, T_RY, T_BAND, T_FINAL = 0.4, 0.6, 0.6, 1.0, 1.0, 0.3
# Seeded soft folds: from the nose wire's ends and from the side gathers
SOFT_SEED = 59086
SOFT_AMP, SOFT_W, SOFT_GATHER, SOFT_EDGE = 0.4, 0.45, 0.3, 0.8
# The fabric field (cloth): per fold k (rows) at the half-width shares UK (columns)
UK = [0.0, 0.25, 0.5, 0.75, 0.95, 1.0]
CLOTH = dict(
    D=[[0.12, 0.31, 0.583, 0.095, 0.062, 0.051], [0.286, 0.508, 0.497, 0.101, 0.061, 0.051],
       [0.26, 0.448, 0.303, 0.199, 0.075, 0.061]],               # the visible step at each fold
    ww=[[0.8, 0.65, 0.5, 0.26, 0.12, 0.098], [0.9, 0.7, 0.55, 0.26, 0.12, 0.098],
        [2.0, 1.3, 0.7, 0.293, 0.12, 0.098]],                    # the step's width
    skew=1.3, B=0.04, ov=[0.1, 0.4, 0.8, 1.1, 1.3, 1.3], th=0.03, bind=0.65, bind_k=0.7,
    wr=0.004, wr2=0.002, wr_sx=0.5, wr_sy=0.35, wr2_sx=0.2, wr2_sy=0.15, round=0.015, hz_reach=1.2, roll=0.035,
    crease_amp=0.1, crease_w=1.4, sag=0.2, sag_w=1.6, tone=0.012, apex_smooth=60, n_smooth=40,
    ridge_amp=0.08, ridge_w=0.12, ridge_len=2.5, tb_w=1.0, tb_h=0.03, tb_rows=[0.45], bb_w=0.6, bb_h=0.02,
    bb_rows=[0.2, 0.45], alb_layers=0.08, alb_band_top=0.06, alb_seam=0.04, alb_lip=0.12, alb_lip_w=[0.4, 1.0, 1.3],
    lip_c=0.12, lip_s=0.12, alb_lip_u=[0.3, 1.6, 0.8, 0.25, 0.2, 0.2], shadow_u=[1.0, 1.0, 1.0, 0.6, 0.35, 0.35])
WRINKLE_SEEDS, TONE_SEEDS = (7, 11), (31, 37)
BAKE_TEXEL = 0.02         # cm per texel of the bake
MAP_W = 512               # texels across the shipped maps
ALBEDO_RANGE = (0.8, 1.4)
AO_DIRS, AO_RES, AO_EXTENT, AO_BIAS = 96, 320, 13.0, 0.25
# The head proxy behind the face (an ellipsoid; also the occluder of the baked occlusion)
HEAD_C, HEAD_R, HEAD_SHRINK = (0.0, 1.0, -4.5), (7.35, 10.0, 10.5), 0.97
# The head proxy written beside the mesh (HEAD_PROXY_CENTRE, HEAD_PROXY_RADII): the drawing's back-face occluder,
# an ellipsoid fitted to the canonical face's cheek and jaw vertices less 0.5 cm (ADR-0025, section 1); not the
# bake's occluder above
PROXY_C, PROXY_R = (0.0, -0.75, -2.5), (7.15, 11.5, 6.9)
# The cords: tabs at TAB_FROM of each side edge's length (from the bottom), TAB_IN in along the row and TAB_BEHIND
# behind the sheet; anchors off the canonical face's side point 454 (mirrored for the -x side)
CORD_R, CORD_SAG, CORD_LIFT, CORD_N = 0.10, 0.15, 0.03, 48
TAB_FROM, TAB_IN = (0.08, 0.92), 0.3
# More than the cord's radius: on the shipped mesh's straightened side edge a tab 0.1 cm behind the sheet lies within
# the drawing's mask margin (CORD_EPS_MASK, 0.12 cm) and shows as dots on the cloth at the outline; 0.25 is the
# smallest of the values tried (0.10, 0.15, 0.20, 0.25) with no such dot at the cords' test poses and every cord
# drawn beside the mask touching it (`mask_draw/tests.rs`, the dental cords' test).
TAB_BEHIND = 0.25
ANCHOR_OFF = {'upper': (0.44, 2.0, -1.96), 'lower': (0.14, -2.17, -1.76)}
SKULL = ((0.0, 1.0, -4.5), (7.35, 10.0, 10.5))
JAW = ((0.0, -1.01, -3.47), (7.38, 11.9, 10.22))
OVAL_IDS = [10, 338, 297, 332, 284, 251, 389, 356, 454, 323, 361, 288, 397, 365, 379, 378, 400, 377, 152]
FACE_MARGIN, OVAL_IN, OVAL_C = 0.6, 0.3, 7.0
# The cylinder grid the tent lives on (axis vertical through z = ZC)
ZC = -3.0
TH0, TH1, YG0, YG1, NG, NC = -1.9, 1.9, -13.0, 6.0, 760, 190
R_REF = 9.0
DTH, DY = (TH1 - TH0) / NG, (YG1 - YG0) / NG


# =====================================================================================================================
# Random stream: splitmix64 (Steele, Lea, Flood 2014), counter based; uniforms from the top 53 bits; normals by
# Box-Muller. numpy is used only for the 64-bit wrapping arithmetic.
# =====================================================================================================================
_GAMMA = np.uint64(0x9E3779B97F4A7C15)
_M1, _M2 = np.uint64(0xBF58476D1CE4E5B9), np.uint64(0x94D049BB133111EB)


class Stream:
    def __init__(self, seed):
        self.state = np.uint64(seed)
        self.n = 0

    def bits(self, n):
        i = np.arange(self.n + 1, self.n + n + 1, dtype=np.uint64)
        self.n += n
        with np.errstate(over='ignore'):
            z = self.state + i * _GAMMA
            z = (z ^ (z >> np.uint64(30))) * _M1
            z = (z ^ (z >> np.uint64(27))) * _M2
        return z ^ (z >> np.uint64(31))

    def uniform(self, lo=0.0, hi=1.0, n=None):
        u = (self.bits(1 if n is None else n) >> np.uint64(11)).astype(np.float64) * (1.0 / 9007199254740992.0)
        u = lo + (hi - lo) * u
        return float(u[0]) if n is None else u

    def sign(self):
        return -1.0 if self.uniform() < 0.5 else 1.0

    def normal(self, n):
        m = (n + 1) // 2
        u1, u2 = self.uniform(n=m), self.uniform(n=m)
        r = np.sqrt(-2.0 * np.log1p(-u1))
        return np.concatenate([r * np.cos(2 * np.pi * u2), r * np.sin(2 * np.pi * u2)])[:n]


# =====================================================================================================================
# Small numerical tools (numpy only)
# =====================================================================================================================
def smoothstep(a, b, x):
    t = np.clip((x - a) / (b - a), 0, 1)
    return t * t * (3 - 2 * t)


def pchip(x, xk, yk):
    """Monotone cubic (Fritsch-Carlson) through the knots, clamped to their range."""
    xk, yk = np.asarray(xk, float), np.asarray(yk, float)
    hk = np.diff(xk)
    dk = np.diff(yk) / hk
    m = np.zeros_like(yk)
    for i in range(1, len(xk) - 1):
        if dk[i - 1] * dk[i] > 0:
            w1, w2 = 2 * hk[i] + hk[i - 1], hk[i] + 2 * hk[i - 1]
            m[i] = (w1 + w2) / (w1 / dk[i - 1] + w2 / dk[i])
    m[0], m[-1] = dk[0], dk[-1]
    x = np.clip(np.asarray(x, float), xk[0], xk[-1])
    i = np.clip(np.searchsorted(xk, x) - 1, 0, len(hk) - 1)
    t = (x - xk[i]) / hk[i]
    return ((2 * t ** 3 - 3 * t ** 2 + 1) * yk[i] + (t ** 3 - 2 * t ** 2 + t) * hk[i] * m[i]
            + (-2 * t ** 3 + 3 * t ** 2) * yk[i + 1] + (t ** 3 - t ** 2) * hk[i] * m[i + 1])


def _gauss_kernel(sigma):
    n = int(round(sigma * 8 + 1)) | 1  # 4 sigma each side
    r = n // 2
    x = np.arange(-r, r + 1, dtype=np.float64)
    k = np.exp(-x * x / (2 * sigma * sigma))
    return k / k.sum()


def _conv_axis(a, k, axis):
    r = len(k) // 2
    pad = [(0, 0)] * a.ndim
    pad[axis] = (r, r)
    p = np.pad(a, pad, mode='reflect')  # mirrored without repeating the edge sample
    out = np.zeros(a.shape, np.float64)
    n = a.shape[axis]
    for i, w in enumerate(k):
        sl = [slice(None)] * a.ndim
        sl[axis] = slice(i, i + n)
        out += w * p[tuple(sl)]
    return out


def blur(a, sx, sy=None):
    """Separable Gaussian blur (sigma in samples), mirrored border; channels in the trailing axis are kept apart."""
    sy = sx if sy is None else sy
    out = np.asarray(a, np.float64)
    if sx > 0:
        out = _conv_axis(out, _gauss_kernel(sx), 1)
    if sy > 0:
        out = _conv_axis(out, _gauss_kernel(sy), 0)
    return out


def bilinear(img, x, y):
    """img sampled at pixel coordinates (x, y), pixel centres at integers; the edge sample repeats outside."""
    h, w = img.shape[:2]
    x = np.clip(np.asarray(x, np.float64), 0, w - 1)
    y = np.clip(np.asarray(y, np.float64), 0, h - 1)
    x0 = np.minimum(np.floor(x).astype(np.int64), w - 2)
    y0 = np.minimum(np.floor(y).astype(np.int64), h - 2)
    fx, fy = x - x0, y - y0
    if img.ndim == 3:
        fx, fy = fx[..., None], fy[..., None]
    return ((img[y0, x0] * (1 - fx) + img[y0, x0 + 1] * fx) * (1 - fy)
            + (img[y0 + 1, x0] * (1 - fx) + img[y0 + 1, x0 + 1] * fx) * fy)


def _area_weights(n_src, n_dst):
    """Rows: destination samples; each the source cells' overlap with its footprint, normalised (box filter)."""
    s = n_src / n_dst
    W = np.zeros((n_dst, n_src))
    for i in range(n_dst):
        a, b = i * s, (i + 1) * s
        for j in range(int(math.floor(a)), min(int(math.ceil(b)), n_src)):
            W[i, j] = min(b, j + 1) - max(a, j)
    return W / W.sum(1, keepdims=True)


def _cubic_weights(n_src, n_dst, A=-0.75):
    s = n_src / n_dst
    W = np.zeros((n_dst, n_src))
    for i in range(n_dst):
        x = (i + 0.5) * s - 0.5
        x0 = int(math.floor(x))
        t = x - x0
        for o in range(-1, 3):
            d = abs(o - t)
            w = ((A + 2) * d - (A + 3)) * d * d + 1 if d <= 1 else ((A * d - 5 * A) * d + 8 * A) * d - 4 * A
            W[i, min(max(x0 + o, 0), n_src - 1)] += w
    return W


def resize(a, w, h, kind):
    Wy = (_area_weights if kind == 'area' else _cubic_weights)(a.shape[0], h)
    Wx = (_area_weights if kind == 'area' else _cubic_weights)(a.shape[1], w)
    if a.ndim == 2:
        return Wy @ a @ Wx.T
    return np.stack([Wy @ a[..., c] @ Wx.T for c in range(a.shape[2])], -1)


def ellipse_se(w, h):
    """The filled ellipse inscribed in a w x h box (the usual structuring element)."""
    r, c = h // 2, w // 2
    se = np.zeros((h, w), bool)
    for i in range(h):
        dy = i - r
        if abs(dy) <= r:
            dx = int(round(c * math.sqrt((r * r - dy * dy) / (r * r)))) if r else c
            se[i, max(c - dx, 0):min(c + dx + 1, w)] = True
    return se


def morph(a, se, op):
    """Grey dilation (op 'max') or erosion ('min') by the boolean element se; outside the image does not count."""
    h, w = se.shape
    ry, rx = h // 2, w // 2
    fill = -np.inf if op == 'max' else np.inf
    p = np.pad(a.astype(np.float64), ((ry, ry), (rx, rx)), constant_values=fill)
    out = np.full(a.shape, fill)
    f = np.maximum if op == 'max' else np.minimum
    for i, j in zip(*np.nonzero(se)):
        out = f(out, p[i:i + a.shape[0], j:j + a.shape[1]])
    return out


def edt(mask):
    """Exact Euclidean distance (in samples) of every True sample to the nearest False one."""
    big = 1e12
    g = np.where(mask, big, 0.0)
    for i in range(1, mask.shape[0]):  # along the columns, both ways
        g[i] = np.minimum(g[i], g[i - 1] + 1)
    for i in range(mask.shape[0] - 2, -1, -1):
        g[i] = np.minimum(g[i], g[i + 1] + 1)
    j = np.arange(mask.shape[1], dtype=np.float64)
    out = np.empty(mask.shape)
    for i in range(mask.shape[0]):
        out[i] = np.sqrt(((j[:, None] - j[None]) ** 2 + np.minimum(g[i], 1e6)[None] ** 2).min(1))
    return out


def filled_largest(F):
    """The largest 8-connected region of F with its holes filled."""
    lab = np.where(F, np.arange(F.size).reshape(F.shape) + 1, 0)
    while True:
        p = np.pad(lab, 1)
        m = lab.copy()
        for di in (-1, 0, 1):
            for dj in (-1, 0, 1):
                m = np.maximum(m, p[1 + di:1 + di + F.shape[0], 1 + dj:1 + dj + F.shape[1]])
        m = np.where(F, m, 0)
        if (m == lab).all():
            break
        lab = m
    ids, cnt = np.unique(lab[lab > 0], return_counts=True)
    keep = lab == ids[np.argmax(cnt)]
    out = np.zeros_like(keep)  # the background reachable from the border (4-connected) stays background
    out[0, :] = ~keep[0, :]; out[-1, :] = ~keep[-1, :]; out[:, 0] = ~keep[:, 0]; out[:, -1] = ~keep[:, -1]
    while True:
        p = np.pad(out, 1)
        n = out | p[:-2, 1:-1] | p[2:, 1:-1] | p[1:-1, :-2] | p[1:-1, 2:]
        n &= ~keep
        if (n == out).all():
            break
        out = n
    return ~out


def upper_hull(t, f):
    """The upper convex hull of the points (t, f) (t increasing), evaluated at t."""
    H = []
    for p in zip(t.tolist(), f.tolist()):
        while len(H) >= 2 and (H[-1][0] - H[-2][0]) * (p[1] - H[-2][1]) - (H[-1][1] - H[-2][1]) * (p[0] - H[-2][0]) >= 0:
            H.pop()
        H.append(p)
    H = np.array(H)
    return np.interp(t, H[:, 0], H[:, 1])


def convex_hull(P):
    """Vertices of the 2D convex hull (monotone chain)."""
    pts = sorted(set(map(tuple, P.tolist())))
    if len(pts) < 3:
        return np.array(pts)
    cross = lambda o, a, b: (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])  # noqa: E731
    lo, hi = [], []
    for p in pts:
        while len(lo) >= 2 and cross(lo[-2], lo[-1], p) <= 0:
            lo.pop()
        lo.append(p)
    for p in reversed(pts):
        while len(hi) >= 2 and cross(hi[-2], hi[-1], p) <= 0:
            hi.pop()
        hi.append(p)
    return np.array(lo[:-1] + hi[:-1])


def raster(V2, z, tris, attrs, w, h):
    """A z-buffer over w x h pixels: at each pixel centre (x + 0.5, y + 0.5) covered by a triangle (edges included),
    the triangle with the largest z. Returns the z-buffer (-1e9 where empty), the covered pixels (ys, xs) and the
    attributes interpolated there."""
    zb = np.full((h, w), -1e9)
    best = np.full(h * w, -np.inf)
    out = np.zeros((h * w, attrs.shape[1]))
    p = V2[tris]
    lo = np.clip(np.floor(p.min(1)).astype(np.int64), 0, [w - 1, h - 1])
    hi = np.clip(np.ceil(p.max(1)).astype(np.int64), 0, [w - 1, h - 1])
    vis = (p.max(1) >= 0).all(1) & (p[:, :, 0].min(1) <= w - 1) & (p[:, :, 1].min(1) <= h - 1)
    cnt = np.where(vis, (hi[:, 0] - lo[:, 0] + 1) * (hi[:, 1] - lo[:, 1] + 1), 0)
    order = np.arange(len(tris))
    for chunk in np.array_split(order, max(1, int(cnt.sum() // 4_000_000) + 1)):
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
        o = np.lexsort((np.arange(len(zz)), zz, pix))  # per pixel by z, ties by order: the last written wins
        pix, zz, t, L = pix[o], zz[o], t[o], L[o]
        last = np.r_[pix[1:] != pix[:-1], True]  # the largest z per pixel within this chunk
        pix, zz, t, L = pix[last], zz[last], t[last], L[last]
        win = zz >= best[pix]
        pix, zz, t, L = pix[win], zz[win], t[win], L[win]
        best[pix] = zz
        out[pix] = (attrs[tris[t]] * L[..., None]).sum(1)
    hit = np.isfinite(best)
    zb.ravel()[hit] = best[hit]
    idx = np.nonzero(hit)[0]
    return zb, (idx // w, idx % w), out[idx]


# =====================================================================================================================
# The canonical face (read from the pbtxt; nothing of it is embedded here)
# =====================================================================================================================
CANONICAL_PBTXT = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..', '..', 'assets', 'covers',
                               'health-mask', 'geometry_pipeline_metadata_landmarks.pbtxt')
CANONICAL_SHA256 = '55ca7c4c7bf195673b9d12a1b5d49d4b9c82b5ade8fed4b565496590866e359d'


def load_canonical():
    with open(CANONICAL_PBTXT, 'rb') as f:
        raw = f.read()
    sha = hashlib.sha256(raw).hexdigest()
    if sha != CANONICAL_SHA256:
        sys.exit(f'{CANONICAL_PBTXT}: SHA-256 {sha}, not MediaPipe\'s file at dd1d0716 ({CANONICAL_SHA256})')
    txt = raw.decode('utf-8')
    vb = np.array([float(v) for v in re.findall(r'vertex_buffer:\s*([-0-9.eE+]+)', txt)])
    ib = np.array([int(v) for v in re.findall(r'index_buffer:\s*(\d+)', txt)])
    assert vb.size == 468 * 5 and ib.size == 898 * 3, (vb.size, ib.size)
    return vb.reshape(468, 5)[:, :3].copy(), ib.reshape(-1, 3)


def head_ellipsoid(nu=36, nv=18):
    th, ph = np.meshgrid(np.linspace(0, 2 * np.pi, nu, endpoint=False), np.linspace(0.05, np.pi - 0.05, nv))
    P = np.stack([np.sin(ph) * np.cos(th), np.cos(ph), np.sin(ph) * np.sin(th)], -1).reshape(-1, 3)
    P = np.asarray(HEAD_C) + HEAD_SHRINK * np.asarray(HEAD_R) * P
    I = []
    for j in range(nv - 1):
        for i in range(nu):
            a, b, c, d = j * nu + i, j * nu + (i + 1) % nu, (j + 1) * nu + i, (j + 1) * nu + (i + 1) % nu
            I += [[a, b, c], [b, d, c]]
    return P, np.array(I)


class Face:
    def __init__(self):
        self.P, self.T = load_canonical()
        self.HP, self.HI = head_ellipsoid()
        c = self.P[self.T].mean(1)
        # the occluder of the baked occlusion: the face without its central lower part (always under the mask)
        self.OCC = self.T[~((np.abs(c[:, 0]) < 3.8) & (c[:, 1] < 1.8))]
        n, lo, hi = 720, -12.0, 12.0
        self.hf_k = n / (hi - lo)
        V2 = np.c_[(self.P[:, 0] - lo) * self.hf_k, (hi - self.P[:, 1]) * self.hf_k]
        self.hf, _, _ = raster(V2, self.P[:, 2], self.T, np.zeros((468, 1)), n, n)
        self._skin_field = None

    def skin_z(self, x, y):
        """z of the canonical face at (x, y), seen from the front; -1e9 off the mesh."""
        px = np.floor((x + 12.0) * self.hf_k).astype(np.int64)
        py = np.floor((12.0 - y) * self.hf_k).astype(np.int64)
        ok = (px >= 0) & (px < 720) & (py >= 0) & (py < 720)
        out = np.full(len(px), -1e9)
        out[ok] = self.hf[py[ok], px[ok]]
        return out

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
            self._skin_field = blur(z, 3.0)
        px = (np.ravel(x) + 12.0) * self.hf_k - 0.5
        py = (12.0 - np.ravel(y)) * self.hf_k - 0.5
        return bilinear(self._skin_field, px, py).reshape(np.shape(x))


# =====================================================================================================================
# The flat sheet and its grid
# =====================================================================================================================
def fold_rows():
    return [float(np.mean(np.interp([0, .25, .5, .75, .95], FAN_U, s))) for s in FAN_S]


class Sheet:
    def __init__(self):
        sig = fold_rows()
        extra = [s * v for v in EXTRA_COLS for s in (1, -1)]
        xs1 = np.unique(np.r_[np.linspace(-SHEET_HALF_W, SHEET_HALF_W, GRID_COLS), extra].round(4))
        vs1 = np.unique(np.r_[np.linspace(0.0, SHEET_H, GRID_ROWS), SHEET_H * (1 - np.asarray(sig))].round(4))
        nx, nv = len(xs1), len(vs1)
        XS, VS = np.meshgrid(xs1, vs1)
        self.xs, self.vs = XS.ravel(), VS.ravel()
        idx = np.arange(nx * nv).reshape(nv, nx)
        tris = []
        for j in range(nv - 1):
            for i in range(nx - 1):
                a, b, c, d = idx[j, i], idx[j, i + 1], idx[j + 1, i], idx[j + 1, i + 1]
                tris += [(a, b, d), (a, d, c)] if (i + j) % 2 == 0 else [(a, b, c), (b, d, c)]
        self.I = np.array(tris, np.int64)
        E = np.vstack([self.I[:, [0, 1]], self.I[:, [1, 2]], self.I[:, [2, 0]]])
        ue, uc = np.unique(np.sort(E, 1), axis=0, return_counts=True)
        self.bnd = np.zeros(len(self.xs), bool)
        self.bnd[ue[uc == 1].ravel()] = True
        self.E = np.vstack([E, E[:, ::-1]])
        self.n = len(self.xs)
        self.cnt = np.bincount(self.E[:, 0], minlength=self.n).astype(float)
        self.sides = {}
        for sgn in (1, -1):
            sel = np.where(np.isclose(self.xs, xs1.max() if sgn > 0 else xs1.min()))[0]
            self.sides[sgn] = sel[np.argsort(self.vs[sel])]

    def lowpass(self, S, iters, hold):
        """Umbrella smoothing over the mesh's edges; `hold` vertices fixed."""
        S = S.copy()
        S0 = S[hold].copy()
        e0, e1, cnt = self.E[:, 0], self.E[:, 1], np.maximum(self.cnt, 1)
        for _ in range(iters):
            acc = np.stack([np.bincount(e0, S[e1, j], self.n) for j in range(3)], 1)
            S = 0.5 * S + 0.5 * acc / cnt[:, None]
            S[hold] = S0
        return S

    def normals(self, P, outward=True):
        return vertex_normals(P, self.I, outward)


def vertex_normals(P, I, outward=True):
    """Unit vertex normals: the sum of the adjacent triangles' area-weighted normals; turned to face +z when most of
    them face -z (`outward`)."""
    fn = np.cross(P[I[:, 1]] - P[I[:, 0]], P[I[:, 2]] - P[I[:, 0]])
    N = np.zeros_like(P)
    for j in range(3):
        np.add.at(N, I[:, j], fn)
    N = N / (np.linalg.norm(N, axis=1, keepdims=True) + 1e-12)
    if outward and (N[:, 2] < 0).mean() > 0.5:
        N = -N
    return N


# =====================================================================================================================
# Seeded draws
# =====================================================================================================================
def asym_values():
    """The fixed left-right differences (+v on the +x side, -v on the -x side)."""
    r = Stream(ASYM_SEED)
    fold = []
    for j in range(3):
        mag = r.uniform(0.6, 1.0)
        fold.append(ASYM['fold'][j] * mag * r.sign())
    curv = [ASYM['fold_curv'] * r.uniform(-1.0, 1.0) for _ in range(3)]
    out = dict(fold=fold, fold_curv=curv)
    for k in ('h', 'yt_tilt', 'yt_shift', 'D', 'ww', 'ov', 'crease_dx'):
        out[k] = ASYM[k] * r.sign()
    return out


def soft_fold_draws():
    """Per soft fold: (angle jitter deg, length factor, sign, amplitude factor)."""
    r = Stream(SOFT_SEED)
    geo = []
    for _ in (-1, 1):
        geo.append((r.uniform(-8, 8), r.uniform(0.8, 1.1)))
        geo.append((r.uniform(-8, 8), r.uniform(0.8, 1.1)))
        geo.append((r.uniform(-6, 6), r.uniform(0.8, 1.2)))
        geo.append((r.uniform(-6, 6), r.uniform(0.8, 1.2)))
    amp = []
    for _ in range(8):
        s = r.sign()
        amp.append((s, r.uniform(0.6, 1.0)))
    return [g + a for g, a in zip(geo, amp)]


def noise(shape, sx, sy, seed):
    """Seeded Gaussian noise blurred anisotropically (sx, sy in cm on the bake grid), unit spread."""
    g = blur(Stream(seed).normal(shape[0] * shape[1]).reshape(shape), sx / BAKE_TEXEL, sy / BAKE_TEXEL)
    return g / (g.std() + 1e-9)


# =====================================================================================================================
# The columns: length, fold shares, top edge (per flat x)
# =====================================================================================================================
def profile(xs, xmax, p):
    return np.cos(0.5 * np.pi * np.clip(np.abs(xs) / xmax, 0, 1)) ** p


def col_funcs(xs, AS, xmax=SHEET_HALF_W):
    u = np.clip(np.abs(xs) / xmax, 0, 1)
    sg = np.sign(xs)
    ramp = smoothstep(0.0, 0.2, u)
    h = COL_LEN_SIDE + (COL_LEN_CENTRE - COL_LEN_SIDE) * profile(xs, xmax, COL_LEN_P)
    S = np.array([pchip(u, FAN_U, s) for s in FAN_S])
    yt = pchip(np.abs(xs - AS['yt_shift']), TOP_KX, TOP_KY)
    h = h * (1 + sg * AS['h'] * ramp)
    S = S + sg * ramp * np.array([AS['fold'][k] + AS['fold_curv'][k] * np.sin(np.pi * u) for k in range(3)])
    yt = yt + sg * AS['yt_tilt'] * u
    # the top edge moved by dY against the reference curve; the folds and the hem stay: the column grows at its top
    dY = yt - (TOP_REF_SIDE + (TOP_REF_CENTRE - TOP_REF_SIDE) * profile(xs, xmax, TOP_REF_P))
    hn = h + dY
    S = (h * S + dY) / hn
    return u, sg, hn, S, yt


def share_w(t, S):
    """The column's share reached at the flat row share t: piecewise linear through the flat fold rows."""
    kt = np.r_[0.0, fold_rows(), 1.0]
    out = np.zeros_like(t)
    for j in range(len(kt) - 1):
        lo = 0.0 if j == 0 else S[j - 1]
        hi = 1.0 if j == len(kt) - 2 else S[j]
        sel = (t >= kt[j]) & (t <= kt[j + 1])
        out = np.where(sel, lo + (hi - lo) * (t - kt[j]) / (kt[j + 1] - kt[j]), out)
    return out


# =====================================================================================================================
# The tent: the skin's envelope on the cylinder grid
# =====================================================================================================================
def to_cyl(P):
    return np.arctan2(P[:, 0], P[:, 2] - ZC), P[:, 1], np.hypot(P[:, 0], P[:, 2] - ZC)


def from_cyl(th, y, r):
    return np.stack([r * np.sin(th), y, ZC + r * np.cos(th)], 1)


def cyl_sample(G, th, y):
    return bilinear(G, (np.asarray(th) - TH0) / DTH - 0.5, (YG1 - np.asarray(y)) / DY - 0.5)


def raster_r(P, I):
    th, y, r = to_cyl(P)
    keep = (np.abs(th[I]) < 1.85).all(1) & ((P[I, 2] - ZC) > 0).all(1)
    zb, _, _ = raster(np.c_[(th - TH0) / DTH, (YG1 - y) / DY], r, I[keep], np.zeros((len(P), 1)), NG, NG)
    return np.where(zb < -1e8, -1.0, zb)


def skin_radius(face):
    """The closed skin: face and head proxy, holes filled, a neck below the jaw, valleys closed, softened."""
    R = np.maximum(raster_r(face.P, face.T), raster_r(face.HP, face.HI))
    for _ in range(40):
        hole = R < 0
        if not hole.any():
            break
        R = np.where(hole, morph(R, np.ones((3, 3), bool), 'max'), R)
    R = np.where(R < 0, NECK_R, R)
    se = ellipse_se(int(CLOSE_TH / 10.0 / DTH) | 1, int(CLOSE_Y / DY) | 1)
    R = morph(morph(R, se, 'max'), se, 'min')
    return blur(R, SKIN_SMOOTH / 10.0 / DTH, SKIN_SMOOTH / DY)


def hull_rows(R):
    """Each horizontal section replaced by its convex hull (the fabric bridges the valleys beside the nose)."""
    TH = TH0 + (np.arange(NG) + 0.5) * DTH
    out = R.copy()
    for i in range(NG):
        hp = convex_hull(np.stack([R[i] * np.sin(TH), R[i] * np.cos(TH)], 1))
        a = np.arctan2(hp[:, 0], hp[:, 1])
        o = np.argsort(a)
        out[i] = np.maximum(R[i], np.interp(TH, a[o], np.hypot(hp[:, 0], hp[:, 1])[o]))
    return out


_LINES = {}


def grid_lines(di, dj, n=NC):
    if (di, dj) not in _LINES:
        out = []
        for i in range(n):
            for j in range(n):
                if 0 <= i - di < n and 0 <= j - dj < n:
                    continue
                ii, jj = [], []
                a, b = i, j
                while 0 <= a < n and 0 <= b < n:
                    ii.append(a); jj.append(b)
                    a += di; b += dj
                if len(ii) > 2:
                    out.append((np.array(ii), np.array(jj)))
        _LINES[(di, dj)] = out
    return _LINES[(di, dj)]


def concave_env(s, D, passes=8):
    """The concave envelope of s over the domain D: along lines in eight directions, every run in D replaced by
    its upper hull, repeated."""
    s = s.copy()
    for _ in range(passes):
        s0 = s.copy()
        for d in [(1, 0), (0, 1), (1, 1), (1, -1), (2, 1), (1, 2), (2, -1), (1, -2)]:
            for ii, jj in grid_lines(*d):
                inD = D[ii, jj]
                if inD.sum() < 3:
                    continue
                e = np.flatnonzero(np.diff(np.r_[0, inD.astype(np.int8), 0]))
                for a, b in zip(e[::2], e[1::2]):
                    if b - a >= 3:
                        s[ii[a:b], jj[a:b]] = upper_hull(np.arange(a, b, dtype=np.float64), s[ii[a:b], jj[a:b]])
        if np.abs(s - s0).max() < 1e-3:
            break
    return s


def para_dilate(s, rho, h, axis):
    """Max-plus dilation along `axis` by the parabola d^2 / (2 rho): every crest capped by an arc of radius rho."""
    out = s.copy()
    K = int(min(s.shape[axis] - 1, 6 * rho / h))
    for k in range(1, K + 1):
        p = (k * h) ** 2 / (2 * rho)
        for sh in (k, -k):
            r = np.roll(s, sh, axis)
            sl = [slice(None)] * 2
            sl[axis] = slice(0, sh) if sh > 0 else slice(sh, None)
            r[tuple(sl)] = -1e9
            out = np.maximum(out, r - p)
    return out


def footprint_of(P):
    th, y, _ = to_cyl(P)
    u = ((th - TH0) / (TH1 - TH0) * NC).astype(int)
    v = ((YG1 - y) / (YG1 - YG0) * NC).astype(int)
    F = np.zeros((NC, NC), bool)
    F[np.clip(v, 0, NC - 1), np.clip(u, 0, NC - 1)] = True
    sq = np.ones((7, 7), bool)
    F = morph(morph(F, sq, 'max'), sq, 'min') > 0.5
    F = filled_largest(F)
    g = max(1, int(round(T_GROW / ((YG1 - YG0) / NC))))
    return morph(F, ellipse_se(2 * g + 1, 2 * g + 1), 'max') > 0.5


def footprint_formula(AS):
    """The first footprint: each column from its top edge down its length plus 1 cm, on a 9 cm cylinder."""
    xs = np.linspace(-SHEET_HALF_W, SHEET_HALF_W, 200)
    _, _, h, _, yt = col_funcs(xs, AS)
    pts = [from_cyl(np.full(120, x / R_REF), np.linspace(y0, y0 - hh - 1.0, 120), np.full(120, R_REF))
           for x, hh, y0 in zip(xs, h, yt)]
    return np.vstack(pts)


def tent(Sk, F):
    """The tent's radius on the NG grid: the concave envelope of the (row-hulled) skin over the footprint grown by
    a ring, its crests capped by arcs (T_RA across, T_RY down), blended to the skin within T_BAND of the
    footprint's edge, softened by T_FINAL, never below the skin."""
    sk = resize(Sk, NC, NC, 'area')
    dy = (YG1 - YG0) / NC
    ha = R_REF * (TH1 - TH0) / NC
    ring = int(round(T_RING / dy))
    D = morph(F, ellipse_se(2 * ring + 1, 2 * ring + 1), 'max') > 0.5
    C = np.where(D, concave_env(sk, D), sk)
    Rd = para_dilate(para_dilate(np.where(D, C, -1e9), T_RA, ha, 1), T_RY, dy, 0)
    Rd = np.where(D, np.maximum(Rd, sk), sk)
    w = smoothstep(0.0, T_BAND, edt(F) * dy)
    s = np.where(F, C + w * (Rd - C), np.where(D, C, sk))
    s = np.maximum(blur(s, T_FINAL / ha, T_FINAL / dy), sk)
    return np.maximum(resize(s, NG, NG, 'cubic'), Sk)


def row_tables(Rt):
    TH = TH0 + (np.arange(NG) + 0.5) * DTH
    j0 = int(np.argmin(np.abs(TH)))
    seg = np.sqrt((0.5 * (Rt[:, 1:] + Rt[:, :-1]) * DTH) ** 2 + np.diff(Rt, axis=1) ** 2)
    pos = np.concatenate([np.zeros((NG, 1)), np.cumsum(seg[:, j0:], 1)], 1)
    neg = np.concatenate([np.zeros((NG, 1)), np.cumsum(seg[:, :j0][:, ::-1], 1)], 1)
    return TH, j0, pos, neg


def th_for(xs, y, tabs):
    """The angle at which the row through height y has arc |xs| from the midline."""
    TH, j0, pos, neg = tabs
    i = np.clip(np.round((YG1 - y) / DY - 0.5).astype(int), 0, NG - 1)
    out = np.zeros(len(xs))
    for n in range(len(xs)):
        out[n] = (np.interp(xs[n], pos[i[n]], TH[j0:]) if xs[n] >= 0
                  else np.interp(-xs[n], neg[i[n]], TH[:j0 + 1][::-1]))
    return out


def row_arcs(D, xs, vs, bv=0.25, bx=0.25):
    out = np.zeros(len(xs))
    rb = np.round(vs / bv).astype(int)
    for r_ in np.unique(rb):
        sel = np.where(rb == r_)[0]
        ub, inv = np.unique(np.round(xs[sel] / bx).astype(int), return_inverse=True)
        C = np.stack([np.bincount(inv, D[sel, j]) for j in range(3)], 1) / np.bincount(inv)[:, None]
        seg = np.r_[0, np.cumsum(np.linalg.norm(np.diff(C, axis=0), axis=1))]
        out[sel] = np.interp(xs[sel], ub * bx, seg) - np.interp(0.0, ub * bx, seg)
    return out


def drape(sh, Rt, AS):
    """Hang each column from its top edge down the tent by arc length; lay the rows round it by arc; fix the rows'
    lengths against the sheet (ROW_FIX_ITERS passes)."""
    xs, vs = sh.xs, sh.vs
    tabs = row_tables(Rt)
    u, sg, h, S, yt = col_funcs(xs, AS)
    a = h * share_w(1 - vs / SHEET_H, S)
    th_v = th_for(xs * ROW_STRETCH, yt - a, tabs)
    bins = np.round(xs / 0.25).astype(int)
    y_v = np.zeros(len(xs))
    for _ in range(2):
        for b in np.unique(bins):
            sel = bins == b
            tc, ytb = float(np.median(th_v[sel])), float(np.median(yt[sel]))
            ys = np.arange(ytb, YG0, -DY)
            r = cyl_sample(Rt, np.full(len(ys), tc), ys)
            sarc = np.r_[0, np.cumsum(np.hypot(np.diff(ys), np.diff(r)))]
            y_v[sel] = np.interp(a[sel], sarc, ys) + (yt[sel] - ytb)
        th_v = th_for(xs * ROW_STRETCH, y_v, tabs)
    D = from_cyl(th_v, y_v, cyl_sample(Rt, th_v, y_v))
    x_in = xs * ROW_STRETCH
    rb = np.round(vs / 0.25).astype(int)
    R_ = np.unique(rb)
    kern = np.exp(-0.5 * (np.arange(-12, 13) * 0.25 / ROW_FIX_SMOOTH) ** 2)
    for _ in range(ROW_FIX_ITERS):
        arc = row_arcs(D, xs, vs)
        fac = np.ones(len(xs))
        for s_ in (1, -1):
            f_r = np.ones(len(R_))
            for j, r_ in enumerate(R_):
                sel = (rb == r_) & (np.sign(xs) == s_)
                if sel.any():
                    e = np.argmax(np.abs(xs[sel]))
                    f_r[j] = np.abs(xs[sel][e]) * ROW_STRETCH / max(abs(arc[sel][e]), 1e-6)
            f_s = np.convolve(np.pad(f_r, 12, mode='edge'), kern / kern.sum(), 'valid')
            sel = np.sign(xs) == s_
            fac[sel] = np.interp(rb[sel], R_, f_s)
        x_in = x_in * fac
        th_v = th_for(x_in, y_v, tabs)
        D = from_cyl(th_v, y_v, cyl_sample(Rt, th_v, y_v))
    return D, h - a


def soft_folds(xs, vs):
    """Seeded soft folds (Gaussian ridges or valleys along short lines), evaluated on a dense 0.5 mm grid and
    interpolated to the vertices, so any mesh sees the same folds."""
    gx = np.round(np.arange(-SHEET_HALF_W, SHEET_HALF_W + 1e-9, 0.05), 4)
    gv = np.round(np.arange(0.0, SHEET_H + 1e-9, 0.05), 4)
    X, V = np.meshgrid(gx, gv)
    xmax = SHEET_HALF_W
    draws = soft_fold_draws()
    folds, i = [], 0
    for sgn in (-1, 1):
        for x0, ang, L in ((1.0, -62, 4.5), (2.2, -48, 3.5)):
            dj, lf, s, am = draws[i]; i += 1
            folds.append((sgn * x0, SHEET_H - 1.2, sgn, ang + dj, L * lf, 1.0, s * am))
        xc = sgn * (xmax - 0.7)
        dj, lf, s, am = draws[i]; i += 1
        folds.append((xc, SHEET_H - 0.8, -sgn, -12 + dj, 3.0 * lf, SOFT_GATHER, s * am))
        dj, lf, s, am = draws[i]; i += 1
        folds.append((xc, 0.8, -sgn, 18 + dj, 3.0 * lf, SOFT_GATHER, s * am))
    f = np.zeros(X.shape)
    for x0, v0, sx, ang, L, g, amp in folds:
        a = math.radians(ang)
        d = (sx * math.cos(a), math.sin(a))
        t = (X - x0) * d[0] + (V - v0) * d[1]
        nrm = -(X - x0) * d[1] + (V - v0) * d[0]
        f += g * amp * np.clip(1 - t / L, 0, 1) ** 1.5 * smoothstep(-0.5, 0.3, t) * np.exp(-nrm ** 2 / (2 * SOFT_W ** 2))
    # none within SOFT_EDGE of the sheet's outline (the sewn bindings), full from twice that in
    edge = np.minimum(np.minimum(X + xmax, xmax - X), np.minimum(V, SHEET_H - V)) + 0.1
    f = SOFT_AMP * f * smoothstep(SOFT_EDGE, 2 * SOFT_EDGE, edge)
    return bilinear(f, (xs + xmax) / 0.05, vs / 0.05)


def turn_under_chin(Pw, xs, vs):
    """The lowest FOLD_LEN cm of every column bent back about its crease, isometric along the column."""
    th0 = math.radians(FOLD_ANG)
    L, R = FOLD_LEN, FOLD_R
    out = Pw.copy()
    xmax = np.abs(xs).max()
    bins = np.round(xs / 0.25).astype(int)
    ub = np.unique(bins)
    cps, d0s, ok = np.zeros((len(ub), 3)), np.zeros((len(ub), 3)), np.zeros(len(ub), bool)
    for k, b in enumerate(ub):
        col = bins == b
        near = col & (np.abs(vs - L) < 0.3)
        above = col & (np.abs(vs - (L + 0.8)) < 0.3)
        if near.sum() and above.sum():
            cps[k], d0s[k], ok[k] = Pw[near].mean(0), Pw[near].mean(0) - Pw[above].mean(0), True
    xb = ub * 0.25
    for arr in (cps, d0s):
        for j in range(3):
            arr[:, j] = np.interp(xb, xb[ok], arr[ok, j])
    Wg = np.exp(-0.5 * ((xb[:, None] - xb[None]) / 0.75) ** 2)
    cps_s, d0s_s = (Wg @ cps) / Wg.sum(1, keepdims=True), (Wg @ d0s) / Wg.sum(1, keepdims=True)
    cps_s[:, 0] = cps[:, 0]
    for k, b in enumerate(ub):
        below = (bins == b) & (vs < L)
        if not below.any():
            continue
        cp = cps_s[k]
        d0 = d0s_s[k].copy()
        d0[0] = 0.0
        d0 /= np.linalg.norm(d0)
        nout = np.array([0.0, -d0[2], d0[1]])
        if nout[2] < 0:
            nout = -nout
        th = th0 * (FOLD_SIDE + (1 - FOLD_SIDE) * (1 - smoothstep(0.35 * xmax, xmax, abs(b * 0.25))))
        q = Pw[below] - cp
        sp_ = L - vs[below]
        sn = q @ nout
        sx = Pw[below, 0]
        sb = np.minimum(sp_, R * th)
        g_d = R * np.sin(sb / R) + (sp_ - sb) * np.cos(th)
        g_n = -(R * (1 - np.cos(sb / R)) + (sp_ - sb) * np.sin(th))
        nn = np.outer(np.sin(sb / R), d0) + np.outer(np.cos(sb / R), nout)
        new = cp + np.outer(g_d, d0) + np.outer(g_n, nout) + nn * sn[:, None]
        new[:, 0] = sx
        out[below] = new
    return out


def clear_skin(sh, face, Pw):
    sz = face.skin_z(Pw[:, 0], Pw[:, 1])
    need = np.where(sz > -1e8, np.maximum(0.0, CLEAR - (Pw[:, 2] - sz)), 0.0)
    e0, e1 = sh.E[:, 0], sh.E[:, 1]
    for _ in range(60):
        need = np.maximum(need, 0.97 * np.bincount(e0, need[e1], sh.n) / np.maximum(sh.cnt, 1))
    Pw = Pw.copy()
    Pw[:, 2] += need
    return Pw


def base_surface(sh, face, AS):
    """The base drape: tent from a formula footprint, drape, tent again from the drape's own footprint, drape;
    then the soft folds, the turn under the chin and the clearance."""
    Sk = skin_radius(face)
    Sk = np.maximum(Sk, hull_rows(Sk))
    F = footprint_of(footprint_formula(AS))
    for _ in range(2):
        D, vs_new = drape(sh, tent(Sk, F) + GAP, AS)
        F = footprint_of(D)
    ND = sh.normals(D)
    Pw = D + soft_folds(sh.xs, sh.vs)[:, None] * ND
    Pw = turn_under_chin(Pw, sh.xs, vs_new)
    return clear_skin(sh, face, Pw)


# =====================================================================================================================
# The fabric field on the flat sheet and the bakes
# =====================================================================================================================
def smooth_apex(sh, Pw, it):
    """The tent's apex over the nose tip smoothed (within 2.5 cm of the midline, 1.5-6 cm below the top edge;
    each vertex moves at most 1.5 mm)."""
    top = sh.vs.max() - sh.vs
    wgt = (1 - smoothstep(1.5, 2.5, np.abs(sh.xs))) * smoothstep(1.0, 2.0, top) * (1 - smoothstep(5.0, 6.5, top))
    mv = (sh.lowpass(Pw, it, wgt < 1e-3) - Pw) * wgt[:, None]
    n = np.linalg.norm(mv, axis=1, keepdims=True)
    return Pw + mv * np.minimum(1, 0.15 / np.maximum(n, 1e-9))


def fill(A, ok, it=6):
    """Extend values past the valid region by neighbour averages (texture filtering at the outline)."""
    A = A.copy()
    o = ok.astype(np.float64)

    def box(X):
        p = np.pad(X, [(1, 1), (1, 1)] + [(0, 0)] * (X.ndim - 2))
        return sum(p[1 + i:p.shape[0] - 1 + i, 1 + j:p.shape[1] - 1 + j] for i in (-1, 0, 1) for j in (-1, 0, 1))
    for _ in range(it):
        s = box(A * (o[..., None] if A.ndim == 3 else o))
        w = box(o)
        new = (w > 0) & (o == 0)
        A[new] = s[new] / (w[new][:, None] if A.ndim == 3 else w[new])
        o = np.maximum(o, (w > 0).astype(np.float64))
    return A


def bake_grid(sh, Pw, Nw):
    xmax, vmax, hg = SHEET_HALF_W, SHEET_H, BAKE_TEXEL
    XA = -xmax - 4 * hg
    n = int(np.ceil((2 * xmax + 8 * hg) / hg))
    nr = int(np.ceil((vmax + 8 * hg) / hg))
    V2 = np.c_[(sh.xs - XA) / hg, (vmax + 4 * hg - sh.vs) / hg]
    _, (yy, xx), sub = raster(V2, np.zeros(sh.n), sh.I, np.c_[Pw, Nw], n, nr)
    Pg, Ng, ok = np.zeros((nr, n, 3)), np.zeros((nr, n, 3)), np.zeros((nr, n), bool)
    Pg[yy, xx], Ng[yy, xx], ok[yy, xx] = sub[:, :3], sub[:, 3:6], True
    Ng /= np.linalg.norm(Ng, axis=2, keepdims=True) + 1e-9
    XS = np.broadcast_to(XA + (np.arange(n) + 0.5) * hg, (nr, n))
    VS = np.broadcast_to((vmax + 4 * hg - (np.arange(nr) + 0.5) * hg)[:, None], (nr, n))
    return dict(P=Pg, N=Ng, ok=ok, XS=XS, VS=VS, XA=XA, V0=vmax + 4 * hg)


def field(u, h, a, ak, AS, sg, with_sag=True):
    """The fabric's relief d (cm along the base normal) and the layer count, per texel: knife pleats as clapboard
    (each panel rising from recessed under the fold above to proud at its own lip), the step at each fold a skewed
    S, the lip's roll, billow, the sag of the bottom panel, the hidden return layers' thickness, wrinkles, the sewn
    bands; none in the top binding and the hem."""
    P = CLOTH
    xmax = SHEET_HALF_W
    ramp = smoothstep(0.0, 0.2, u) * sg
    D = np.array([np.interp(u, UK, P['D'][k]) for k in range(3)]) * (1 + AS['D'] * ramp)
    ww = np.array([np.interp(u, UK, P['ww'][k]) for k in range(3)]) * (1 + AS['ww'] * ramp)
    ov = np.interp(u, UK, P['ov']) * (1 + AS['ov'] * ramp)
    side = smoothstep(0.0, P['bind'], (1 - u) * xmax)
    press = P['bind_k'] + (1 - P['bind_k']) * side
    D = D * press
    ww = np.maximum(ww * press[None], 0.03)
    bnd = [np.zeros_like(a), ak[0], ak[1], ak[2], h]
    d = np.zeros_like(a)
    Dmax = float(np.max(D))
    for k in range(3):
        top, e, bot = bnd[k], bnd[k + 1], bnd[k + 2]
        above = 0.5 * D[k] * np.clip((a - top) / np.maximum(e - top, 1e-3), 0, 1)
        step = 1 - (1 - np.clip((a - e) / ww[k], 0, 1)) ** P['skew']
        below = 0.5 * D[k] - D[k] * step + 0.5 * D[k] * np.clip((a - e) / np.maximum(bot - e, 1e-3), 0, 1)
        d += np.where(a <= e, above, below)
        d += P['roll'] * press * D[k] / max(Dmax, 1e-6) * np.exp(-((a - e + 0.06) / 0.05) ** 2)
    for j in range(1, 4):
        top, bot = bnd[j], bnd[j + 1]
        q = np.clip((a - top) / np.maximum(bot - top, 1e-3), 0, 1)
        d += P['B'] * np.clip((bot - top) / 2.0, 0, 1) * np.sin(np.pi * q) * ((a > top) & (a < bot)) * side
    if with_sag:
        r3 = (a - ak[2]) / P['sag_w']
        d -= P['sag'] * smoothstep(0.0, 1.0, r3) * (a > ak[2]) * (1 - smoothstep(0.75, 1.0, u)) * smoothstep(0.3, 0.9, h - a)
    L = np.ones_like(a)
    for k in range(3):
        L += 2 * ((a < ak[k]) & (a > ak[k] - ov))
    d += blur(P['th'] * (L - 1), 0.15 / BAKE_TEXEL)
    wr = (P['wr'] * noise(a.shape, P['wr_sx'], P['wr_sy'], WRINKLE_SEEDS[0])
          + P['wr2'] * noise(a.shape, P['wr2_sx'], P['wr2_sy'], WRINKLE_SEEDS[1]))
    d += wr * side * smoothstep(0.6, 1.2, a) * smoothstep(0.4, 0.8, h - a)
    d *= smoothstep(0.2, 0.5, a) * smoothstep(0.2, 0.5, h - a)
    for w_, hgt, rows, dist in ((P['tb_w'], P['tb_h'], P['tb_rows'], a), (P['bb_w'], P['bb_h'], P['bb_rows'], h - a)):
        d += hgt * (1 - smoothstep(w_ - 0.12, w_ + 0.08, dist)) * smoothstep(0.0, 0.06, dist)
        for r_ in rows:
            d -= 0.35 * hgt * np.exp(-((dist - r_) / 0.03) ** 2)
    d = blur(d, P['round'] / BAKE_TEXEL)
    return d, L


def horizons(d, gx, gv, reach, naz=8):
    """The sine of the relief's horizon elevation per azimuth (the field as a height field over the base's tangent
    plane, distances through the local metric gx, gv)."""
    h, w = d.shape
    jj, ii = np.meshgrid(np.arange(w, dtype=np.float64), np.arange(h, dtype=np.float64))
    out = np.zeros((naz, h, w))
    for k in range(naz):
        phi = 2 * np.pi * k / naz
        best = np.zeros((h, w))
        for s in np.geomspace(0.02, reach, 22):
            up = bilinear(d, jj + s * math.cos(phi) / gx / BAKE_TEXEL, ii - s * math.sin(phi) / gv / BAKE_TEXEL) - d
            best = np.maximum(best, up / np.sqrt(s * s + up * up))
        out[k] = np.clip(best, 0, 1)
    return out


def global_ao(face, Pv, Nv, I):
    """Per vertex, cosine-weighted visibility over AO_DIRS directions against the mask, the face (without its
    covered centre) and the head proxy (orthographic shadow maps)."""
    Vo = np.vstack([Pv, face.P, face.HP])
    To = np.vstack([I, face.OCC + len(Pv), face.HI + len(Pv) + len(face.P)])
    k = np.arange(AO_DIRS) + 0.5
    zz = 1 - 2 * k / AO_DIRS
    rr = np.sqrt(1 - zz ** 2)
    th = np.pi * (1 + 5 ** 0.5) * k
    acc, wsum = np.zeros(len(Pv)), np.zeros(len(Pv))
    n, ext = AO_RES, AO_EXTENT
    for dvec in np.c_[rr * np.cos(th), rr * np.sin(th), zz]:
        cw = Nv @ dvec
        if (cw > 0).sum() == 0:
            continue
        a = np.cross(dvec, [0, 1, 0] if abs(dvec[1]) < 0.9 else [1, 0, 0])
        a /= np.linalg.norm(a)
        b = np.cross(dvec, a)
        V2 = np.c_[(Vo @ a + ext) / (2 * ext) * n, (Vo @ b + ext) / (2 * ext) * n]
        z = Vo @ dvec
        zb, _, _ = raster(V2, z, To, np.zeros((len(Vo), 1)), n, n)
        px = np.clip(V2[:len(Pv)].astype(int), 0, n - 1)
        vis = zb[px[:, 1], px[:, 0]] <= z[:len(Pv)] + AO_BIAS
        wv = np.clip(cw, 0, None)
        acc += wv * vis
        wsum += wv
    return acc / np.maximum(wsum, 1e-9)


def bake(sh, face, Pw0, AS):
    P = CLOTH
    Pw = smooth_apex(sh, Pw0, P['apex_smooth'])
    Nw = sh.normals(sh.lowpass(Pw, P['n_smooth'], sh.bnd))
    G = bake_grid(sh, Pw, Nw)
    ok, XS, VS = G['ok'], G['XS'], G['VS']
    u, sg, h, S, _ = col_funcs(XS, AS)
    a = h * share_w(1 - VS / SHEET_H, S)
    ak = h * S
    sgn = np.sign(XS)
    d, L = field(u, h, a, ak, AS, sgn)
    d_field = d.copy()
    dx = AS['crease_dx']
    d += P['crease_amp'] * np.exp(-(XS - dx) ** 2 / (2 * (0.25 * P['crease_w']) ** 2)) * smoothstep(0.5, 3.5, a) * smoothstep(0.0, 1.5, h - a)
    d += (P['ridge_amp'] * np.exp(-np.abs(XS - dx) / P['ridge_w']) * smoothstep(0.15, 0.5, a)
          * (1 - smoothstep(P['ridge_len'] * 0.5, P['ridge_len'], a)))
    df = fill(np.where(ok, d, 0), ok)
    # the base's frame on the grid
    Pf = fill(G['P'], ok)
    Tx = np.gradient(Pf, BAKE_TEXEL, axis=1)
    Tv = -np.gradient(Pf, BAKE_TEXEL, axis=0)
    N = G['N']
    ex = Tx - (Tx * N).sum(2, keepdims=True) * N
    ex /= np.linalg.norm(ex, axis=2, keepdims=True) + 1e-9
    gx = blur(np.linalg.norm(Tx, axis=2), 0.3 / BAKE_TEXEL) + 1e-3
    gv = blur(np.linalg.norm(Tv, axis=2), 0.3 / BAKE_TEXEL) + 1e-3
    ddx = np.gradient(df, BAKE_TEXEL, axis=1) / gx
    ddv = -np.gradient(df, BAKE_TEXEL, axis=0) / gv
    nm = np.dstack([-ddx, -ddv, np.ones_like(ddx)])
    nm /= np.linalg.norm(nm, axis=2, keepdims=True)
    H8 = horizons(df, gx, gv, P['hz_reach']) * np.interp(u, UK, P['shadow_u'])[None]
    ao_f = (1 - H8 ** 2).mean(0)
    side = smoothstep(0.0, P['bind'], (1 - u) * SHEET_HALF_W)
    bindf = np.maximum(1 - side, np.maximum(1 - smoothstep(0.6, 1.0, a), 1 - smoothstep(0.35, 0.6, h - a)))
    albf = 1 + P['alb_layers'] * (L - 1) / 2
    albf = albf * (1 + P['alb_band_top'] * (1 - smoothstep(P['tb_w'] - 0.15, P['tb_w'] + 0.15, a)))
    albf = albf * (1 + P['alb_seam'] * (1 - smoothstep(0.3, 0.8, (1 - u) * SHEET_HALF_W)))
    for k in range(3):
        albf = albf * (1 + P['alb_lip'] * P['alb_lip_w'][k] * np.interp(u, UK, P['alb_lip_u'])
                       * np.exp(-((a - ak[k] + P['lip_c']) / P['lip_s']) ** 2))
    albf = blur(albf, 0.1 / BAKE_TEXEL)
    albf = albf * (1 + P['tone'] * (0.7 * noise(albf.shape, 2.5, 2.0, TONE_SEEDS[0]) + 0.3 * noise(albf.shape, 1.0, 0.8, TONE_SEEDS[1])))
    T1 = fill(np.dstack([nm[..., 0], nm[..., 1], ao_f, bindf]), ok, 8)
    T2 = fill(np.moveaxis(H8[[0, 4, 2, 6]], 0, 2), ok, 8)
    albf = fill(albf, ok, 8)
    # the coarse mesh: the base plus the relief low-passed (1.5 mm), without the bottom panel's sag (shading only)
    d_ns, _ = field(u, h, a, ak, AS, sgn, with_sag=False)
    dl = blur(df - fill(np.where(ok, d_field - d_ns, 0), ok), 0.15 / BAKE_TEXEL)
    gxv = (sh.xs - G['XA']) / BAKE_TEXEL - 0.5
    gyv = (G['V0'] - sh.vs) / BAKE_TEXEL - 0.5
    Pv = Pw + bilinear(dl, gxv, gyv)[:, None] * Nw
    exv = bilinear(ex, gxv, gyv)
    exv = exv - (exv * Nw).sum(1, keepdims=True) * Nw
    exv /= np.linalg.norm(exv, axis=1, keepdims=True) + 1e-9
    aog = global_ao(face, Pv, Nw, sh.I)
    return dict(P=Pv, N=Nw, EX=exv, AOG=aog, T1=T1, T2=T2, ALB=albf, XA=G['XA'], V0=G['V0'])


# =====================================================================================================================
# The cords
# =====================================================================================================================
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
    lift = ((CORD_R + CORD_LIFT) * smoothstep(0.0, 0.2, t[:, 0]))[1:-1]
    P = a + (b - a) * t
    for _ in range(200):
        P[1:-1] = push(P[1:-1], lift)
        P[1:-1] = 0.5 * P[1:-1] + 0.25 * (P[:-2] + P[2:])
    P[1:-1] = push(P[1:-1], lift)
    P = P + 4 * CORD_SAG * (t * (1 - t)) * np.array([0, -1.0, 0])
    P[1:-1] = push(P[1:-1], lift)
    return P


def cords(sh, face, A):
    """The four cords, their tabs set on the shipped mesh `A` (the kept grid lines of `resample`), not on the computed
    grid: a tab taken from a vertex of the computed grid that the shipped mesh lacks would lie off its straightened
    side edge. Each tab is the point at TAB_FROM of the side edge's arc length, its position and the vertex normal of
    the shipped mesh interpolated between the edge's two kept vertices there, moved TAB_BEHIND behind the sheet along
    that normal (or the mean of the shipped vertices TAB_IN in along the row near it, when there are any; on this grid
    there are none, the nearest column lying farther in)."""
    P, vid = A['P'], A['VID']
    N = vertex_normals(P, A['I'])
    xs, vs = sh.xs[vid], sh.vs[vid]
    nc = len(KEPT_COLS)
    out = []
    for sgn, col in ((1, nc - 1), (-1, 0)):
        idx = np.arange(len(KEPT_ROWS)) * nc + col
        Q = P[idx]
        s = np.r_[0, np.cumsum(np.linalg.norm(np.diff(Q, axis=0), axis=1))]
        for which, f in zip(('lower', 'upper'), TAB_FROM):
            k = min(int(np.searchsorted(s, f * s[-1], side='right')) - 1, len(s) - 2)
            w = (f * s[-1] - s[k]) / (s[k + 1] - s[k])
            a, b = idx[k], idx[k + 1]
            n = (1 - w) * N[a] + w * N[b]
            n /= np.linalg.norm(n)
            v = (1 - w) * vs[a] + w * vs[b]
            near = np.where((np.abs(vs - v) < 0.3) & (np.abs(np.abs(xs) - (np.abs(xs[a]) - TAB_IN)) < 0.2)
                            & (np.sign(xs) == sgn))[0]
            tab = (P[near].mean(0) if len(near) else (1 - w) * P[a] + w * P[b]) - TAB_BEHIND * n
            anchor = face.P[454] * [sgn, 1, 1] + np.asarray(ANCHOR_OFF[which]) * [sgn, 1, 1]
            out.append((f'{sgn:+d} {which}', cord(face, tab, anchor)))
    return out


# =====================================================================================================================
# Output: the Rust constants, the PNG maps, and reading them back
# =====================================================================================================================
def f32(x):
    """The shortest decimal that reads back as the same f32."""
    s = np.format_float_positional(np.float32(x), unique=True, trim='0')
    return s


def rs_array(name, doc, ty, rows):
    # `static`, not `const`: clippy's large_const_arrays fires on a `const` array of this size
    lines = [f'/// {doc}', '#[rustfmt::skip]', f'pub(crate) static {name}: {ty} = [']
    for r in rows:
        lines.append('    [' + ', '.join(r) + '],' if isinstance(r, list) else f'    {r},')
    lines.append('];')
    return '\n'.join(lines)


def resample(A, sh):
    """The mesh on the kept grid lines: the kept vertices' positions, normals, tangents, map coordinates and baked
    occlusion bit for bit, and two triangles per kept cell. The surface is computed on the full 69 x 35 grid because
    the drape's smoothing, clearances and soft folds run on that grid; the maps read only map coordinates, so a
    subset of the vertices samples them at the same places. Vertices are row-major over the kept rows, then the kept
    columns; cells row-major. For a cell with corners a (row i, column j), b (i, j + 1), c (i + 1, j) and
    d (i + 1, j + 1), diagonal '1' gives the triangles (a, b, d), (a, d, c) and '0' gives (a, b, c), (b, d, c), both
    counter-clockwise seen from the front as the full grid's are."""
    nx = len(np.unique(sh.xs))
    nc = len(KEPT_COLS)
    assert len(KEPT_DIAGONALS) == (len(KEPT_ROWS) - 1) * (nc - 1)
    vid = np.array([r * nx + c for r in KEPT_ROWS for c in KEPT_COLS])
    tris = []
    for i in range(len(KEPT_ROWS) - 1):
        for j in range(nc - 1):
            a, b, c, d = i * nc + j, i * nc + j + 1, (i + 1) * nc + j, (i + 1) * nc + j + 1
            tris += [(a, b, d), (a, d, c)] if KEPT_DIAGONALS[i * (nc - 1) + j] == '1' else [(a, b, c), (b, d, c)]
    out = dict(A)
    for k in ('P', 'N', 'EX', 'UV', 'AOG'):
        out[k] = A[k][vid]
    out['I'] = np.array(tris, np.int64)
    out['VID'] = vid
    return out


def write_rs(path, A, cords_):
    nv, nt = len(A['P']), len(A['I'])
    head = f"""// SPDX-License-Identifier: GPL-3.0-or-later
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
// making is draped over, the occluders of the occlusion baked into it and the
// anchors of its cords; what is below is that mask's mesh (positions, normals,
// tangents, texture coordinates, baked occlusion, triangles: {nv} vertices and
// {nt} triangles, a subset of the grid lines of the denser grid the mask was
// computed on), its cords and its head proxy, each number written as the
// shortest decimal that reads as the same `f32`.
//
// Generated by crates/garim-render/tools/maskgen.py from
// assets/covers/health-mask/geometry_pipeline_metadata_landmarks.pbtxt; do not edit.

//! The 3D dental mask: a rigid mesh in the canonical face's frame (cm; x
//! right, y up, z out of the face), placed per frame by one rotation, one
//! translation and one scale.

/// Vertices of the mask's mesh.
pub(crate) const VERTEX_COUNT: usize = {nv};
/// Triangles of the mask's mesh.
pub(crate) const TRIANGLE_COUNT: usize = {nt};
/// Width and height of the three maps in texels.
pub(crate) const MAP_SIZE: [usize; 2] = [{A['map_w']}, {A['map_h']}];
/// The albedo map's 0 and 255 as albedo factors.
pub(crate) const ALBEDO_RANGE: [f32; 2] = [{f32(ALBEDO_RANGE[0])}, {f32(ALBEDO_RANGE[1])}];
/// The head proxy's centre (cm): the ellipsoid that hides the mask's back faces.
pub(crate) const HEAD_PROXY_CENTRE: [f32; 3] = [{', '.join(f32(x) for x in PROXY_C)}];
/// The head proxy's radii along x, y and z (cm).
pub(crate) const HEAD_PROXY_RADII: [f32; 3] = [{', '.join(f32(x) for x in PROXY_R)}];
"""
    parts = [head]
    v3 = lambda M: [[f32(x) for x in r] for r in M]  # noqa: E731
    parts.append(rs_array('POSITIONS', 'Vertex positions (cm).', '[[f32; 3]; VERTEX_COUNT]', v3(A['P'])))
    parts.append(rs_array('NORMALS', 'The base surface\'s unit normal per vertex (the normal map\'s z).',
                          '[[f32; 3]; VERTEX_COUNT]', v3(A['N'])))
    parts.append(rs_array('TANGENTS', 'The unit tangent along the fabric row per vertex (the normal map\'s x).',
                          '[[f32; 3]; VERTEX_COUNT]', v3(A['EX'])))
    parts.append(rs_array('UVS', 'Map coordinates per vertex (0..1 across, 0..1 down; texel centres at (i + 0.5) / size).',
                          '[[f32; 2]; VERTEX_COUNT]', [[f32(x) for x in r] for r in A['UV']]))
    parts.append(rs_array('OCCLUSION', 'Baked ambient visibility per vertex (0..1).', '[f32; VERTEX_COUNT]',
                          [f32(x) for x in A['AOG']]))
    parts.append(rs_array('TRIANGLES', 'Vertex indices, counter-clockwise seen from the front.',
                          '[[u16; 3]; TRIANGLE_COUNT]', [[str(int(x)) for x in r] for r in A['I']]))
    names = [n for n, _ in cords_]
    parts.append(f'/// The cords in the order {", ".join(names)} (side of x, tab).')
    parts.append(rs_array('CORDS', f'Each cord as {CORD_N} points from its tab on the mask to its anchor behind the ear (cm).',
                          f'[[[f32; 3]; {CORD_N}]; 4]',
                          ['[' + ', '.join('[' + ', '.join(f32(x) for x in p) + ']' for p in P) + ']' for _, P in cords_]))
    txt = '\n'.join(parts) + '\n'
    with open(path, 'w', newline='\n') as f:
        f.write(txt)


def png_bytes(img):
    img = np.ascontiguousarray(img, np.uint8)
    h, w = img.shape[:2]
    ch = 1 if img.ndim == 2 else img.shape[2]
    ctype = {1: 0, 3: 2, 4: 6}[ch]
    raw = b''.join(b'\x00' + img[i].tobytes() for i in range(h))

    def chunk(t, d):
        return struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d) & 0xffffffff)
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, ctype, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(raw, 9)) + chunk(b'IEND', b''))


def rs_read(path):
    """The constants of mask_mesh.rs as arrays."""
    with open(path) as f:
        txt = f.read()
    out = {}
    for name, body in re.findall(r'pub\(crate\) (?:const|static) (\w+): [^=]+= (\[.*?\]);\n', txt, re.S):
        nums = [float(x) for x in re.findall(r'-?\d+(?:\.\d+)?(?:e-?\d+)?', body)]
        out[name] = np.array(nums, np.float32)
    nv = int(re.search(r'VERTEX_COUNT: usize = (\d+)', txt).group(1))
    return dict(P=out['POSITIONS'].reshape(nv, 3), N=out['NORMALS'].reshape(nv, 3), EX=out['TANGENTS'].reshape(nv, 3),
                UV=out['UVS'].reshape(nv, 2), AOG=out['OCCLUSION'], I=out['TRIANGLES'].astype(np.int32).reshape(-1, 3),
                CORDS=out['CORDS'].reshape(4, CORD_N, 3), ALB_RANGE=out['ALBEDO_RANGE'],
                MAP_SIZE=out['MAP_SIZE'].astype(int))


def raw_read(path, h, w, ch):
    with open(path, 'rb') as f:
        img = np.frombuffer(f.read(), np.uint8).reshape(h, w, ch)
    return img[..., 0] if ch == 1 else img


def save_npz(path, arrays):
    """np.savez's format with fixed member dates (so the bytes do not depend on the time of the run)."""
    import io
    import zipfile
    with zipfile.ZipFile(path, 'w', zipfile.ZIP_STORED) as z:
        for k, v in arrays.items():
            buf = io.BytesIO()
            np.lib.format.write_array(buf, np.asanyarray(v), allow_pickle=False)
            z.writestr(zipfile.ZipInfo(k + '.npy', date_time=(1980, 1, 1, 0, 0, 0)), buf.getvalue())


def u8(x, lo, hi):
    return np.round(np.clip((x - lo) / (hi - lo), 0, 1) * 255).astype(np.uint8)


def main():
    outdir = os.environ.get('GARIM_MASKGEN_OUT')
    if not outdir:
        sys.exit('set GARIM_MASKGEN_OUT to a scratch directory outside the repository for the outputs')
    os.makedirs(outdir, exist_ok=True)
    face = Face()
    sh = Sheet()
    AS = asym_values()
    Pw = base_surface(sh, face, AS)
    B = bake(sh, face, Pw, AS)
    # the shipped maps: MAP_W texels across (same texel both ways), 8 bits per channel
    h0, w0 = B['T1'].shape[:2]
    mh = int(round(h0 * MAP_W / w0))
    hg = BAKE_TEXEL * w0 / MAP_W
    T1 = resize(B['T1'], MAP_W, mh, 'area')
    T2 = resize(B['T2'], MAP_W, mh, 'area')
    ALB = resize(B['ALB'], MAP_W, mh, 'area')
    t1 = np.dstack([u8(T1[..., 0], -1, 1), u8(T1[..., 1], -1, 1), u8(T1[..., 2], 0, 1), u8(T1[..., 3], 0, 1)])
    uv = np.c_[(sh.xs - B['XA']) / hg / MAP_W, (B['V0'] - sh.vs) / hg / mh]
    A = dict(P=B['P'], N=B['N'], EX=B['EX'], UV=uv, AOG=B['AOG'], I=sh.I, XA=B['XA'], V0=B['V0'], HG=hg,
             map_w=MAP_W, map_h=mh)
    A = resample(A, sh)
    cs = cords(sh, face, A)
    write_rs(os.path.join(outdir, 'mask_mesh.rs'), A, cs)
    maps = (('dental_detail.rgba', 'mask_t1.png', t1), ('dental_horizon.rgba', 'mask_t2.png', u8(T2, 0, 1)),
            ('dental_albedo.gray', 'mask_alb.png', u8(ALB, *ALBEDO_RANGE)))
    for raw_nm, png_nm, im in maps:
        with open(os.path.join(outdir, raw_nm), 'wb') as f:
            f.write(np.ascontiguousarray(im, np.uint8).tobytes())
        with open(os.path.join(outdir, png_nm), 'wb') as f:
            f.write(png_bytes(im))
    # read back what would ship; the map origin is not shipped, so it is taken from memory, rounded to f32 as the
    # read-back of the earlier file that carried it was
    R = rs_read(os.path.join(outdir, 'mask_mesh.rs'))
    XA, V0, HG = (float(np.float32(A[k])) for k in ('XA', 'V0', 'HG'))
    mw, mh2 = R['MAP_SIZE']
    npz = dict(P=R['P'], N=R['N'], EX=R['EX'], UV=R['UV'], I=R['I'], AOG=R['AOG'],
               XY=np.c_[R['UV'][:, 0] * HG * mw + XA, V0 - R['UV'][:, 1] * HG * mh2].astype(np.float32),
               T1=raw_read(os.path.join(outdir, 'dental_detail.rgba'), mh2, mw, 4),
               T2=raw_read(os.path.join(outdir, 'dental_horizon.rgba'), mh2, mw, 4),
               ALB=raw_read(os.path.join(outdir, 'dental_albedo.gray'), mh2, mw, 1), ALB_RANGE=R['ALB_RANGE'],
               XA=np.float32(XA), V0=np.float32(V0), HG=np.float32(HG))
    for i, (nm, P) in enumerate(cs):
        npz[f'cord{i}'] = R['CORDS'][i]
        npz[f'cord{i}_id'] = nm
    save_npz(os.path.join(outdir, 'mask.npz'), npz)
    names = ['mask_mesh.rs', 'dental_detail.rgba', 'dental_horizon.rgba', 'dental_albedo.gray', 'mask_t1.png',
             'mask_t2.png', 'mask_alb.png', 'mask.npz']
    hs = []
    for nm in names:
        with open(os.path.join(outdir, nm), 'rb') as f:
            hs.append(f'{hashlib.sha256(f.read()).hexdigest()}  {nm}')
    with open(os.path.join(outdir, 'hashes.txt'), 'w') as f:
        f.write('\n'.join(hs) + '\n')
    print('\n'.join(hs))
    print('vertices', len(R['P']), 'triangles', len(R['I']), 'maps', t1.shape, 'numpy', np.__version__)
    with open(os.path.join(outdir, 'open_log.txt'), 'w') as f:
        f.write('\n'.join(_OPENED) + '\n')


if __name__ == '__main__':
    main()
