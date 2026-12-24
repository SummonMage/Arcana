"""Draft a single, lined coat shell with a continuous hood and inset sleeves."""

from collections import Counter
import math
from pathlib import Path


# Height, half width, depth, fore/aft center, half angle of the front gap.
# +Z up; -Y is front. The upper rows turn back up and over the head.
ROWS = (
    (0.20, .302, .187, .006, 34),
    (0.27, .284, .179, .006, 31),
    (0.44, .238, .161, .002, 24),
    (0.61, .200, .140, .000, 17),
    (0.79, .179, .128, .000, 10),
    (0.94, .183, .138, .000, 7),
    (1.06, .207, .151, .000, 8),
    (1.17, .227, .151, .006, 10),
    (1.26, .216, .139, .011, 11),
    (1.34, .143, .116, .013, 14),
    (1.39, .101, .101, .014, 23),
    (1.44, .112, .118, .012, 43),
    (1.52, .125, .133, .012, 52),
    (1.60, .124, .135, .012, 51),
    (1.67, .111, .115, .012, 37),
    (1.71, .072, .071, .011, 24),
    (1.735, .041, .039, .007, 20),
)
STEPS = 40
ARM_BOTTOM, ARM_TOP = 6, 9
ARM_START, ARM_END = 7, 13
THICKNESS = .006


def unit(x, y, z):
    length = math.sqrt(x*x + y*y + z*z)
    return x/length, y/length, z/length


def build():
    points, faces = [], []
    for row, (z, width, depth, center, opening) in enumerate(ROWS):
        for col in range(STEPS + 1):
            u = col / STEPS
            theta = math.radians(opening + u * (360 - 2 * opening))
            # Angular folds are strongest low on the skirt. Their amplitude at
            # the edges vanishes so the front opening stays clean.
            drape = (max(0, 1 - z / .93) ** 1.5
                     * (.016 * math.sin(12 * math.pi * u) + .011 * math.sin(21 * math.pi * u))
                     * math.sin(math.pi * u))
            hem = .025 * (math.cos(theta) ** 2) * max(0, 1 - z / .7)
            shoulder = -.036 * math.sin(theta) ** 2 if row == 9 else 0
            # Pull the hood rim forward without moving the back of the head.
            visor = (.044 * math.exp(-((z - 1.60) / .076) ** 2)
                     * max(0, math.cos(theta)))
            points.append(((width + drape) * math.sin(theta),
                           center - (depth + drape) * math.cos(theta) - visor,
                           z + hem + shoulder))

    def index(row, col):
        return row * (STEPS + 1) + col

    holes = ((ARM_START, ARM_END), (STEPS - ARM_END, STEPS - ARM_START))
    for row in range(len(ROWS) - 1):
        for col in range(STEPS):
            if ARM_BOTTOM <= row < ARM_TOP and any(a <= col < b for a, b in holes):
                continue
            faces.append((index(row, col), index(row, col + 1),
                          index(row + 1, col + 1), index(row + 1, col)))

    top = len(points)
    points.append((0, .007, 1.745))
    for col in range(STEPS):
        faces.append((index(len(ROWS) - 1, col), index(len(ROWS) - 1, col + 1), top))

    for side, (a, b) in zip((1, -1), holes):
        # This follows the missing torso faces' winding. The first sleeve
        # section reuses these indices, rather than overlapping the torso.
        loop = ([index(ARM_BOTTOM, c) for c in range(a, b)]
                + [index(r, b) for r in range(ARM_BOTTOM, ARM_TOP)]
                + [index(ARM_TOP, c) for c in range(b, a, -1)]
                + [index(r, a) for r in range(ARM_TOP, ARM_BOTTOM, -1)])
        aperture = [points[i] for i in loop]
        cy = sum(p[1] for p in aperture) / len(aperture)
        cz = sum(p[2] for p in aperture) / len(aperture)
        stations = []
        for t in (0, .2, .4, .6, .8, 1):
            angle = t * math.pi / 2
            stations.append((.248 + .138 * math.sin(angle), cy * (1 - t),
                             cz - .138 * (1 - math.cos(angle)), 1 - t * .17,
                             .80 - t * .31, angle))
        stations += [(.391, -.020, .892, .76, .43, math.pi / 2),
                     (.401, -.041, .792, .86, .42, math.pi / 2),
                     (.405, -.045, .760, .92, .44, math.pi / 2)]
        for x, y, z, depth, height, angle in stations:
            nxt = list(range(len(points), len(points) + len(loop)))
            for _, ay, az in aperture:
                h = (az - cz) * height
                points.append((side * (x + math.sin(angle) * h), y + (ay - cy) * depth,
                               z + math.cos(angle) * h))
            for i, j in enumerate(loop):
                k = (i + 1) % len(loop)
                faces.append((j, loop[k], nxt[k], nxt[i]))
            loop = nxt

    # Drop grid vertices inside the armholes (not used by the shell).
    used = sorted({i for face in faces for i in face})
    indices = {old: new for new, old in enumerate(used)}
    points = [points[i] for i in used]
    faces = [tuple(indices[i] for i in face) for face in faces]
    edges = Counter()
    normals = [[0., 0., 0.] for _ in points]
    for face in faces:
        # Newell normals also handle non-planar quad stations.
        normal = [0., 0., 0.]
        for i, j in zip(face, face[1:] + face[:1]):
            edges[i, j] += 1
            u, v = points[i], points[j]
            for k in range(3):
                a, b = (k + 1) % 3, (k + 2) % 3
                normal[k] += (u[a] - v[a]) * (u[b] + v[b])
        for i in face:
            for k in range(3):
                normals[i][k] += normal[k]
    assert all(count == 1 for count in edges.values())
    n = len(points)
    points += [tuple(p - THICKNESS * v for p, v in zip(point, unit(*normal)))
               for point, normal in zip(points, normals)]
    faces += [tuple(i + n for i in reversed(face)) for face in faces]
    faces += [(j, i, i+n, j+n) for i, j in edges if (j, i) not in edges]
    return points, faces


if __name__ == "__main__":
    verts, polygons = build()
    with Path("coat.obj").open("w", encoding="utf-8") as file:
        for x, y, z in verts:
            print(f"v {x:.8f} {y:.8f} {z:.8f}", file=file)
        for poly in polygons:
            print("f", *(i + 1 for i in poly), file=file)
    print(f"coat.obj: {len(verts)} vertices and {len(polygons)} faces")
