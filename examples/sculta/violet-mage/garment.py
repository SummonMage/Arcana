"""Draft the mage's lined coat, sleeves, mantle, and folded neck wrap.

The clothes use their own pattern pieces: the split skirt is not the lower
part of the torso loft, and each visible skirt hem belongs to a separate gore.
"""

from math import cos, exp, pi, radians, sin

from mesh import Mesh, cross, sub, tube, unit


def _mix(a, b, t):
    return (1 - t) * a + t * b


def _stations(rows, subdivisions=3):
    """Interpolate cut lines without rounding off the hem or cuff profile."""
    for i, (a, b) in enumerate(zip(rows, rows[1:])):
        prev = rows[max(0, i - 1)]
        following = rows[min(len(rows) - 1, i + 2)]
        for j in range(subdivisions):
            t = j / subdivisions
            yield tuple(
                _mix(x, y, t)
                + t * (1 - t) * ((1 - t) * ((y - p) / 2 - (y - x))
                                 + t * ((y - x) - (q - x) / 2))
                for p, x, y, q in zip(prev, a, b, following)
            )
    yield rows[-1]


def _shell(rows, fabric, *, thickness=.026, closed=False, flip=False):
    """Make the fabric and its slightly inset lining two watertight solids."""
    points = [p for row in rows for p in row]
    width = len(rows[0])
    faces = []
    normals = [[0., 0., 0.] for _ in points]
    boundary = set()
    for r in range(len(rows) - 1):
        for c in range(width if closed else width - 1):
            n = (c + 1) % width
            face = (r*width+c, r*width+n, (r+1)*width+n, (r+1)*width+c)
            if flip:
                face = face[::-1]
            faces.append(face)
            a, b, d, e = (points[i] for i in face)
            normal = cross(sub(d, a), sub(e, b))
            for i in face:
                for k in range(3):
                    normals[i][k] += normal[k]
            for i, j in zip(face, face[1:] + face[:1]):
                if (j, i) in boundary:
                    boundary.remove((j, i))
                else:
                    boundary.add((i, j))

    normals = [unit(n) for n in normals]
    edges = sorted(boundary)
    for material, outer, inner in ((fabric, 0, .58*thickness),
                                   ("lining", .64*thickness, thickness)):
        mesh = Mesh(material)
        a, b = [
            [mesh.vert(tuple(x - offset*y for x, y in zip(p, n)))
             for p, n in zip(points, normals)]
            for offset in (outer, inner)
        ]
        for face in faces:
            mesh.face(*(a[i] for i in face))
            mesh.face(*(b[i] for i in reversed(face)))
        for i, j in edges:
            mesh.face(a[j], a[i], b[i], b[j])


def _cord(points, radius=.017, material="trim", closed=False):
    """Small decorative welting; collar and cuff loops have no end caps."""
    if not closed:
        tube(material, points, radius, sides=8)
        return
    center = [sum(p[k] for p in points) / len(points) for k in range(3)]
    mesh = Mesh(material)
    bands = []
    for i, point in enumerate(points):
        tangent = unit(sub(points[(i+1) % len(points)], points[i-1]))
        radial = sub(point, center)
        normal = unit(cross(tangent, radial))
        radial = cross(normal, tangent)
        bands.append([mesh.vert(tuple(
            p + radius*(u*cos(j*pi/4) + v*sin(j*pi/4))
            for p, u, v in zip(point, radial, normal)
        )) for j in range(8)])
    for i, row in enumerate(bands):
        next_row = bands[(i+1) % len(bands)]
        for j in range(8):
            n = (j+1) % 8
            mesh.face(row[j], row[n], next_row[n], next_row[j])


def _bodice():
    # Height, half width, half depth, front offset, shaped bust allowance.
    stations = (
        (4.25, .462, .272, .014, .00),
        (4.45, .394, .253, .018, .00),
        (4.67, .400, .268, .024, .02),
        (4.88, .448, .293, .026, .04),
        (5.06, .501, .307, .035, .095),
        (5.24, .537, .309, .039, .093),
        (5.41, .579, .281, .026, .046),
        (5.53, .581, .239, .024, .01),
        (5.62, .430, .203, .022, .00),
        (5.73, .241, .187, .018, .00),
        (5.83, .204, .167, .016, .00),
    )

    def at(row, a, lift=0):
        z, rx, ry, cy, bust = row
        breast = bust * exp(-((abs(a) - .45) / .30)**2)
        return ((rx + lift) * sin(a), cy - (ry + breast + lift) * cos(a), z)

    count = 64
    profiles = list(_stations(stations))
    rows = [[at(row, 2*pi*c/count - pi) for c in range(count)] for row in profiles]
    _shell(rows, "purple", closed=True, thickness=.017)
    for sign in (-1, 1):
        path = [at(row, sign * (.49 + .22*sin(pi*i/(len(profiles)-1))), .010)
                for i, row in enumerate(profiles)]
        _cord(path, .014)
        path = [at(row, sign * (1.48 + .10*sin(pi*i/(len(profiles)-1))), .008)
                for i, row in enumerate(profiles[:-4])]
        _cord(path, .010, "trim_dark")
    _cord([at(row, 0, .011) for row in profiles], .011, "trim_dark")


def _sleeve(stations, *, hanging):
    profiles = list(_stations(stations, 4))
    rows = []
    count = 40
    for r, (x, y, z, depth, breadth, drop) in enumerate(profiles):
        a = profiles[max(0, r - 1)]
        b = profiles[min(len(profiles) - 1, r + 1)]
        axis = unit(sub(b[:3], a[:3]))
        across = unit(cross(axis, (0, -1, 0)))
        front = cross(across, axis)
        t = r / (len(profiles) - 1)
        row = []
        for c in range(count):
            q = 2*pi*c/count
            flute = ((sin(5*q + 2*t) * .044 + cos(8*q - t) * .025)
                     if hanging else
                     (sin(3*q + 2*t) * .012 + cos(5*q - t) * .006)) * t**1.6
            # The open left bell drops on the far side and lifts along the arm.
            tail = drop * (.5 + .5*sin(q))**2
            row.append(tuple(
                p + f * (depth + flute) * cos(q)
                + v * (breadth + flute) * sin(q) + h * tail
                for p, f, v, h in zip((x, y, z), front, across,
                                      (0, 0, -1) if hanging else axis)
            ))
        rows.append(row)
    _shell(rows, "purple", closed=True, thickness=.033)
    _cord(rows[-1], .025 if hanging else .021, closed=True)
    _cord(rows[-3], .010, "trim_dark", closed=True)
    _cord([row[0] for row in rows[3:-2]], .011, "trim_dark")


def _sleeves():
    # xyz, front-to-back radius, side radius, low cuff drape.
    _sleeve((
        (-.48, .027, 5.46, .235, .223, .00),
        (-.665, .022, 5.28, .241, .213, .00),
        (-.746, .012, 5.02, .206, .187, .02),
        (-.815, -.013, 4.73, .192, .187, .04),
        (-.883, -.037, 4.48, .229, .215, .10),
        (-.960, -.047, 4.22, .365, .335, .19),
        (-1.001, -.074, 4.10, .421, .375, .34),
    ), hanging=True)
    _sleeve((
        (.48, .027, 5.46, .233, .224, .00),
        (.661, .028, 5.27, .237, .229, .00),
        (.760, .010, 5.00, .203, .187, .01),
        (.831, -.009, 4.78, .179, .173, .02),
        (.934, -.062, 4.665, .171, .176, .01),
        (1.070, -.132, 4.650, .207, .195, .045),
        (1.155, -.170, 4.648, .224, .211, .06),
    ), hanging=False)


def _petal(stations, fabric, *, reverse=False, seed=0, braid=True):
    """An open radially drafted gore with a rounded knife pleat and cut tip.

    Stations give z, ellipse radii and shift, two angles, crosswise slant,
    drop at the center of the hem, and the amplitude of the longitudinal pleat.
    """
    rows = []
    for z, rx, ry, cy, start, end, slant, tip, fold in _stations(stations):
        row = []
        for c in range(25):
            t = c/24
            a = radians(_mix(start, end, t)) * (-1 if reverse else 1)
            pleat = fold * (cos(5*pi*t + seed) + .39*sin(9*pi*t - seed))
            pleat *= sin(pi*t)**.65
            row.append(((rx + pleat) * sin(a), cy - (ry + pleat) * cos(a),
                        z + slant*(t - .5) - tip*sin(pi*t)**1.7))
        rows.append(row)
    _shell(rows, fabric, flip=not reverse, thickness=.035)
    if braid:
        _cord([row[0] for row in rows] + rows[-1][1:]
              + [row[-1] for row in rows[-2::-1]], .019)
    else:
        _cord(rows[-1], .014, "trim_dark")


def _skirt():
    _petal((
        (4.44, .433, .287, .04, 12, 144, .01, .00, .014),
        (4.07, .585, .378, .05, 27, 151, .04, .00, .026),
        (3.53, .735, .463, .075, 43, 155, .09, .05, .061),
        (2.84, .862, .551, .13, 56, 148, .13, .11, .093),
        (2.17, .960, .625, .24, 65, 128, .20, .16, .103),
        (1.78, 1.000, .690, .32, 78, 107, .27, .23, .057),
    ), "purple_dark", seed=.35)
    _petal((
        (4.44, .439, .294, .04, 13, 147, -.01, .00, .013),
        (4.06, .583, .386, .05, 25, 157, .04, .00, .025),
        (3.51, .721, .470, .05, 39, 157, .09, .06, .065),
        (2.80, .864, .581, .09, 52, 152, .16, .11, .100),
        (2.15, .975, .664, .15, 61, 139, .24, .17, .104),
        (1.86, 1.032, .740, .18, 71, 119, .33, .23, .059),
    ), "purple_dark", reverse=True, seed=1.20)
    _petal((
        (4.40, .448, .310, .04, 108, 204, -.01, .00, .012),
        (3.98, .593, .437, .10, 120, 217, .04, .00, .030),
        (3.32, .723, .534, .17, 127, 211, .11, .05, .060),
        (2.50, .826, .638, .31, 137, 202, .19, .10, .087),
        (1.71, .903, .774, .49, 149, 195, .22, .19, .090),
        (1.32, .949, .830, .58, 162, 188, .14, .26, .061),
    ), "purple_dark", seed=2.5, braid=False)
    _petal((
        (4.42, .467, .319, .04, 91, 147, .00, .00, .010),
        (4.02, .614, .449, .10, 98, 153, .06, .01, .028),
        (3.40, .751, .565, .20, 110, 156, .11, .04, .051),
        (2.72, .874, .696, .35, 121, 161, .15, .06, .065),
        (1.93, .944, .820, .50, 139, 161, .25, .10, .060),
        (1.51, .955, .866, .59, 149, 156, .12, .15, .025),
    ), "purple", reverse=True, seed=2, braid=False)
    _petal((
        (4.46, .460, .313, .03, 14, 123, .00, .00, .021),
        (4.10, .629, .432, .04, 23, 137, .04, .00, .032),
        (3.64, .775, .526, .08, 29, 126, .09, .035, .069),
        (3.11, .905, .598, .14, 39, 114, .13, .05, .077),
        (2.69, .985, .654, .19, 48, 97, .15, .12, .079),
        (2.48, 1.023, .678, .23, 57, 79, .16, .19, .038),
    ), "purple", seed=1.05)
    _petal((
        (4.47, .467, .320, .03, 13, 128, -.01, .00, .013),
        (4.09, .654, .456, .04, 26, 123, .04, .00, .031),
        (3.57, .793, .560, .065, 34, 110, .08, .04, .067),
        (3.07, .905, .648, .105, 44, 100, .13, .06, .085),
        (2.83, .969, .687, .132, 56, 91, .15, .10, .075),
        (2.68, .995, .706, .155, 69, 87, .11, .14, .035),
    ), "purple", reverse=True, seed=-.6)


def _tabard():
    # Developed as its own panel. The long lower dart and double-bound hem
    # distinguish it from the larger angular flaps moving away to either side.
    stations = (
        (4.47, -.002, -.290, .218, .000),
        (4.19, -.012, -.381, .270, .000),
        (3.82, -.051, -.430, .293, .015),
        (3.34, -.075, -.461, .252, .065),
        (2.92, -.076, -.467, .210, .100),
        (2.60, -.100, -.470, .177, .125),
        (2.49, -.113, -.465, .165, .149),
    )
    rows = []
    for z, x, y, half, drop in _stations(stations, 4):
        row = []
        for c in range(21):
            t = c/10 - 1
            ridge = .054*(1 - abs(t)) + .017*sin(pi*t)
            row.append((x + half*t, y - ridge, z - drop*(1 - abs(t))))
        rows.append(row)
    _shell(rows, "purple", flip=True, thickness=.042)
    _cord([row[0] for row in rows] + rows[-1][1:]
          + [row[-1] for row in rows[-2::-1]], .022)
    for c in (2, 18):
        _cord([row[c] for row in rows[:-1]], .009, "trim_dark")
    diamond = [(-.076, -.522, 3.45), (.025, -.512, 3.23),
               (-.081, -.532, 2.984), (-.186, -.493, 3.23)]
    _cord(diamond, .017, "embroidery", closed=True)
    small = [(-.079, -.529, 3.32), (-.040, -.529, 3.23),
             (-.079, -.536, 3.14), (-.120, -.519, 3.23)]
    _cord(small, .010, "embroidery", closed=True)


def _mantle_piece(side, upper):
    # Each mantle half is open at the collar fastening and sweeps to the back.
    # Its hem is scalene: shoulder point first, then two smaller rear points.
    rows = []
    for r in range(13):
        t = r/12
        row = []
        for c in range(37):
            u = c/36
            a = radians(_mix(12 if upper else 18, 177 if upper else 181, u))
            crest = sin(a)**2
            points = (exp(-((u-.46)/.101)**2) * .24
                      + exp(-((u-.72)/.091)**2) * .105)
            fold = (.023*sin(8*pi*u + side*.6) + .008*cos(15*pi*u)) * t
            rx = _mix(.205, (.780 if upper else .925) + fold + .042*points, t)
            ry = _mix(.191, (.357 if upper else .414) + fold, t)
            z = _mix(5.855 if upper else 5.766,
                     (5.515 if upper else 5.312) + .035*cos(a)
                     - points*(.82 if upper else 1.35) - .04*crest, t)
            z += (.074 if upper else .092) * sin(pi*t) * crest
            row.append((side*rx*sin(a), .025 - ry*cos(a), z))
        rows.append(row)
    fabric = "purple" if upper else "purple_dark"
    _shell(rows, fabric, flip=side > 0, thickness=.031)
    _cord([row[0] for row in rows] + rows[-1][1:], .020 if upper else .023)
    if upper:
        _cord(rows[-3], .010, "trim_dark")


def _scarf():
    # Closed strips overlap like three hand-wound turns of a folded scarf.
    for i, (center, width, rx, ry) in enumerate((
        (5.742, .159, .303, .234),
        (5.838, .143, .279, .227),
        (5.929, .141, .250, .215),
    )):
        rows = []
        for r in range(8):
            t = r/7
            row = []
            for c in range(48):
                a = c*2*pi/48
                bulge = sin(pi*t) * (.040 - .012*cos(3*a + i))
                twist = .062*sin(a + .9*i) + .017*sin(3*a - i)
                front = (.067 - i*.014) * max(0, cos(a))**2
                z = center + width*(t - .5) + twist - front
                row.append(((rx + bulge)*sin(a), .013 - (ry + bulge)*cos(a), z))
            rows.append(row)
        fabric = "purple_dark" if i == 0 else "purple"
        _shell(rows, fabric, closed=True, thickness=.021)
        _cord(rows[0], .013, "trim_dark", closed=True)
        if i == 1:
            _cord(rows[-1], .012, "trim", closed=True)
        elif i == 2:
            _cord(rows[5], .009, "purple_light", closed=True)

    # A single broad cowl falls into a scoop between its tucked-in ends.
    # Two ridges run along the fold, shallower where it wraps around the neck.
    rows = []
    for r in range(23):
        t = r/22
        row = []
        for c in range(37):
            a = radians(_mix(-100, 104, c/36))
            mid = max(0, cos(a))
            ridge = (.041*exp(-((t-.29)/.15)**2)
                     + .048*exp(-((t-.75)/.15)**2)) * mid**.75
            x = .032*t + _mix(.270, .420, t)*sin(a)
            y = -.115 - _mix(.146, .269, t)*cos(a) - ridge
            z = _mix(5.84, 5.715, t) - _mix(.062, .262, t)*mid**1.28
            z += _mix(.018, .047, t) * sin(a)
            row.append((x, y, z))
        rows.append(row)
    _shell(rows, "purple", flip=True, thickness=.027)
    _cord(rows[-1], .012, "trim_dark")


def build():
    """Add the complete cloth outfit to the shared mesh material buckets."""
    _bodice()
    _sleeves()
    _skirt()
    _tabard()
    for side in (-1, 1):
        _mantle_piece(side, upper=False)
        _mantle_piece(side, upper=True)
    _scarf()
