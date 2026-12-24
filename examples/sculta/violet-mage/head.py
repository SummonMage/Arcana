"""Sculpted head and open, lined hood. The face looks down the -Y axis."""

from math import cos, exp, hypot, pi, sin, sqrt

from mesh import Mesh


def _mix(a, b, t):
    return a + (b - a) * t


def _unit(v):
    n = sqrt(sum(a * a for a in v))
    return tuple(a / n for a in v)


def _cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0])


def _sample(keys, t):
    """Hermite interpolation with locally limited tangents."""
    j = next((j for j in range(1, len(keys)) if t <= keys[j][0]), len(keys) - 1)
    lo, a, b, hi = keys[max(0, j - 2)], keys[j - 1], keys[j], keys[min(j + 1, len(keys) - 1)]
    h = b[0] - a[0]
    q = max(0.0, min(1.0, (t - a[0]) / h))
    result = []
    for i in range(1, len(a)):
        delta = b[i] - a[i]
        left = (b[i] - lo[i]) * h / (b[0] - lo[0])
        right = (hi[i] - a[i]) * h / (hi[0] - a[0])
        if delta:
            left = delta * max(0.0, min(2.0, left / delta))
            right = delta * max(0.0, min(2.0, right / delta))
        else:
            left = right = 0.0
        result.append(_mix(a[i], b[i], q * q * (3 - 2 * q))
                      + q * (1 - q) * ((1 - q) * left - q * right))
    return tuple(result)


def _bridge(a, b):
    if len(a) == 1:
        return [(a[0], b[(i + 1) % len(b)], b[i]) for i in range(len(b))]
    if len(b) == 1:
        return [(a[i], a[(i + 1) % len(a)], b[0]) for i in range(len(a))]
    return [(a[i], a[(i + 1) % len(a)], b[(i + 1) % len(b)], b[i])
            for i in range(len(a))]


def _solid(rings, materials, loop=False):
    """Orient the complete shell before separating its material regions."""
    coords = [p for ring in rings for p in ring]
    ids, start = [], 0
    for ring in rings:
        ids.append(list(range(start, start + len(ring))))
        start += len(ring)
    following = ids[1:] + ids[:1] if loop else ids[1:]
    strips = [(mat, _bridge(a, b)) for mat, a, b in zip(materials, ids, following)]
    origin = coords[0]
    local = [tuple(v - o for v, o in zip(p, origin)) for p in coords]
    volume = 0.0
    for _, faces in strips:
        for f in faces:
            for j in range(1, len(f) - 1):
                n = _cross(local[f[j]], local[f[j + 1]])
                volume += sum(a * b for a, b in zip(local[f[0]], n))
    groups = {}
    for material, faces in strips:
        if material not in groups:
            groups[material] = Mesh(material), {}
        mesh, lookup = groups[material]
        for f in faces:
            if volume < 0:
                f = f[::-1]
            for i in f:
                if i not in lookup:
                    lookup[i] = mesh.vert(coords[i])
            mesh.face(*(lookup[i] for i in f))


def _single(material, rings):
    _solid(rings, [material] * (len(rings) - 1))


def _loop_solid(material, rings):
    _solid(rings, [material] * len(rings), loop=True)


def _oval(material, center, radii, sectors=24, rows=12):
    x, y, z = center
    rx, ry, rz = radii
    rings = [[(x, y, z - rz)]]
    for i in range(1, rows):
        a = pi * i / rows
        rings.append([(x + rx * sin(a) * cos(b), y + ry * sin(a) * sin(b), z - rz * cos(a))
                      for b in (2 * pi * j / sectors for j in range(sectors))])
    _single(material, rings + [[(x, y, z + rz)]])


# Height, width, foremost sagittal position and rear sagittal position.
_HEAD = (
    (5.946, 0.000, -.128, -.128), (5.957, .060, -.171, -.054),
    (5.984, .115, -.204, .019), (6.029, .162, -.211, .082),
    (6.085, .195, -.208, .125), (6.153, .218, -.207, .159),
    (6.224, .233, -.216, .179), (6.298, .240, -.223, .192),
    (6.379, .237, -.233, .198), (6.467, .231, -.247, .209),
    (6.550, .220, -.242, .205), (6.628, .190, -.221, .178),
    (6.704, .136, -.175, .124), (6.743, .072, -.119, .062),
    (6.763, .000, -.045, -.045),
)


def _g(x, z, cx, cz, sx, sz):
    return exp(-((x - cx) / sx) ** 2 - ((z - cz) / sz) ** 2)


def _relief(x, z):
    x = abs(x)
    return (
        .026 * _g(x, z, .143, 6.280, .090, .077)  # malar ridge
        - .006 * _g(x, z, .155, 6.179, .057, .058)  # below cheek
        - .027 * _g(x, z, .105, 6.385, .071, .051)  # orbit
        + .014 * _g(x, z, .106, 6.450, .089, .044)  # supraorbital ridge
        + .032 * _g(x, z, .000, 6.362, .042, .101)  # nasal bridge
        + .068 * _g(x, z, .000, 6.257, .046, .058)  # nasal tip
        + .022 * _g(x, z, .039, 6.230, .025, .028)  # ala
        - .005 * _g(x, z, .024, 6.208, .017, .023)  # under nose
        + .013 * _g(x, z, .000, 6.141, .107, .056)  # muzzle
        - .003 * _g(x, z, .000, 6.157, .015, .023)  # philtrum
        - .007 * _g(x, z, .000, 6.065, .082, .021)  # below lip
        + .011 * _g(x, z, .000, 6.019, .077, .039)  # chin pad
    )


def _face(x, z):
    w, front, back = _sample(_HEAD, z)
    c = sqrt(max(0.0, 1 - (x / w) ** 2)) if w else 0.0
    mid = (front + back) * .5
    return _mix(mid, front, c ** .63) - _relief(x, z) * c


def _skin():
    rings = [[(0, -.128, _HEAD[0][0])]]
    for row in range(1, 85):
        z = _mix(_HEAD[0][0], _HEAD[-1][0], row / 85)
        w, f, b = _sample(_HEAD, z)
        mid = (f + b) * .5
        ring = []
        for j in range(112):
            a = 2 * pi * j / 112
            c = cos(a)
            x = w * sin(a)
            y = _mix(mid, f, c ** .63) - _relief(x, z) * c if c >= 0 else _mix(mid, b, -c)
            ring.append((x, y, z))
        rings.append(ring)
    _single("skin", rings + [[(0, -.045, _HEAD[-1][0])]])

    neck = (
        (5.684, .110, .116, .035), (5.721, .139, .124, .021),
        (5.790, .126, .119, .017), (5.879, .108, .117, .019),
        (5.962, .112, .120, .025), (6.034, .125, .119, .034),
        (6.080, .097, .093, .041),
    )
    rings = [[(0, neck[0][3], neck[0][0])]]
    for i in range(21):
        z = _mix(neck[0][0], neck[-1][0], i / 20)
        w, d, y = _sample(neck, z)
        rings.append([(w * sin(a), y - d * cos(a), z)
                      for a in (2 * pi * j / 40 for j in range(40))])
    _single("skin", rings + [[(0, neck[-1][3], neck[-1][0])]])

    for s in (-1, 1):
        _oval("skin", (s * .224, -.012, 6.271), (.044, .040, .084))
        _oval("blush", (s * .250, -.044, 6.268), (.017, .009, .048))


def _path(material, points, sides=12, subdivisions=4, hair=False, glints=()):
    """Swept lock or raised line with a front-facing, flattened section."""
    keys = [(i, *point) for i, point in enumerate(points)]
    end = len(keys) - 1

    def frame(t):
        x, y, z, w, d = _sample(keys, t)
        a, b = _sample(keys, t - .015), _sample(keys, t + .015)
        tangent = _unit(tuple(b[i] - a[i] for i in range(3)))
        side = _unit((tangent[2], 0, -tangent[0]))
        front = _cross(side, tangent)
        return (x, y, z), side, front, w, d

    def vertex(t, a, lift=0):
        p, side, front, w, d = frame(t)
        lobes = 1 + .085 * cos(5 * a + .6 * t) + .035 * cos(9 * a - t) if hair else 1
        return tuple(p[i] + side[i] * (w + lift) * cos(a)
                     + front[i] * (d * lobes + lift) * sin(a) for i in range(3))

    rings = [[tuple(points[0][:3])]]
    for j in range(end * subdivisions + 1):
        rings.append([vertex(j / subdivisions, 2 * pi * i / sides) for i in range(sides)])
    _single(material, rings + [[tuple(points[-1][:3])]])

    for start, finish, angle, width in glints:
        stroke = []
        for j in range(13):
            q = j / 12
            t = end * _mix(start, finish, q)
            a = angle + .15 * sin(pi * q)
            p = vertex(t, a, .0007)
            w = width * (.12 + .88 * sin(pi * q) ** .65)
            stroke.append((*p, w, min(w * .46, .0021)))
        _path("hair_glint", stroke, sides=8, subdivisions=1)


def _eye_edge(side, a):
    u = cos(a)
    height = .032 if sin(a) >= 0 else .026
    return side * (.106 + .076 * u), 6.382 + .008 * u + height * (
        1 if sin(a) >= 0 else -1) * abs(sin(a)) ** 1.20


def _eye_y(side, x, z):
    u = (x * side - .106) / .076
    v = z - 6.382 - .008 * u
    h = .032 if v >= 0 else .026
    shape = max(0.0, 1 - u * u - (abs(v) / h) ** (2 / 1.20))
    return _face(x, z) - .0033 - .037 * sqrt(shape)


def _eye_disk(material, side, center, rx, rz, layer, clip=False):
    x0, z0 = center
    rings = [[(x0, _eye_y(side, x0, z0) - layer + .006, z0)]]
    for r in (.40, .73, 1):
        ring = []
        for i in range(40):
            a = 2 * pi * i / 40
            x, z = x0 + rx * cos(a), z0 + rz * sin(a)
            if clip:
                u = (x * side - .106) / .076
                v = max(0.0, 1 - u * u) ** .60
                mid = 6.382 + .008 * u
                z = max(mid - .026 * v + .001, min(mid + .032 * v - .001, z))
            x, z = _mix(x0, x, r), _mix(z0, z, r)
            ring.append((x, _eye_y(side, x, z) - layer, z))
        rings.append(ring)
    _single(material, rings + [[(x0, _eye_y(side, x0, z0) - layer, z0)]])


def _eyes():
    for side in (-1, 1):
        xc, zc = side * .106, 6.382
        rings = [[(xc, _face(xc, zc) + .031, zc)]]
        for i in range(8, 0, -1):
            r = sin((pi / 2) * i / 8)
            coords = [_eye_edge(side, 2 * pi * j / 64) for j in range(64)]
            ring = []
            for x, z in coords:
                x, z = _mix(xc, x, r), _mix(zc, z, r)
                ring.append((x, _eye_y(side, x, z), z))
            rings.append(ring)
        _single("whites", rings + [[(xc, _eye_y(side, xc, zc), zc)]])

        center = (side * .103, 6.384)
        _eye_disk("pupil", side, center, .0310, .030, .0010, clip=True)
        _eye_disk("iris", side, center, .0290, .0288, .0020, clip=True)
        _eye_disk("pupil", side, center, .0120, .0139, .0030)
        for ox, oz, r in ((-.009, .010, .006), (.008, -.008, .0026)):
            x, z = center[0] + ox, center[1] + oz
            _oval("shine", (x, _eye_y(side, x, z) - .0038, z), (r, .0023, r), 14, 8)

        for upper in (False, True):
            points, liner = [], []
            for j in range(17):
                t = j / 16
                x, z = _eye_edge(side, (1 if upper else -1) * pi * t)
                fullness = sin(pi * t) ** .57
                pad = .003 + fullness * (.008 if upper else .007)
                zz = z + pad * (.63 if upper else -.65)
                points.append((x, _face(x, zz) - .0054, zz, pad, .004 + .003 * fullness))
                taper = .0015 + (.0031 if upper else .0011) * fullness
                liner.append((x, _eye_y(side, x, z) - .0015, z, taper, taper * .68))
            _path("skin" if upper else "blush", points, subdivisions=2)
            if upper:
                _path("brows", liner, subdivisions=2)
                x, y, z, _, _ = liner[1]
                _path("brows", [(x - side * .002, y, z, .004, .002),
                                (x + side * .009, y + .001, z - .001, .0028, .0016),
                                (x + side * .016, y + .004, z + .004, .0005, .0006)])

        x, z = _eye_edge(side, pi)
        _oval("blush", (x + side * .003, _face(x, z) - .005, z), (.007, .005, .005), 16, 8)
        brow = ((.036, 6.461, .004), (.055, 6.467, .008), (.087, 6.471, .008),
                (.121, 6.474, .007), (.151, 6.474, .0058),
                (.177, 6.466, .004), (.199, 6.450, .0009))
        points = [(side * x, _face(side * x, z) - .006, z, w, .0035 + .31 * w)
                  for x, z, w in brow]
        _path("brows", points, subdivisions=5)


def _mouth():
    def seam(u):
        return 6.112 + .012 * u * u - .0016 * exp(-((abs(u) - .36) / .22) ** 2)

    for upper in (True, False):
        direction = 1 if upper else -1
        rings = []
        for row in range(45):
            u = (row - 22) / 22
            x = u * .083
            fullness = (1 - u * u) ** .73
            bow = exp(-((abs(u) - .32) / .21) ** 2)
            height = fullness * ((.017 + .016 * bow) if upper else .031)
            z0 = seam(u) + direction * (height / 2 + .00065)
            if row in (0, 44):
                rings.append([(x, _face(x, z0) + .0004, z0)])
                continue
            ring = []
            for a in (2 * pi * i / 24 for i in range(24)):
                z = z0 + height / 2 * sin(a)
                lift = (.0032 + (.0098 if upper else .0133) * cos(a)) * fullness
                ring.append((x, _face(x, z) + .0004 - lift, z))
            rings.append(ring)
        _single("lips", rings)

    for side in (-1, 1):
        nostril = []
        for x, z, r in ((.020, 6.222, .001), (.028, 6.219, .0024),
                        (.035, 6.222, .0028), (.042, 6.226, .0016),
                        (.044, 6.228, .0008)):
            x *= side
            nostril.append((x, _face(x, z) - .0019, z, r, r * .60))
        _path("blush", nostril, sides=10)


def _hair():
    # Under-crown and temple masses sit behind the individual curls.
    _oval("hair", (0, -.023, 6.585), (.205, .157, .184), 40, 22)
    for s in (-1, 1):
        _path("hair", [(s * .149, -.060, 6.640, .045, .051),
                       (s * .211, -.014, 6.521, .054, .066),
                       (s * .230, -.002, 6.369, .056, .075),
                       (s * .222, .013, 6.210, .048, .066),
                       (s * .191, .035, 6.049, .052, .057),
                       (s * .166, .038, 5.910, .038, .040),
                       (s * .132, .060, 5.872, .002, .004)], sides=20, hair=True)

    locks = (
        ((.063, -.142, 6.741, .027, .027), (.001, -.183, 6.720, .047, .038),
         (-.082, -.207, 6.688, .058, .043), (-.162, -.225, 6.633, .052, .041),
         (-.208, -.213, 6.551, .038, .041), (-.228, -.190, 6.446, .039, .046),
         (-.247, -.176, 6.363, .041, .047), (-.236, -.169, 6.264, .036, .047),
         (-.199, -.180, 6.186, .032, .039), (-.183, -.196, 6.114, .027, .032),
         (-.209, -.217, 6.050, .020, .027), (-.236, -.215, 6.017, .012, .017),
         (-.242, -.195, 6.027, .001, .002)),
        ((.076, -.142, 6.752, .019, .025), (.113, -.179, 6.711, .041, .036),
         (.163, -.207, 6.666, .046, .044), (.203, -.209, 6.603, .045, .047),
         (.230, -.191, 6.518, .041, .051), (.237, -.174, 6.426, .041, .048),
         (.228, -.151, 6.331, .047, .054), (.219, -.168, 6.243, .035, .048),
         (.237, -.188, 6.178, .033, .041), (.264, -.201, 6.123, .030, .037),
         (.261, -.213, 6.059, .024, .030), (.218, -.231, 6.023, .014, .022),
         (.191, -.219, 6.036, .001, .002)),
        ((-.194, -.083, 6.622, .029, .030), (-.259, -.076, 6.509, .042, .052),
         (-.290, -.085, 6.386, .039, .050), (-.294, -.096, 6.275, .045, .058),
         (-.270, -.096, 6.160, .042, .055), (-.249, -.077, 6.062, .041, .048),
         (-.256, -.095, 5.976, .033, .042), (-.220, -.135, 5.913, .020, .033),
         (-.169, -.155, 5.915, .010, .018), (-.151, -.145, 5.951, .0008, .002)),
        ((.184, -.074, 6.625, .027, .035), (.245, -.079, 6.527, .040, .052),
         (.279, -.071, 6.406, .044, .056), (.284, -.069, 6.277, .046, .058),
         (.271, -.062, 6.165, .045, .055), (.294, -.088, 6.060, .040, .053),
         (.286, -.121, 5.970, .032, .047), (.244, -.156, 5.918, .020, .031),
         (.199, -.159, 5.890, .012, .021), (.171, -.129, 5.902, .001, .002)),
        ((-.021, -.137, 6.757, .014, .018), (-.103, -.156, 6.731, .028, .027),
         (-.181, -.177, 6.686, .034, .031), (-.232, -.160, 6.602, .027, .036),
         (-.271, -.141, 6.506, .020, .029), (-.278, -.129, 6.419, .001, .003)),
    )
    for i, lock in enumerate(locks):
        glints = ((.105, .43, 1.50, .005), (.25, .55, 2.02, .003),
                  (.60, .87, 1.64, .004)) if i < 2 else (
                      (.26, .60, 1.58, .004), (.68, .86, 1.88, .003))
        _path("hair", lock, sides=28, subdivisions=6, hair=True, glints=glints)


_OPENING = (
    (0, 0, -.235, 6.935), (1, .050, -.253, 6.887),
    (2, .136, -.282, 6.825), (3, .242, -.313, 6.742),
    (4, .348, -.340, 6.631), (5, .411, -.345, 6.502),
    (6, .435, -.310, 6.355), (7, .419, -.245, 6.198),
    (8, .374, -.188, 6.043), (9, .302, -.157, 5.941),
    (10, .191, -.153, 5.857), (11, .093, -.181, 5.821),
    (12, 0, -.195, 5.813),
)

# Interpolate distinct depth sections to lift the pointed crown behind the rim.
_HOOD = (
    (0, 1, 5.813, 6.935), (.09, 1.064, 5.799, 6.972),
    (.19, 1.105, 5.788, 6.980), (.33, 1.102, 5.810, 6.950),
    (.52, 1.020, 5.875, 6.861), (.68, .873, 5.960, 6.771),
    (.82, .659, 6.046, 6.650), (.93, .410, 6.130, 6.534),
    (.985, .170, 6.236, 6.405), (1, 0, 6.320, 6.320),
)


def _hood_point(t, depth, inner=False):
    t %= 24
    x, front_y, z = _sample(_OPENING, t if t <= 12 else 24 - t)
    x *= 1 if t <= 12 else -1
    width, lower, upper = _sample(_HOOD, depth)
    f = (z - 5.813) / (6.935 - 5.813)
    y = _mix(front_y, .370, depth)
    # Small cloth sweeps emerge from the cheek folds without crossing the lip.
    fold = sin(pi * depth) * sin(pi * f) ** 2
    angle = t * pi / 12
    x *= width * (1 + fold * (.018 * cos(7 * angle + 4 * depth)
                             + .009 * cos(13 * angle - 7 * depth)))
    z = _mix(lower, upper, f) + .008 * fold * cos(5 * angle - 4 * depth)
    if inner:
        w = sqrt(max(0, 1 - depth))
        x *= 1 - .145 * w
        z += _mix(.045, -.058, f) * w
        y += _mix(.021, -.039, depth)
    return x, y, z


def _closed_piping(material, path, radius):
    rings = []
    for i, p in enumerate(path):
        previous, following = path[i - 1], path[(i + 1) % len(path)]
        tangent = _unit(tuple(b - a for a, b in zip(previous, following)))
        axis = _unit((tangent[2], 0, -tangent[0]))
        normal = _cross(axis, tangent)
        rings.append([tuple(p[j] + radius * (axis[j] * cos(a) + normal[j] * sin(a))
                            for j in range(3)) for a in (2 * pi * k / 10 for k in range(10))])
    coords = [p for ring in rings for p in ring]
    mesh = Mesh(material)
    ids = [mesh.vert(p) for p in coords]
    for i in range(len(rings)):
        a, b = 10 * i, 10 * ((i + 1) % len(rings))
        for j in range(10):
            k = (j + 1) % 10
            mesh.face(ids[a + j], ids[b + j], ids[b + k], ids[a + k])


def _hood():
    angles = [24 * i / 144 for i in range(144)]
    depths = sorted({p[0] for p in _HOOD[:-1]} | {i / 36 for i in range(36)})
    outer = [[_hood_point(t, d) for t in angles] for d in depths]
    inner = [[_hood_point(t, d, True) for t in angles] for d in depths]
    # Miter the facing into the hood. Each material stays watertight, even
    # when Studio loads the OBJ material buckets independently.
    join = depths.index(.09)
    _single("hood", [[(0, .370, 6.320)], *outer[join:][::-1],
                     *inner[join:], [(0, .331, 6.320)]])
    # A toroidal strip, with the first ring reused at the closing seam.
    _loop_solid("lining", [*outer[:join + 1], *inner[:join + 1][::-1]])

    rim = [tuple(_mix(a, b, .21) for a, b in zip(p, q))
           for p, q in zip(outer[0], inner[0])]
    _closed_piping("trim", [(x, y - .004, z) for x, y, z in rim], .010)
    _closed_piping("trim", [(x, y - .0015, z) for x, y, z in inner[0]], .0042)


def build():
    _skin()
    _eyes()
    _mouth()
    _hair()
    _hood()
