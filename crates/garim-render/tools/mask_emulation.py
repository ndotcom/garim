# SPDX-License-Identifier: GPL-3.0-or-later
"""Writes the fixtures of `drawn_mask_matches_the_emulation_on_synthetic_poses`
(`tests/fixtures/mask_emulation/`): the synthetic mask of `src/hooks.rs`
(subdivision 1) drawn at five poses into 64x64 frames by an independent
emulation of the mask's draw, written from the formulas of the design (D4,
R1, R9) with the Python standard library only.

What is emulated, and how exactly:
- placement, projection, snapping, the depth of a triangle and the head
  proxy's depth are computed in IEEE single precision (every operation
  rounded to f32, in the product's order), so the coverage is the
  product's bit for bit;
- the inside test (exact integers, top-left rule), the nearest fragment per
  sample (ties to the lower triangle) and the back-face rule;
- the shading, the tone curve and the cords in double precision, from the
  formulas, not from the product's table: the comparison allows 2 levels
  on fully covered pixels, and checks the cords within one pixel.

Output per pose k: `pose<k>.bgra`, 64 x 64 x 4 bytes, B, G, R of the frame
after the draw over a flat background, and in the fourth byte the pixel's
coverage (0..4), plus 0x10 where a cord has alpha > 0 and 0x20 where it has
alpha >= 0.5. `poses.txt`: per line the 13 f32 bit patterns (rotation
row-major, translation, scale) and the scene light's value x, in hex.

The light (the product's `light_for`): x not finite is 0, else clamped to
+-X_MAX; the base light [x, y, y], y = sqrt((1 - x^2) / 2); turned by the
shortest rotation taking the camera axis (0, 0, -1) onto the ray to the
head (built here from its axis and angle with trigonometry, not in the
product's Rodrigues form; none when the translation is zero, not finite or
not in front of the camera); then an up part under KEY_UP is set to KEY_UP
and the other two scaled to keep the unit length.

    python3 -I crates/garim-render/tools/mask_emulation.py crates/garim-render/tests/fixtures/mask_emulation
"""
import math
import os
import struct
import sys

W = H = 64
BACKGROUND = (40, 60, 80)
UNIT = 1 << 16
SUBSAMPLES = [(-32, -96), (96, -32), (-96, 32), (32, 96)]
OFFSETS = [(0, 0)] + SUBSAMPLES
TAN_HALF_FOV = None  # set below, as f32
PROXY_C, PROXY_R = (0.0, 0.0, -4.0), (5.0, 4.0, 3.5)

LOOK = dict(amb=0.48, kd=0.66, wrap=0.3, hemi=0.35, sigma=0.25, ao_k=1.0, aog_k=0.3, nmap=1.0, alb_gain=0.64)
COLOUR = (0.85499, 0.86316, 0.87962)  # linear B, G, R
LUMA = (0.0722, 0.7152, 0.2126)  # B, G, R
KEY_UP = 0.35
X_MAX = 0.25
ALB_RANGE = (0.8, 1.4)
CORD_R, EPS_HEAD, EPS_MASK = 0.10, 0.25, 0.12


def f(x):
    """Rounds to the nearest f32."""
    return struct.unpack('<f', struct.pack('<f', x))[0]


TAN_HALF_FOV = f(0.6128008)


def fdot(a, b):
    return f(f(f(a[0] * b[0]) + f(a[1] * b[1])) + f(a[2] * b[2]))


# ---------------------------------------------------------------- the synthetic mask (src/hooks.rs, detail 1)
def grid_point(i, j):
    y = -3 * UNIT + j * (3 * UNIT // 4)
    front = lambda x: -(x // 1024) * (x // 1024) - (y // 1024) * (y // 1024) // 2  # noqa: E731
    if i <= 12:
        x = -6 * UNIT + i * (3 * UNIT // 4)
        return (x, y, front(x))
    k = i - 12
    return (3 * UNIT - k * (UNIT // 2), y, front(3 * UNIT) - k * (3 * UNIT // 4))


def cm(v):
    return tuple(f(c / UNIT) for c in v)


def synthetic():
    cols, rows = 16, 8
    P, N, EX, XY, AOG = [], [], [], [], []
    for j in range(rows + 1):
        for i in range(cols + 1):
            p = lambda a, b: grid_point(min(max(a, 0), cols), min(max(b, 0), rows))  # noqa: E731
            du = [a - b for a, b in zip(p(i + 1, j), p(i - 1, j))]
            dv = [a - b for a, b in zip(p(i, j + 1), p(i, j - 1))]
            n = (du[1] * dv[2] - du[2] * dv[1], du[2] * dv[0] - du[0] * dv[2], du[0] * dv[1] - du[1] * dv[0])
            P.append(cm(p(i, j)))
            N.append(tuple(float(c) for c in n))
            EX.append(tuple(float(c) for c in du))
            XY.append((2.0 * i, 2.0 * (rows - j)))
            AOG.append(1.0 - (i % 3) / 8.0)
    T = []
    per = cols + 1
    for j in range(rows):
        for i in range(cols):
            a = j * per + i
            T.append((a, a + 1, a + per + 1))
            T.append((a, a + per + 1, a + per))
    cords = []
    for i, j, side, up in ((0, 6, -1, 1), (0, 2, -1, -1), (12, 6, 1, 1), (12, 2, 1, -1)):
        s = grid_point(i, j)
        cords.append([cm((s[0] + side * n * 2048, s[1] + up * n * 1024, s[2] - n * 4096 - n * (47 - n) * 64))
                      for n in range(48)])
    detail, horizon, albedo = [], [], []
    for ty in range(17):
        for tx in range(33):
            detail.append((98 + (tx * 7 + ty * 3) % 61, 102 + (tx * 5 + ty * 11) % 53, 255 - 40 * ((tx // 4 + ty // 3) % 3), 0))
            horizon.append(((tx * 9 + ty * 5) % 120, (tx * 3 + ty * 13) % 110, (tx * 11 + ty * 7) % 100, (tx * 13 + ty * 2) % 90))
            albedo.append(80 + (tx * 17 + ty * 23) % 97)
    return dict(P=P, N=N, EX=EX, XY=XY, AOG=AOG, T=T, cords=cords, detail=detail, horizon=horizon, albedo=albedo)


# ---------------------------------------------------------------- poses (rational rotations, rounded to f32)
def matmul(a, b):
    return [[sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)] for i in range(3)]


def yaw(c, s):
    return [[c, 0, s], [0, 1, 0], [-s, 0, c]]


def pitch(c, s):
    return [[1, 0, 0], [0, c, -s], [0, s, c]]


def roll(c, s):
    return [[c, -s, 0], [s, c, 0], [0, 0, 1]]


IDENTITY = [[1, 0, 0], [0, 1, 0], [0, 0, 1]]
POSES = [
    (IDENTITY, (0.0, 0.0, -16.0), 1.0),
    (yaw(4 / 5, 3 / 5), (0.5, 0.0, -16.0), 1.0),
    (pitch(12 / 13, 5 / 13), (0.0, 1.0, -15.0), 0.9),
    (matmul(roll(24 / 25, 7 / 25), yaw(21 / 29, -20 / 29)), (-1.0, -0.5, -17.0), 1.1),
    (yaw(24 / 25, 7 / 25), (4.5, 2.0, -15.0), 1.0),
]
# The scene light's value per pose: 0 on the axis, the bounds, and values
# on the off-axis poses.
LIGHT_XS = [0.0, 0.25, -0.25, 0.1, -0.15]


def f32_pose(pose):
    r, t, s = pose
    return [[f(v) for v in row] for row in r], [f(v) for v in t], f(s)


# ---------------------------------------------------------------- geometry in f32, as the product
def place(pose, p):
    r, t, s = pose
    return [f(f(s * fdot(r[i], p)) + t[i]) for i in range(3)]


def focal():
    return f(H / f(2.0 * TAN_HALF_FOV))


def project(q):
    depth = -q[2]
    if not depth > 1.0:
        return None
    fo = focal()
    x = f(f(W / 2.0) + f(f(fo * q[0]) / depth))
    y = f(f(H / 2.0) - f(f(fo * q[1]) / depth))
    return x, y, depth


def snap(v):
    g = f(v * 256.0)
    r = math.floor(abs(g) + 0.5)
    r = -r if g < 0 else r
    assert abs(r) < 2 ** 30
    return int(r)


class Proxy:
    def __init__(self, pose):
        r, t, s = pose
        self.to_unit = [[f(r[j][i] / f(s * PROXY_R[i])) for j in range(3)] for i in range(3)]
        centre = place(pose, PROXY_C)
        self.origin = [-fdot(row, centre) for row in self.to_unit]
        self.c = f(fdot(self.origin, self.origin) - 1.0)
        self.centre_px = (f(W / 2.0), f(H / 2.0))
        self.focal = focal()

    def depth(self, s):
        d = [f(f(f(float(s[0])) / 256.0 - self.centre_px[0]) / self.focal),
             -f(f(f(float(s[1])) / 256.0 - self.centre_px[1]) / self.focal), -1.0]
        du = [fdot(row, d) for row in self.to_unit]
        a = fdot(du, du)
        b = fdot(du, self.origin)
        disc = f(f(b * b) - f(a * self.c))
        if disc < 0:
            return None
        t = f(f(-b - f(math.sqrt(disc))) / a)
        return t if t > 0 else None


def edge(a, b, s):
    return (b[0] - a[0]) * (s[1] - a[1]) - (b[1] - a[1]) * (s[0] - a[0])


def holds(e, a, b):
    dx, dy = b[0] - a[0], b[1] - a[1]
    return e > 0 or (e == 0 and ((dy == 0 and dx > 0) or dy < 0))


class Posed:
    def __init__(self, m, pose):
        self.pose = pose
        self.V = []
        for p in m['P']:
            q = project(place(pose, p))
            self.V.append((snap(q[0]), snap(q[1]), f(q[2])))
        self.tris = []  # (oriented vertex indices, area, back)
        for (a, b, c) in m['T']:
            e = edge(self.V[a], self.V[b], self.V[c])
            if e == 0:
                self.tris.append(None)
            elif e < 0:  # front: b and c swapped to positive area
                self.tris.append(((a, c, b), -e, False))
            else:
                self.tris.append(((a, b, c), e, True))
        self.proxy = Proxy(pose)

    def frag(self, t, s):
        (ia, ib, ic), area, _ = self.tris[t]
        a, b, c = self.V[ia], self.V[ib], self.V[ic]
        wa, wb, wc = edge(b, c, s), edge(c, a, s), edge(a, b, s)
        if not (holds(wa, b, c) and holds(wb, c, a) and holds(wc, a, b)):
            return None
        d = f(f(f(f(float(wa)) * a[2]) + f(f(float(wb)) * b[2])) + f(f(float(wc)) * c[2]))
        d = f(d / f(float(area)))
        return min(max(d, min(a[2], b[2], c[2])), max(a[2], b[2], c[2]))

    def box(self, t):
        (ia, ib, ic), _, _ = self.tris[t]
        xs = [self.V[i][0] for i in (ia, ib, ic)]
        ys = [self.V[i][1] for i in (ia, ib, ic)]
        return (-((96 - min(xs)) // 256), (max(xs) + 96) // 256, -((96 - min(ys)) // 256), (max(ys) + 96) // 256)

    def drawn(self, s, best):
        if best is None:
            return False
        t, d = best
        if not self.tris[t][2]:
            return True
        p = self.proxy.depth(s)
        return not (p is not None and p <= d)


def raster(P):
    """Per pixel, per sample (centre first): the nearest (triangle, depth)."""
    near = {}
    for t, tri in enumerate(P.tris):
        if tri is None:
            continue
        x0, x1, y0, y1 = P.box(t)
        for y in range(max(y0, 0), min(y1, H - 1) + 1):
            for x in range(max(x0, 0), min(x1, W - 1) + 1):
                cell = near.setdefault((x, y), [None] * 5)
                for k, (ox, oy) in enumerate(OFFSETS):
                    s = (x * 256 + ox, y * 256 + oy)
                    d = P.frag(t, s)
                    if d is not None and (cell[k] is None or d < cell[k][1]):
                        cell[k] = (t, d)
    return near


# ---------------------------------------------------------------- shading in f64
def norm(v):
    n = math.sqrt(sum(c * c for c in v)) + 1e-9
    return [c / n for c in v]


def dot(a, b):
    return sum(x * y for x, y in zip(a, b))


def cross(a, b):
    return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]


def clamp(x, lo=0.0, hi=1.0):
    return min(max(x, lo), hi)


def bilinear(texels, x, y, w=33, h=17):
    x, y = clamp(x, 0, w - 1), clamp(y, 0, h - 1)
    x0, y0 = min(int(math.floor(x)), w - 2), min(int(math.floor(y)), h - 2)
    fx, fy = x - x0, y - y0
    tap = lambda i, j: texels[j * w + i]  # noqa: E731
    out = []
    for c in range(len(tap(0, 0))):
        top = tap(x0, y0)[c] * (1 - fx) + tap(x0 + 1, y0)[c] * fx
        bottom = tap(x0, y0 + 1)[c] * (1 - fx) + tap(x0 + 1, y0 + 1)[c] * fx
        out.append(top * (1 - fy) + bottom * fy)
    return out


def tone(x):
    x = max(x, 0.0)
    y = min(x, 0.70) + 0.25 * (1 - math.exp(-max(x - 0.70, 0) / 0.25))
    y = clamp(y)
    s = 12.92 * y if y <= 0.0031308 else 1.055 * y ** (1 / 2.4) - 0.055
    return int(math.floor(s * 255 + 0.5))


def light(x, t):
    x = x if math.isfinite(x) else 0.0
    x = max(-X_MAX, min(X_MAX, x))
    y = math.sqrt((1 - x * x) / 2)
    L = [x, y, y]
    length = math.sqrt(sum(v * v for v in t))
    if all(math.isfinite(v) for v in t) and length > 0 and t[2] < 0:
        b = [v / length for v in t]
        a = [0.0, 0.0, -1.0]
        k = cross(a, b)
        sine = math.sqrt(dot(k, k))
        if sine > 0:
            k = [v / sine for v in k]
            angle = math.acos(max(-1.0, min(1.0, dot(a, b))))
            s, c = math.sin(angle), math.cos(angle)
            kxl = cross(k, L)
            L = [L[i] * c + kxl[i] * s + k[i] * dot(k, L) * (1 - c) for i in range(3)]
    if L[1] < KEY_UP:
        side = L[0] * L[0] + L[2] * L[2]
        if side == 0:
            L = [0.0, KEY_UP, math.sqrt(1 - KEY_UP * KEY_UP)]
        else:
            k = math.sqrt((1 - KEY_UP * KEY_UP) / side)
            L = [L[0] * k, KEY_UP, L[2] * k]
    return L


def shade(m, P, t, s):
    (ia, ib, ic), area, back = P.tris[t]
    a, b, c = P.V[ia], P.V[ib], P.V[ic]
    w = [edge(b, c, s) / area, edge(c, a, s) / area, edge(a, b, s) / area]
    r, tr, sc = P.pose
    rot = lambda v: [dot(row, v) for row in r]  # noqa: E731
    lerp = lambda X: [sum(w[k] * X[i][d] for k, i in enumerate((ia, ib, ic))) for d in range(len(X[ia]))]  # noqa: E731
    Nv = norm(rot(lerp(m['N'])))
    EXv = rot(lerp(m['EX']))
    Pc = [sum(w[k] * (sc * dot(r[d], m['P'][i]) + tr[d]) for k, i in enumerate((ia, ib, ic))) for d in range(3)]
    XY = lerp(m['XY'])
    AOG = sum(w[k] * m['AOG'][i] for k, i in enumerate((ia, ib, ic)))
    lk = LOOK
    V = norm([-c_ for c_ in Pc])
    ex = norm([EXv[d] - dot(EXv, Nv) * Nv[d] for d in range(3)])
    ev = cross(Nv, ex)
    t1 = bilinear(m['detail'], XY[0], XY[1])
    t2 = [v / 255 for v in bilinear(m['horizon'], XY[0], XY[1])]
    alb_f = bilinear([(v,) for v in m['albedo']], XY[0], XY[1])[0] / 255 * (ALB_RANGE[1] - ALB_RANGE[0]) + ALB_RANGE[0]
    nx, ny = (t1[0] / 255 * 2 - 1) * lk['nmap'], (t1[1] / 255 * 2 - 1) * lk['nmap']
    nz = math.sqrt(clamp(1 - nx * nx - ny * ny, 0.05, 1))
    Np = norm([nx * ex[d] + ny * ev[d] + nz * Nv[d] for d in range(3)])
    alb = [c_ * alb_f * lk['alb_gain'] for c_ in COLOUR]
    if back:
        Np = [-v for v in Np]
        alb = [v * 0.85 for v in alb]
    L = P.light
    lx, lv, ln = dot(ex, L), dot(ev, L), dot(Nv, L)
    q = lx * lx + lv * lv + 1e-9
    Hz = (max(lx, 0) ** 2 * t2[0] + max(-lx, 0) ** 2 * t2[1] + max(lv, 0) ** 2 * t2[2] + max(-lv, 0) ** 2 * t2[3]) / q
    sg = lk['sigma']
    vis = clamp((ln - Hz + sg) / (2 * sg))
    vis = vis * vis * (3 - 2 * vis)
    ao = (1 - lk['ao_k'] * (1 - clamp(t1[2] / 255))) * (1 - lk['aog_k'] * (1 - AOG))
    hemi = 1 + lk['hemi'] * (1.25 * (0.55 + 0.45 * (0.5 + 0.5 * Np[1])) - 1)
    dif = clamp((dot(Np, L) + lk['wrap']) / (1 + lk['wrap']))
    Hh = norm([L[d] + V[d] for d in range(3)])
    spec = clamp(dot(Np, Hh)) ** 8
    fuzz = (1 - clamp(dot(Np, V))) ** 3
    E = lk['amb'] * hemi * ao + lk['kd'] * dif * vis
    extra = 0.025 * spec * vis + 0.05 * fuzz * (0.3 + dot(alb, LUMA))
    return [tone(v * E + extra) for v in alb]


# ---------------------------------------------------------------- one frame
def render(m, pose, x):
    P = Posed(m, pose)
    P.light = light(x, pose[1])
    near = raster(P)
    img = [list(BACKGROUND) for _ in range(W * H)]
    flags = [0] * (W * H)
    mask_depth = {}
    for (x, y), cell in near.items():
        cov, sh = 0, None
        for k, (ox, oy) in enumerate(OFFSETS):
            s = (x * 256 + ox, y * 256 + oy)
            if P.drawn(s, cell[k]):
                cov += k > 0
                if sh is None:
                    sh = (s, cell[k])
        if sh is None:
            continue
        mask_depth[(x, y)] = sh[1][1]
        flags[y * W + x] = cov
        if cov:
            col = shade(m, P, sh[1][0], sh[0])
            o = img[y * W + x]
            img[y * W + x] = [(o[c] * (4 - cov) + col[c] * cov + 2) // 4 for c in range(3)]
    draw_cords(m, P, img, flags, mask_depth)
    out = bytearray()
    for i in range(W * H):
        out += bytes(img[i]) + bytes([flags[i]])
    return out


def draw_cords(m, P, img, flags, mask_depth):
    r, t, sc = P.pose
    fo = H / (2 * TAN_HALF_FOV)
    col = [tone(c * 0.9 * (LOOK['amb'] * 1.1 + LOOK['kd'] * 0.6)) for c in COLOUR]
    for C in m['cords']:
        pts = []
        for p in C:
            q = [sc * dot(r[d], p) + t[d] for d in range(3)]
            z = -q[2]
            pts.append((W / 2 + fo * q[0] / z, H / 2 - fo * q[1] / z, z, CORD_R * sc * fo / z))
        x0 = max(int(math.floor(min(p[0] for p in pts))) - 4, 0)
        x1 = min(int(math.ceil(max(p[0] for p in pts))) + 4, W - 1)
        y0 = max(int(math.floor(min(p[1] for p in pts))) - 4, 0)
        y1 = min(int(math.ceil(max(p[1] for p in pts))) + 4, H - 1)
        for y in range(y0, y1 + 1):
            for x in range(x0, x1 + 1):
                best = None
                for a, b in zip(pts, pts[1:]):
                    ab = (b[0] - a[0], b[1] - a[1])
                    tq = clamp(((x - a[0]) * ab[0] + (y - a[1]) * ab[1]) / max(ab[0] ** 2 + ab[1] ** 2, 1e-9))
                    d = math.hypot(x - a[0] - tq * ab[0], y - a[1] - tq * ab[1])
                    if best is None or d < best[0]:
                        best = (d, a[2] * (1 - tq) + b[2] * tq, a[3] * (1 - tq) + b[3] * tq)
                d, z, rad = best
                al = clamp(rad + 0.5 - d)
                pz = P.proxy.depth((x * 256, y * 256))
                mz = mask_depth.get((x, y))
                if (pz is not None and pz < z - EPS_HEAD * sc) or (mz is not None and mz < z - EPS_MASK * sc):
                    al = 0
                if al <= 0:
                    continue
                o = img[y * W + x]
                img[y * W + x] = [int(math.floor(o[c] * (1 - al) + col[c] * al + 0.5)) for c in range(3)]
                flags[y * W + x] |= 0x10 | (0x20 if al >= 0.5 else 0)


def main():
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    m = synthetic()
    lines = []
    for k, (pose, x) in enumerate(zip(POSES, LIGHT_XS)):
        p = f32_pose(pose)
        x = f(x)
        bits = [v for row in p[0] for v in row] + list(p[1]) + [p[2], x]
        lines.append(' '.join('%08x' % struct.unpack('<I', struct.pack('<f', v))[0] for v in bits))
        with open(os.path.join(out, 'pose%d.bgra' % k), 'wb') as fh:
            fh.write(render(m, p, x))
    with open(os.path.join(out, 'poses.txt'), 'w', newline='\n') as fh:
        fh.write('\n'.join(lines) + '\n')


if __name__ == '__main__':
    main()
