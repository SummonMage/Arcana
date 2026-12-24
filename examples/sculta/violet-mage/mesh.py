"""Explicit Z-up geometry; the reference-facing side is negative Y."""

from math import cos, isfinite, pi, sin, sqrt, tau
from pathlib import Path


class Mesh:
    meshes = {}

    def __new__(cls, name):
        if name not in cls.meshes:
            obj = super().__new__(cls)
            obj.vertices = []
            obj.faces = []
            cls.meshes[name] = obj
        return cls.meshes[name]

    def vert(self, p):
        p = tuple(p)
        if len(p) != 3 or not all(map(isfinite, p)):
            raise ValueError(f"invalid vertex {p}")
        self.vertices.append(p)
        return len(self.vertices) - 1

    def face(self, *indices):
        if len(indices) < 3 or len(indices) != len(set(indices)):
            raise ValueError(f"invalid face {indices}")
        if not all(0 <= i < len(self.vertices) for i in indices):
            raise ValueError(f"invalid face indices {indices}")
        for i in range(1, len(indices) - 1):
            self.faces.append((indices[0], indices[i], indices[i + 1]))

    def write(self, path, scale=1.0):
        with Path(path).open("w", encoding="utf-8") as stream:
            for x, y, z in self.vertices:
                print(f"v {x*scale:.8f} {y*scale:.8f} {z*scale:.8f}", file=stream)
            for a, b, c in self.faces:
                print(f"f {a+1} {b+1} {c+1}", file=stream)


def sub(a, b):
    return tuple(x - y for x, y in zip(a, b))


def cross(a, b):
    return (a[1]*b[2] - a[2]*b[1], a[2]*b[0] - a[0]*b[2], a[0]*b[1] - a[1]*b[0])


def unit(a):
    length = sqrt(sum(x*x for x in a))
    if length < 1e-12:
        raise ValueError("zero-length direction")
    return tuple(x / length for x in a)


def loft(material, rings, cap=True):
    m = Mesh(material)
    rings = [[m.vert(p) for p in ring] for ring in rings]
    if len(rings) < 2 or len(rings[0]) < 3 or any(len(r) != len(rings[0]) for r in rings):
        raise ValueError("loft requires matching rings")
    size = len(rings[0])
    for low, high in zip(rings, rings[1:]):
        for i in range(size):
            j = (i + 1) % size
            m.face(low[i], low[j], high[j], high[i])
    if cap:
        for ids, flip in ((rings[0], True), (rings[-1], False)):
            center = m.vert(tuple(sum(m.vertices[i][k] for i in ids) / size for k in range(3)))
            for i in range(size):
                a, b = ids[i], ids[(i+1) % size]
                m.face(center, b, a) if flip else m.face(center, a, b)


def ellipsoid(material, center, radii, sectors=32, rings=16):
    x, y, z = center
    rx, ry, rz = radii
    m = Mesh(material)
    bottom = m.vert((x, y, z-rz))
    top = m.vert((x, y, z+rz))
    bands = []
    for j in range(1, rings):
        a = pi*j/rings
        bands.append([m.vert((x+rx*sin(a)*cos(tau*i/sectors),
                              y+ry*sin(a)*sin(tau*i/sectors),
                              z-rz*cos(a))) for i in range(sectors)])
    for i in range(sectors):
        j = (i+1) % sectors
        m.face(bottom, bands[0][j], bands[0][i])
        m.face(top, bands[-1][i], bands[-1][j])
        for low, high in zip(bands, bands[1:]):
            m.face(low[i], low[j], high[j], high[i])


def tube(material, points, radii, sides=12):
    if isinstance(radii, (float, int)):
        radii = [radii] * len(points)
    tangents = [unit(sub(points[min(i+1, len(points)-1)], points[max(i-1, 0)]))
                for i in range(len(points))]
    axes = ((1, 0, 0), (0, 1, 0), (0, 0, 1))
    ref = min(axes, key=lambda a: abs(sum(x*y for x, y in zip(a, tangents[0]))))
    u = unit(cross(ref, tangents[0]))
    bands = []
    for p, r, t in zip(points, radii, tangents, strict=True):
        projection = sum(x*y for x, y in zip(u, t))
        perpendicular = tuple(x-projection*y for x, y in zip(u, t))
        if sum(a*a for a in perpendicular) < 1e-10:
            perpendicular = cross(min(axes, key=lambda a: abs(sum(x*y for x, y in zip(a, t)))), t)
        u = unit(perpendicular)
        v = cross(t, u)
        ru, rv = r if isinstance(r, (tuple, list)) else (r, r)
        bands.append([tuple(x + ru*a*cos(tau*i/sides) + rv*b*sin(tau*i/sides)
                            for x, a, b in zip(p, u, v)) for i in range(sides)])
    loft(material, bands)
