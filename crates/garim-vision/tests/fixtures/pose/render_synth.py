# SPDX-License-Identifier: GPL-3.0-or-later
# Synthetic fixture renderer: MediaPipe's canonical face mesh (468 vertices, 898 triangles, its own UVs,
# from geometry_pipeline_metadata_landmarks.pbtxt) with a cartoon face texture drawn in code in UV space
# (skin fill, eyes, irises, brows, lips: contours taken from MediaPipe's own FaceLandmarksConnections),
# smooth Lambert shading, z-buffer, rendered with MediaPipe's default perspective camera (63 deg vertical
# FOV, metric camera frame x right, y up, z to the viewer) at a known rotation and translation.
# No photograph and no real person is involved at any step. Used by make_fixture.py (see SOURCES.md);
# the path of MediaPipe's .pbtxt comes from the environment variable GARIM_POSE_PBTXT.
import math
import os
import re

import cv2
import numpy as np

PBTXT = os.environ['GARIM_POSE_PBTXT']
FOV_V_DEG = 63.0
T = 1024  # texture size


def load_mesh():
    txt = open(PBTXT).read()
    vb = np.array([float(v) for v in re.findall(r'vertex_buffer:\s*([-0-9.eE+]+)', txt)]).reshape(468, 5)
    ib = np.array([int(v) for v in re.findall(r'index_buffer:\s*(\d+)', txt)]).reshape(-1, 3)
    return vb[:, :3], vb[:, 3:5], ib


V, UV, TRI = load_mesh()


def _loops(conns):
    """Chain undirected edges into closed loops of vertex ids."""
    adj = {}
    for c in conns:
        adj.setdefault(c.start, []).append(c.end)
        adj.setdefault(c.end, []).append(c.start)
    seen, loops = set(), []
    for s in adj:
        if s in seen:
            continue
        loop, prev, cur = [s], None, s
        seen.add(s)
        while True:
            nxt = [n for n in adj[cur] if n != prev and (n not in seen or n == s)]
            if not nxt or nxt[0] == s:
                break
            prev, cur = cur, nxt[0]
            loop.append(cur); seen.add(cur)
        loops.append(loop)
    return loops


def _tex_pts(ids):
    return np.array([[UV[i, 0] * T, (1 - UV[i, 1]) * T] for i in ids], np.float32)


def make_texture(skin=(205, 160, 130)):
    from mediapipe.tasks.python.vision import FaceLandmarksConnections as C
    tex = np.zeros((T, T, 3), np.uint8); tex[:] = skin
    for conns in (C.FACE_LANDMARKS_LEFT_EYEBROW, C.FACE_LANDMARKS_RIGHT_EYEBROW):
        pts = np.concatenate([_tex_pts(l) for l in _loops(conns)])
        cv2.fillPoly(tex, [cv2.convexHull(pts).astype(np.int32)], (70, 45, 30), cv2.LINE_AA)
    for conns in (C.FACE_LANDMARKS_LEFT_EYE, C.FACE_LANDMARKS_RIGHT_EYE):
        pts = np.concatenate([_tex_pts(l) for l in _loops(conns)])
        hull = cv2.convexHull(pts).astype(np.int32)
        cv2.fillPoly(tex, [hull], (245, 245, 240), cv2.LINE_AA)
        c = pts.mean(0); r = 0.42 * (pts[:, 1].max() - pts[:, 1].min()) + 0.12 * (pts[:, 0].max() - pts[:, 0].min())
        cv2.circle(tex, (int(c[0]), int(c[1])), int(r), (80, 55, 35), -1, cv2.LINE_AA)
        cv2.circle(tex, (int(c[0]), int(c[1])), int(r * 0.45), (15, 10, 10), -1, cv2.LINE_AA)
        cv2.polylines(tex, [hull], True, (40, 25, 20), 3, cv2.LINE_AA)
    lips = sorted(_loops(C.FACE_LANDMARKS_LIPS), key=lambda l: -cv2.contourArea(_tex_pts(l)))
    cv2.fillPoly(tex, [_tex_pts(lips[0]).astype(np.int32)], (170, 70, 75), cv2.LINE_AA)
    if len(lips) > 1:
        cv2.polylines(tex, [_tex_pts(lips[1]).astype(np.int32)], True, (90, 30, 35), 3, cv2.LINE_AA)
    # nostrils: darker blobs under the nose tip, at the alar base vertices
    for i in (98, 327):
        p = _tex_pts([i])[0]
        cv2.circle(tex, (int(p[0]), int(p[1])), 7, (120, 80, 70), -1, cv2.LINE_AA)
    return cv2.GaussianBlur(tex, (5, 5), 0)


TEX = None


def vertex_normals(P):
    n = np.zeros_like(P)
    a, b, c = P[TRI[:, 0]], P[TRI[:, 1]], P[TRI[:, 2]]
    fn = np.cross(b - a, c - a)
    for k in range(3):
        np.add.at(n, TRI[:, k], fn)
    return n / np.linalg.norm(n, axis=1, keepdims=True)


def focal(H):
    return 0.5 * H / math.tan(0.5 * math.radians(FOV_V_DEG))


def render(R, t, W=1280, H=720, bg=(120, 128, 136), light=(-0.3, 0.4, 1.0)):
    """R (3x3) and t (3,) map canonical model coordinates (cm) into the metric camera frame.
    Returns (rgb uint8 HxWx3, projected 468 vertices (u, v) in pixels)."""
    global TEX
    if TEX is None:
        TEX = make_texture()
    P = V @ R.T + t
    f = focal(H)
    z = -P[:, 2]
    uv = np.stack([W / 2 + f * P[:, 0] / z, H / 2 - f * P[:, 1] / z], 1)
    nrm = vertex_normals(P)
    if nrm[:, 2].mean() < 0:  # face the camera regardless of the index buffer's winding
        nrm = -nrm
    L = np.array(light, float); L /= np.linalg.norm(L)
    shade = 0.35 + 0.65 * np.clip(nrm @ L, 0, 1)
    img = np.empty((H, W, 3), np.float32); img[:] = bg
    # vertical gradient background so the scene is not flat
    img *= (0.85 + 0.3 * np.linspace(0, 1, H))[:, None, None]
    zbuf = np.full((H, W), np.inf)
    for tri in TRI:
        p = uv[tri]
        x0, y0 = np.floor(p.min(0)).astype(int); x1, y1 = np.ceil(p.max(0)).astype(int)
        x0, y0 = max(x0, 0), max(y0, 0); x1, y1 = min(x1, W - 1), min(y1, H - 1)
        if x1 < x0 or y1 < y0:
            continue
        xs, ys = np.meshgrid(np.arange(x0, x1 + 1) + 0.5, np.arange(y0, y1 + 1) + 0.5)
        (ax, ay), (bx, by), (cx, cy) = p
        d = (by - cy) * (ax - cx) + (cx - bx) * (ay - cy)
        if abs(d) < 1e-9:
            continue
        w0 = ((by - cy) * (xs - cx) + (cx - bx) * (ys - cy)) / d
        w1 = ((cy - ay) * (xs - cx) + (ax - cx) * (ys - cy)) / d
        w2 = 1 - w0 - w1
        m = (w0 >= -1e-6) & (w1 >= -1e-6) & (w2 >= -1e-6)
        if not m.any():
            continue
        zz = w0 * z[tri[0]] + w1 * z[tri[1]] + w2 * z[tri[2]]
        sub = zbuf[y0:y1 + 1, x0:x1 + 1]
        m &= zz < sub
        if not m.any():
            continue
        sub[m] = zz[m]
        tu = (w0 * UV[tri[0], 0] + w1 * UV[tri[1], 0] + w2 * UV[tri[2], 0])[m] * T
        tv = (1 - (w0 * UV[tri[0], 1] + w1 * UV[tri[1], 1] + w2 * UV[tri[2], 1]))[m] * T
        col = TEX[np.clip(tv.astype(int), 0, T - 1), np.clip(tu.astype(int), 0, T - 1)].astype(np.float32)
        s = (w0 * shade[tri[0]] + w1 * shade[tri[1]] + w2 * shade[tri[2]])[m]
        img[y0:y1 + 1, x0:x1 + 1][m] = col * s[:, None]
    return np.clip(img, 0, 255).astype(np.uint8), uv
