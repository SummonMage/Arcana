#!/usr/bin/env python3
"""Inspect a PartCrafter GLB. The worker emits one untransformed mesh per part."""
import argparse
import collections
import json
import math
from pathlib import Path
import subprocess

from measure import geometry


def components(points, indices):
    """Count triangle islands after welding exactly coincident positions."""
    parents = {}

    def root(v):
        parents.setdefault(v, v)
        while parents[v] != v:
            parents[v] = parents[parents[v]]
            v = parents[v]
        return v

    area = 0.
    corners = []
    degenerate = 0
    for i in range(0, len(indices), 3):
        a, b, c = (points[j] for j in indices[i:i+3])
        x, y, z = (q - p for p, q in zip(a, b))
        u, v, w = (q - p for p, q in zip(a, c))
        size = math.hypot(y*w - z*v, z*u - x*w, x*v - y*u) / 2
        if not size:
            degenerate += 1
            continue
        area += size
        corners.append(a)
        parents[root(b)] = root(a)
        parents[root(c)] = root(a)
    if not corners:
        raise ValueError("no nondegenerate triangles")
    counts = collections.Counter(map(root, corners))
    return dict(components=len(counts), degenerate=degenerate, area=area,
                largest_triangles=max(counts.values()),
                largest_fraction=max(counts.values()) / len(corners))


def preview(parts, output, side=320):
    """Three orthographic views of the assembly and of each part, at the same scale."""
    width, height = 3 * side, (1 + len(parts)) * side
    rgb = bytearray([25, 29, 37]) * width * height
    zbuffer = [-math.inf] * width * height
    colors = [(73, 209, 234), (248, 157, 78), (161, 222, 94), (204, 146, 250)]
    for index, (points, ids) in enumerate(parts):
        for col, axes in enumerate([(0, 1, 2), (2, 1, 0), (0, 2, 1)]):
            view = [((.5 + .47*p[axes[0]]) * side, (.5 - .47*p[axes[1]]) * side,
                     p[axes[2]]) for p in points]
            for i in range(0, len(ids), 3):
                (x, y, z), (b, c, d), (e, f, g) = (view[j] for j in ids[i:i+3])
                det = (b-x)*(f-y) - (c-y)*(e-x)
                if not det:
                    continue
                dx = ((d-z)*(f-y) - (g-z)*(c-y)) / det
                dy = ((b-x)*(g-z) - (e-x)*(d-z)) / det
                light = .3 + .7 / math.hypot(1, dx * side * .47, dy * side * .47)
                color = bytes(round(k * light) for k in colors[index % len(colors)])
                for py in range(max(0, math.floor(min(y, c, f))), min(side, math.ceil(max(y, c, f)))):
                    for px in range(max(0, math.floor(min(x, b, e))), min(side, math.ceil(max(x, b, e)))):
                        u, v = px + .5 - x, py + .5 - y
                        s = (u*(f-y) - v*(e-x)) / det
                        t = ((b-x)*v - (c-y)*u) / det
                        if min(s, t, 1-s-t) < 0:
                            continue
                        depth = z + u*dx + v*dy
                        for row in (0, index + 1):
                            j = (row*side + py)*width + col*side + px
                            if depth > zbuffer[j]:
                                rgb[j*3:j*3+3] = color
                                zbuffer[j] = depth
    subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-n", "-f", "rawvideo",
                    "-pix_fmt", "rgb24", "-s", f"{width}x{height}", "-i", "pipe:0",
                    "-frames:v", "1", str(output)], input=rgb, check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("model", type=Path)
    parser.add_argument("--preview", type=Path)
    args = parser.parse_args()
    parts = []
    info = geometry(args.model, inspect_primitive=lambda p, i: parts.append((p, i)))
    if not 2 <= len(parts) == info["meshes"] <= 16:
        parser.error("expected 2–16 parts, one primitive each")
    for summary, part in zip(info["primitives"], parts):
        summary.update(components(*part))
    print(json.dumps(info, indent=2))
    if args.preview:
        preview(parts, args.preview)
