#!/usr/bin/env python3
"""Inspect a Direct3D-V3 bake and render unlit front and right albedo views.

Only the worker's untransformed, non-indexed, interleaved triangle pages with
embedded PNGs are supported. The default is Studio OBJ space (Z up, -Y front);
use --up y for glTF space (Y up, +Z front). No inference or reference image.
"""
import argparse
from array import array
from collections import Counter
import json
import math
from pathlib import Path
import struct
import subprocess


VERTEX = struct.Struct("<3f12x2f")  # POSITION, skip NORMAL, TEXCOORD_0
FFMPEG = ["ffmpeg", "-nostdin", "-v", "error", "-xerror", "-threads", "1"]


def pages(path):
    """Resolve each primitive's own material -> texture -> image and vertex data."""
    with path.open("rb") as f:
        magic, version, total, size, kind = struct.unpack("<4sIII4s", f.read(20))
        if (magic, version, total, kind) != (b"glTF", 2, path.stat().st_size, b"JSON"):
            raise ValueError("invalid GLB header")
        doc = json.loads(f.read(size))
        length, kind = struct.unpack("<I4s", f.read(8))
        if kind != b"BIN\0" or length + f.tell() != total:
            raise ValueError("invalid GLB binary chunk")
        binary = memoryview(f.read(length))
    buffer, = doc["buffers"]
    mesh, = doc["meshes"]
    node, = doc["nodes"]
    if ("uri" in buffer or not 0 <= length - buffer["byteLength"] <= 3
            or node != {"mesh": 0} or doc["scene"] != 0 or doc["scenes"][0]["nodes"] != [0]
            or not mesh["primitives"]):
        raise ValueError("expected a single untransformed V3 mesh and embedded buffer")

    def get(table, index):
        if type(index) is not int or not 0 <= index < len(doc[table]):
            raise ValueError(f"invalid {table} index")
        return doc[table][index]

    def data(view):
        start = view.get("byteOffset", 0)
        end = start + view["byteLength"]
        if view["buffer"] != 0 or not 0 <= start < end <= buffer["byteLength"]:
            raise ValueError("invalid buffer view")
        return binary[start:end]

    for part in mesh["primitives"]:
        if part.get("mode", 4) != 4 or "indices" in part:
            raise ValueError("expected non-indexed triangles")
        attributes = part["attributes"]
        position = get("accessors", attributes["POSITION"])
        count = position["count"]
        view = get("bufferViews", position["bufferView"])
        vertices = data(view)
        if (view.get("byteStride") != VERTEX.size or count % 3
                or len(vertices) != count * VERTEX.size):
            raise ValueError("invalid V3 vertex layout")
        for name, offset, kind in (("POSITION", 0, "VEC3"), ("NORMAL", 12, "VEC3"),
                                   ("TEXCOORD_0", 24, "VEC2")):
            a = get("accessors", attributes[name])
            if (a["bufferView"] != position["bufferView"] or a["count"] != count
                    or a.get("byteOffset", 0) != offset or a["type"] != kind
                    or a["componentType"] != 5126 or "sparse" in a):
                raise ValueError(f"invalid {name} layout")
        pbr = get("materials", part["material"])["pbrMetallicRoughness"]
        color = pbr["baseColorTexture"]
        texture = get("textures", color["index"])
        sampler = get("samplers", texture["sampler"])
        image = get("images", texture["source"])
        if (color.get("texCoord", 0) != 0 or "extensions" in color
                or pbr.get("baseColorFactor", [1]*4) != [1]*4
                or sampler["wrapS"] != 33071 or sampler["wrapT"] != 33071
                or sampler["minFilter"] != 9729 or sampler["magFilter"] != 9729
                or image["mimeType"] != "image/png" or "uri" in image):
            raise ValueError("expected linear, clamped TEXCOORD_0 embedded PNG")
        yield vertices, data(get("bufferViews", image["bufferView"]))


def decode(png):
    if png[:16] != b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" or png[24:26] != b"\x08\x02":
        raise ValueError("expected RGB8 PNG")
    width, height = struct.unpack_from(">II", png, 16)
    if not 0 < width == height <= 4096:
        raise ValueError("invalid V3 atlas dimensions")
    rgb = subprocess.check_output(FFMPEG + [
        "-f", "png_pipe", "-i", "pipe:0", "-frames:v", "1",
        "-pix_fmt", "rgb24", "-f", "rawvideo", "-"], input=png)
    if len(rgb) != width * height * 3:
        raise ValueError("invalid decoded atlas length")
    return width, rgb


def summary(rgb):
    """Channel statistics over actual samples, never the render background."""
    if not rgb:
        return dict(pixels=0)
    n = len(rgb) // 3
    ranges, means, deviations = [], [], []
    for channel in range(3):
        hist = Counter(rgb[channel::3])
        mean = sum(x * count for x, count in hist.items()) / n
        variance = sum((x - mean)**2 * count for x, count in hist.items()) / n
        ranges.append(max(hist) - min(hist))
        means.append(round(mean, 3))
        deviations.append(round(math.sqrt(variance), 3))
    return dict(pixels=n, range_rgb=ranges, mean_rgb=means, stddev_rgb=deviations)


# glTF base color is sRGB. Filter in linear light before encoding for display.
LINEAR = tuple(x / 12.92 if x <= .04045 else ((x + .055) / 1.055)**2.4
               for x in (i / 255 for i in range(256)))


def sample(rgb, width, u, v):
    # Coordinates are in texels, origin at the top-left texel center.
    u, v = (max(0, min(t, width - 1)) for t in (u, v))
    x, y = int(u), int(v)
    du, dv = u - x, v - y
    a = (y * width + x) * 3
    b = a + (3 if x + 1 < width else 0)
    row = width * 3 if y + 1 < width else 0
    color = bytearray()
    for i in range(3):
        top = (1-du)*LINEAR[rgb[a+i]] + du*LINEAR[rgb[b+i]]
        bottom = (1-du)*LINEAR[rgb[a+row+i]] + du*LINEAR[rgb[b+row+i]]
        t = (1-dv)*top + dv*bottom
        color.append(round(255 * (12.92*t if t <= .0031308 else 1.055*t**(1/2.4) - .055)))
    return color


def draw(canvas, depth, size, points, atlas, width, u0, v0, span):
    (x, y, z), (bx, by, bz), (cx, cy, cz) = points
    dx, dy, ex, ey = bx-x, by-y, cx-x, cy-y
    det = dx*ey - dy*ex
    if not det:
        return
    for py in range(math.ceil(min(y, by, cy)), math.floor(max(y, by, cy)) + 1):
        for px in range(math.ceil(min(x, bx, cx)), math.floor(max(x, bx, cx)) + 1):
            s = ((px-x)*ey - (py-y)*ex) / det
            t = ((py-y)*dx - (px-x)*dy) / det
            if min(s, t, 1-s-t) < -1e-9:
                continue
            d = z + s*(bz-z) + t*(cz-z)
            i = py*size + px
            if d > depth[i]:
                depth[i] = d
                canvas[3*i:3*i+3] = sample(atlas, width, u0 + s*span, v0 + t*span)


def inspect(path, preview=None, size=512, up="z"):
    if not 8 <= size <= 2048 or up not in ("z", "y"):
        raise ValueError("expected size 8–2048 and up axis z or y")
    parts = list(pages(path))
    lo, hi = [math.inf]*3, [-math.inf]*3
    for vertices, _ in parts:
        for vertex in VERTEX.iter_unpack(vertices):
            if not all(map(math.isfinite, vertex)):
                raise ValueError("nonfinite position or UV")
            for i, x in enumerate(vertex[:3]):
                lo[i], hi[i] = min(lo[i], x), max(hi[i], x)
    center = [(a+b)/2 for a, b in zip(lo, hi)]
    extent = max(b-a for a, b in zip(lo, hi))
    if not extent:
        raise ValueError("empty geometry")
    scale = .9 * (size-1) / extent
    mid = (size-1) / 2
    views = {name: (bytearray(b"\x20\x20\x24") * size**2, array("d", [-math.inf]) * size**2)
             for name in ("front", "right")}
    textures = []
    for vertices, png in parts:
        width, atlas = decode(png)
        samples = bytearray()
        covered = bytearray(width**2)
        it = VERTEX.iter_unpack(vertices)
        for triangle in zip(it, it, it):
            # bake.rs paints one disjoint, right-isosceles chart per face.
            # Count only texel centers inside it, not the padded square tile.
            uv = [(u*width-.5, v*width-.5) for *_, u, v in triangle]
            (u, v), (b, c), (d, e) = uv
            if (not all(t.is_integer() and 0 <= t < width for pair in uv for t in pair)
                    or c != v or d != u or not b-u == e-v > 0):
                raise ValueError("invalid V3 texel-center UV triangle")
            u, v, span = int(u), int(v), int(b-u)
            for row in range(span + 1):
                start = (v+row)*width + u
                end = start + span + 1 - row
                if 1 in covered[start:end]:
                    raise ValueError("overlapping V3 UV charts")
                covered[start:end] = b"\1" * (end-start)
                samples.extend(atlas[3*start:3*end])
            front, right = [], []
            for vertex in triangle:
                x, y, z = ((a-b)*scale for a, b in zip(vertex, center))
                if up == "z":
                    y, z = z, -y
                front.append((mid+x, mid-y, z))
                right.append((mid-z, mid-y, x))
            draw(*views["front"], size, front, atlas, width, u, v, span)
            draw(*views["right"], size, right, atlas, width, u, v, span)
        textures.append(dict(side=width, triangles=len(vertices)//(3*VERTEX.size),
                             mapped=summary(samples), coverage=len(samples)/(3*width**2)))
    visible = {}
    for name, (canvas, depth) in views.items():
        foreground = bytearray()
        for i, z in enumerate(depth):
            if z != -math.inf:
                foreground.extend(canvas[3*i:3*i+3])
        visible[name] = dict(coverage=len(foreground)/(3*size**2), **summary(foreground))
    if preview:
        frame = b"".join(canvas[i:i+3*size] for i in range(0, 3*size**2, 3*size)
                         for canvas, _ in views.values())
        png = subprocess.check_output(FFMPEG + [
            "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{2*size}x{size}", "-i", "pipe:0",
            "-frames:v", "1", "-c:v", "png", "-f", "image2pipe", "-"], input=frame)
        with preview.open("xb") as output:
            output.write(png)
    return dict(up=up, size=size, minimum=lo, maximum=hi, textures=textures, views=visible)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("model", type=Path)
    parser.add_argument("--preview", type=Path, help="new PNG path (never overwritten)")
    parser.add_argument("--size", type=int, default=512, help="pixels per square view")
    parser.add_argument("--up", choices=("z", "y"), default="z")
    args = parser.parse_args()
    try:
        print(json.dumps(inspect(args.model, args.preview, args.size, args.up), indent=2))
    except (ValueError, KeyError, TypeError, OSError, struct.error, subprocess.CalledProcessError) as exc:
        parser.error(str(exc))
