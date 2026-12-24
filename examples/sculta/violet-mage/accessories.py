"""Leatherwork, limbs, alchemical kit and the violet crystal staff."""

from math import cos, pi, sin, sqrt

from mesh import Mesh, ellipsoid, loft, tube


TAU = 2 * pi


def add(a, b):
    return tuple(x + y for x, y in zip(a, b))


def sub(a, b):
    return tuple(x - y for x, y in zip(a, b))


def mul(a, scale):
    return tuple(x * scale for x in a)


def unit(a):
    return mul(a, 1 / sqrt(sum(x * x for x in a)))


def cross(a, b):
    x, y, z = a
    u, v, w = b
    return y * w - z * v, z * u - x * w, x * v - y * u


def mix(a, b, fraction):
    return add(a, mul(sub(b, a), fraction))


def oval(cx, cy, z, rx, ry, sides=36, tilt=0):
    return [
        (cx + rx * cos(a), cy + ry * sin(a), z + tilt * cos(a))
        for a in (TAU * i / sides for i in range(sides))
    ]


def profile(material, sections):
    loft(material, [oval(*section) for section in sections])


def loop(material, rings):
    """Closed indexed loft without duplicate seam vertices or end caps."""
    mesh = Mesh(material)
    rows = [[mesh.vert(p) for p in ring] for ring in rings]
    for low, high in zip(rows, rows[1:] + rows[:1]):
        for i in range(len(low)):
            j = (i + 1) % len(low)
            mesh.face(low[i], low[j], high[j], high[i])


def band(material, x, y, z, rx, ry, width, wall=.023, tilt=0):
    """A closed strap wall; preserve the opening instead of capping it."""
    rings = [
        oval(x, y, z - width / 2, rx, ry, tilt=tilt),
        oval(x, y, z + width / 2, rx, ry, tilt=tilt),
        oval(x, y, z + width / 2, rx - wall, ry - wall, tilt=tilt),
        oval(x, y, z - width / 2, rx - wall, ry - wall, tilt=tilt),
    ]
    loop(material, rings)


def ribbon(material, path, width, thickness, normal=(0, -1, 0)):
    """Box-section strap with a smoothly mitered centerline."""
    rings = []
    for i, p in enumerate(path):
        t = unit(sub(path[min(i + 1, len(path) - 1)], path[max(i - 1, 0)]))
        u = mul(unit(cross(normal, t)), width / 2)
        v = mul(unit(cross(t, u)), thickness / 2)
        rings.append([add(add(p, mul(u, i)), mul(v, j))
                      for i, j in ((-1, -1), (1, -1), (1, 1), (-1, 1))])
    loft(material, rings)


def edged_strap(path, width, base="leather_dark", normal=(0, -1, 0)):
    ribbon(base, path, width, .029, normal)
    for side in (-1, 1):
        edge = []
        for i, p in enumerate(path):
            t = sub(path[min(i + 1, len(path) - 1)], path[max(i - 1, 0)])
            shift = mul(unit(cross(normal, t)), side * width * .38)
            edge.append(add(add(p, shift), mul(normal, .016)))
        tube("leather_edge", edge, .007, sides=6)


def stud(material, x, y, z, radius=.025):
    ellipsoid(material, (x, y, z), (radius, radius * .45, radius), sectors=10, rings=5)


def buckle(x, y, z, w, h, material="brass", slope=0):
    """Chamfered rectangular frame, roller and a separate tongue."""
    def point(u, v, dy=0):
        return x + u, y + dy, z + v + slope * u

    c = min(w, h) * .19
    coords = [
        (-w / 2 + c, -h / 2), (w / 2 - c, -h / 2), (w / 2, -h / 2 + c),
        (w / 2, h / 2 - c), (w / 2 - c, h / 2), (-w / 2 + c, h / 2),
        (-w / 2, h / 2 - c), (-w / 2, -h / 2 + c),
    ]
    for a, b in zip(coords, coords[1:] + coords[:1]):
        tube(material, [point(*a), point(*b)], .018, sides=8)
    tube(material, [point(-w * .44, -.018, -.007), point(w * .39, .007, -.015)],
         [.012, .009], sides=8)


def boot(x, y, side, cuff):
    # The projecting toe and separately stacked heel give the silhouette
    # different weight at the back and front, even in profile.
    sole_front = [
        (x + side * .043, y - .211, .065, .166, .252),
        (x + side * .047, y - .215, .092, .201, .282),
        (x + side * .043, y - .204, .143, .207, .293),
        (x + side * .027, y - .155, .184, .211, .329),
    ]
    profile("boot_sole", sole_front)
    profile("boot_sole", [
        (x - side * .015, y + .102, .004, .151, .125),
        (x - side * .017, y + .104, .028, .171, .143),
        (x - side * .020, y + .105, .121, .169, .143),
        (x - side * .023, y + .088, .200, .176, .161),
    ])
    for z in (.029, .067, .106):
        band("leather_dark", x - side * .017, y + .103, z, .174, .146, .012)
    band("leather_edge", x + side * .027, y - .150, .162, .213, .331, .022)
    profile("boot_leather", [
        (x + side * .029, y - .146, .162, .209, .329),
        (x + side * .027, y - .145, .224, .207, .321),
        (x + side * .022, y - .134, .279, .193, .291),
        (x + side * .009, y - .054, .353, .163, .234),
        (x - side * .006, y + .062, .468, .150, .160),
        (x - side * .008, y + .078, .590, .153, .151),
        (x - side * .013, y + .090, .786, .171, .167),
        (x - side * .023, y + .105, 1.050, .204, .195),
        (x - side * .030, y + .114, 1.360, .225, .207),
        (x - side * .039, y + .100, cuff - .242, .214, .198),
        (x - side * .045, y + .072, cuff, .209, .183),
    ])
    for z, cy, rx, ry, slope in [
        (.524, y + .067, .165, .174, .022 * side),
        (cuff - .261, y + .103, .226, .209, -.075 * side),
    ]:
        band("leather_dark", x - side * .020, cy, z, rx, ry, .083, tilt=slope)
        for dz in (-.034, .034):
            band("leather_edge", x - side * .020, cy, z + dz, rx + .003, ry + .003,
                 .009, tilt=slope)
        buckle(x + side * .054, cy - ry - .022, z, .121, .086,
               slope=slope / rx)
    # The turned-down leather cuff has its own rolled rims and pressed seams.
    for z, rx, ry, width, material in [
        (cuff - .141, .237, .215, .195, "leather_dark"),
        (cuff - .080, .243, .218, .139, "boot_leather"),
        (cuff - .190, .242, .216, .032, "leather_edge"),
        (cuff + .003, .237, .209, .037, "leather_edge"),
    ]:
        band(material, x - side * .043, y + .083, z, rx, ry, width, tilt=.036 * side)
    tube("leather_dark", [
        (x + side * .139, y - .047, .310), (x + side * .155, y + .040, .435),
        (x + side * .143, y + .057, .637), (x + side * .178, y + .059, .965),
        (x + side * .183, y + .080, 1.366),
        (x + side * .164, y + .040, cuff - .234),
    ], .010, sides=8)
    # Toe-cap welt and lighter exposed saddle stitches.
    points = [(x + side * .036 + .186 * cos(a),
               y - .154 + .290 * sin(a), .207 + .023 * abs(cos(a)))
              for a in (pi + pi * i / 20 for i in range(21))]
    tube("leather_edge", points, .008, sides=6)
    for i in range(1, 20, 2):
        tube("wrap_light", [add(points[i], (0, 0, .006)),
                            add(mix(points[i], points[i + 1], .55), (0, 0, .006))],
             .0045, sides=5)


def lower_body():
    for side, x, y, cuff in [(-1, -.53, -.035, 1.785), (1, .48, .140, 1.847)]:
        boot(x, y, side, cuff)
        sections = [
            (x - .050 * side, y + .080, cuff - .075, .187, .168),
            (x - .071 * side, y + .053, 2.003, .176, .161),
            (x - .103 * side, y + .026, 2.180, .167, .152),
            (x - .128 * side, y + .004, 2.361, .174, .173),
            (x - .153 * side, y * .69, 2.604, .200, .190),
            (x - .185 * side, y * .48, 2.901, .222, .207),
            (side * .292, y * .38, 3.333, .243, .225),
            (side * .244, y * .26, 3.721, .253, .240),
            (side * .221, y * .15, 4.055, .247, .251),
            (side * .219, .014, 4.460, .241, .254),
        ]
        profile("pants_charcoal", sections)
        tube("pants_seam", [(cx + side * rx * .86, cy - ry * .51, z)
                            for cx, cy, z, rx, ry in sections[1:]], .012, sides=8)
        z = 2.279 if side < 0 else 2.235
        ribbon("pants_seam", [(x - side * .20, y - .126, z + .028),
                              (x - side * .10, y - .131, z),
                              (x + side * .015, y - .111, z + .014)], .027, .012)


def wraps(elbow, wrist):
    axis = unit(sub(wrist, elbow))
    u = unit(cross(axis, (0, 1, 0)))
    v = cross(axis, u)

    def coil(t, a, radius):
        return add(mix(elbow, wrist, t),
                   add(mul(u, radius * cos(a)), mul(v, radius * .86 * sin(a))))

    def round_ring(t, radius, n=24):
        return [coil(t, TAU * i / n, radius) for i in range(n)]

    loft("wrap_leather", [round_ring(t, r) for t, r in [
        (.075, .150), (.185, .164), (.344, .154), (.535, .141), (.777, .123),
        (.960, .105), (1.036, .103),
    ]])
    span = .154
    for j in range(6):
        t = .156 + j * .142
        radius = .171 - j * .0106
        rings = []
        for i in range(34):
            a = TAU * i / 30 + .7 * j
            low = t - span / 2 + .029 * sin(a + j * 1.8) + i * .00072
            rr = radius + .0035 * cos(a * 2 + j)
            rings.append([coil(low, a, rr), coil(low + span, a, rr),
                          coil(low + span, a, rr - .022), coil(low, a, rr - .022)])
        loft("leather_dark" if j in (1, 4) else "wrap_leather", [r[::-1] for r in rings])
        tube("wrap_light", [ring[1] for ring in rings], .0075, sides=6)
    for t in (.873, .997):
        loop("leather_edge", [round_ring(t - .013, .117), round_ring(t + .013, .117),
                              round_ring(t + .013, .094), round_ring(t - .013, .094)])


def hands():
    wraps((-.81, -.01, 4.69), (-.88, -.13, 3.65))
    wraps((.81, .00, 4.63), (1.35, -.25, 4.65))

    # Relaxed left hand: staggered knuckles, different phalanx lengths,
    # bent fingertips and a separately opposed thumb.
    ellipsoid("skin", (-.881, -.145, 3.623), (.093, .062, .137), sectors=20, rings=12)
    ellipsoid("skin", (-.890, -.146, 3.534), (.103, .063, .116), sectors=20, rings=12)
    for i, (x, end) in enumerate([(-.969, 3.329), (-.921, 3.284),
                                   (-.871, 3.296), (-.826, 3.334)]):
        spread = (-.027, -.014, .008, .030)[i]
        dy = (0, -.008, -.010, -.005)[i]
        points = [(x, -.144 + dy, 3.48),
                  (x + spread * .67, -.147 + dy, 3.48 + (end - 3.48) * .49),
                  (x + spread, -.178 + dy, end + .039),
                  (x + spread * .86, -.193 + dy, end)]
        r = (.025, .029, .028, .024)[i]
        tube("skin", points, [r, r * .91, r * .74, r * .58], sides=10)
        ellipsoid("skin", points[-1], (r * .59, r * .59, r * .68), sectors=10, rings=6)
    tube("skin", [(-.814, -.156, 3.605), (-.763, -.188, 3.547),
                  (-.756, -.225, 3.495), (-.784, -.244, 3.467)],
         [.038, .034, .027, .020], sides=12)
    # Right mesh lies around the shaft and leaves its center free.
    ellipsoid("skin", (1.401, -.282, 4.652), (.106, .090, .120), sectors=20, rings=12)
    ellipsoid("skin", (1.438, -.327, 4.661), (.075, .060, .099), sectors=20, rings=12)
    for i in range(4):
        z = (4.752, 4.701, 4.651, 4.605)[i]
        reach = (.008, .014, .005, -.014)[i]
        tube("skin", [(1.416, -.307, z - .004), (1.462, -.373, z + .010),
                      (1.520 + reach, -.382, z + .008), (1.574 + reach, -.351, z - .002),
                      (1.574 + reach, -.306, z - .012), (1.551, -.276, z - .025)],
             [.037, .035, .029, .029, .025, .019], sides=10)
        ellipsoid("skin", (1.518 + reach, -.375, z + .006), (.036, .029, .029),
                  sectors=12, rings=8)
    tube("skin", [(1.374, -.249, 4.694), (1.409, -.220, 4.751),
                  (1.471, -.223, 4.778), (1.516, -.261, 4.751)],
         [.043, .042, .033, .025], sides=12)


def pouch():
    x, y = .635, -.288
    for anchor, shift in [((.384, -.220, 4.555), -.102), ((.488, -.117, 4.549), .103)]:
        edged_strap([anchor, (anchor[0] + .030, anchor[1] - .024, 4.454),
                     (x + shift, y + .022, 4.318), (x + shift, y - .060, 4.251)], .067)
    profile("leather_dark", [(x + .035, y, 3.839, .151, .092),
                             (x + .032, y, 3.865, .186, .128),
                             (x + .018, y, 3.970, .217, .147),
                             (x + .005, y, 4.168, .220, .135),
                             (x, y, 4.277, .204, .100)])
    profile("boot_leather", [(x + .035, y - .072, 3.852, .151, .051),
                             (x + .031, y - .081, 3.881, .186, .059),
                             (x + .020, y - .092, 3.983, .206, .066),
                             (x + .006, y - .088, 4.171, .207, .059),
                             (x, y - .063, 4.245, .192, .045)])
    flap = [
        (x - .211, y - .060, 4.267), (x - .200, y - .145, 4.180),
        (x - .161, y - .162, 4.110), (x - .066, y - .172, 4.063),
        (x + .011, y - .177, 4.037), (x + .096, y - .172, 4.069),
        (x + .178, y - .149, 4.119), (x + .207, y - .121, 4.176),
        (x + .216, y - .027, 4.269), (x + .099, y + .061, 4.293),
        (x - .098, y + .053, 4.290),
    ]
    loft("wrap_leather", [[add(p, (0, .029, -.009)) for p in flap], flap])
    tube("leather_edge", flap[:9], .012, sides=8)
    for a, b in zip(flap, flap[1:9]):
        for f in (.25, .66):
            tube("wrap_light", [add(mix(a, b, g), (0, -.004, .013))
                                for g in (f, f + .12)], .005, sides=6)
    edged_strap([(x + .005, y - .166, 4.207), (x + .01, y - .196, 4.075),
                 (x + .014, y - .173, 3.956)], .069)
    buckle(x + .012, y - .209, 4.044, .082, .092)
    stud("brass_dark", x + .009, y - .192, 4.176, .017)


def flask(x, y, z, scale, lean):
    def ring(h, r):
        return oval(x + lean * h, y, z + scale * h, r * scale, r * scale * .92, 28)

    # A seamless luminous globe with colored glass confined to the neck.
    outline = [(0, .084), (.030, .133), (.091, .181), (.186, .200),
               (.277, .166), (.350, .097), (.388, .062), (.467, .062)]
    layers = [ring(h, r) for h, r in outline]
    loft("potion_violet", layers[:6])
    loft("potion_glass", layers[5:])
    loft("potion_glass", [ring(h, r) for h, r in [(.451, .079), (.475, .086),
                                                  (.499, .078), (.502, .057)]])
    loft("cork", [ring(h, r) for h, r in [(.485, .053), (.540, .063), (.572, .058)]])
    anchor = x + lean * .435
    band("brass_dark", anchor, y, z + .428 * scale, .073 * scale, .069 * scale,
         .025 * scale)
    highlight = [
        (x + lean * h - r * scale * .56, y - r * scale * .778, z + h * scale)
        for h, r in [(.140, .194), (.185, .200), (.234, .187), (.271, .168)]
    ]
    tube("crystal_light", highlight, [.006, .009, .007, .003], sides=7)
    edged_strap([(anchor, y + .023, z + .461 * scale),
                 (anchor + .013, y + .072, z + .530 * scale),
                 (anchor * .89, -.320, 4.410),
                 (anchor * .79, -.275, 4.467)], .041)


def belts():
    for z, rx, ry, width, tilt in [
        (4.501, .534, .327, .166, .020),
        (4.333, .520, .320, .116, -.077),
    ]:
        band("leather_dark", 0, .017, z, rx, ry, width, tilt=tilt)
        for dz in (-width * .4, width * .4):
            band("leather_edge", 0, .017, z + dz, rx + .003, ry + .003, .013, tilt=tilt)
    edged_strap([(-.163, -.306, 4.497), (0, -.342, 4.498), (.301, -.283, 4.517)], .111)
    buckle(.034, -.363, 4.501, .226, .146)
    buckle(-.236, -.295, 4.355, .138, .090, "steel", slope=-.15)
    for i in range(4):
        x = .185 + .048 * i
        stud("brass_dark", x, -.341 + .18 * (x - .185), 4.506 + .04 * x, .013)
    for x, y, z in [(-.324, -.257, 4.47), (.330, -.255, 4.465), (.446, -.155, 4.415)]:
        edged_strap([(x, y, z - .122), (x, y - .023, z), (x, y, z + .119)], .049)

    harness = [(-.479, -.140, 4.391), (-.336, -.177, 4.604),
               (-.175, -.282, 4.818), (-.066, -.292, 4.947),
               (.056, -.315, 5.079), (.174, -.361, 5.200),
               (.275, -.327, 5.309), (.368, -.264, 5.422),
               (.414, -.224, 5.512), (.442, -.145, 5.584), (.421, .041, 5.634)]
    edged_strap(harness, .104)
    buckle(-.063, -.320, 4.951, .102, .106, slope=.38)
    for x, y, z in [(-.322, -.214, 4.623), (.267, -.358, 5.301), (.330, -.319, 5.377)]:
        stud("brass", x, y, z, .022)
    edged_strap([(.421, .041, 5.634), (.382, .196, 5.550), (.234, .283, 5.396),
                 (.028, .360, 5.185), (-.182, .307, 4.958), (-.327, .206, 4.656),
                 (-.505, .093, 4.416), (-.479, -.140, 4.391)], .099, normal=(0, 1, 0))
    pouch()
    flask(-.489, -.405, 4.004, .77, -.052)
    flask(-.729, -.366, 3.952, .64, .028)


def crystal():
    x, y = 1.706, -.311
    angles = [TAU * i / 7 + .19 for i in range(7)]

    def shard_ring(z, rx, ry, shift, phase, offsets):
        return [(x + shift + rx * cos(a + phase), y + ry * sin(a + phase), z + offsets[i])
                for i, a in enumerate(angles)]

    bottom = shard_ring(5.974, .087, .078, -.031, .05, [.03, 0, .09, .03, .07, .01, .04])
    lower = shard_ring(6.202, .236, .187, -.020, .00, [.01, -.02, .03, 0, -.04, -.03, .04])
    upper = shard_ring(6.526, .201, .159, .024, -.10, [.020, .029, -.041, .052, .002, -.018, .013])
    tip = (1.777, -.324, 6.783)

    mesh = Mesh("crystal_violet")
    a, b, c = [[mesh.vert(p) for p in ring] for ring in (bottom, lower, upper)]
    tip_id = mesh.vert(tip)
    for i in range(7):
        j = (i + 1) % 7
        mesh.face(a[i], a[j], b[j], b[i])
        mesh.face(b[i], b[j], c[j], c[i])
        mesh.face(c[i], c[j], tip_id)
    mesh.face(*reversed(a))

    # Raised mineral inclusions keep their own color and closed topology.
    # Their inset barycentric points never reach the neighboring facet.
    for i, material, fraction in [(4, "crystal_dark", .61), (5, "crystal_light", .78),
                                  (6, "crystal_light", .59), (0, "crystal_dark", .60)]:
        j = (i + 1) % 7
        ends = (lower[i], lower[j], upper[j])
        mid = mul(add(add(*ends[:2]), ends[2]), 1 / 3)
        normal = unit(cross(sub(ends[1], ends[0]), sub(ends[2], ends[0])))
        plaque = Mesh(material)
        edge = [plaque.vert(add(mix(mid, p, fraction), mul(normal, .005))) for p in ends]
        apex = plaque.vert(add(mid, mul(normal, .013)))
        plaque.face(*reversed(edge))
        for k in range(3):
            plaque.face(edge[k], edge[(k + 1) % 3], apex)

    def radial(angle, z, r):
        return x + r * cos(angle), y + r * sin(angle), z

    # Three forged articulated prongs cradle the floating silhouette; each
    # gets a broad bronze bevel and small square rivet at the primary bend.
    for i, a in enumerate((.15, 2.14, 4.12)):
        n = (cos(a), sin(a), 0)
        path = [radial(a, 5.980, .089), radial(a, 6.072, .183),
                radial(a, 6.170, .242), radial(a, 6.261 + (i % 2) * .060, .234),
                radial(a, 6.344 + (i % 2) * .058, .198)]
        ribbon("brass_dark", path, .067, .040, n)
        ribbon("brass", [add(p, mul(n, .022)) for p in path], .031, .010, n)
        tube("brass", [path[-2], path[-1], radial(a, 6.377 + (i % 2) * .058, .176)],
             [.031, .026, .010], sides=5)
        ellipsoid("brass", add(path[2], mul(n, .030)), (.030, .030, .030), sectors=8, rings=5)


def staff():
    def center(z):
        return (1.13 + .089 * z + .066 * sin(z * 1.11) + .024 * sin(2.1 * z),
                -.183 - .022 * z + .022 * sin(z * 2.25), z)

    def radius(z):
        return .056 + .025 * z / 6 + .021 * sin(z * 2.61) ** 2 + .012 * sin(z * 6.31) ** 2

    def bark(z, a, offset=0):
        c = center(z)
        r = radius(z) * (1 + .13 * sin(a * 5 - z * 3.7) + .080 * cos(a * 3 + z * 4.4))
        r += offset
        return c[0] + r * cos(a), c[1] + r * sin(a), z

    loft("wood_dark", [[bark(z, TAU * i / 16) for i in range(16)]
                       for z in (.08 + 5.93 * i / 111 for i in range(112))])
    for j in range(7):
        points = []
        for i in range(82):
            z = .155 + .317 * (j % 5) + (4.43 + .27 * (j % 4)) * i / 81
            a = TAU * j / 7 + z * (1.57 + .064 * j) + .29 * sin(z * 3.3 + j)
            points.append(bark(z, a, .000))
        tube("wood_grain" if j % 3 != 1 else "wood_dark", points,
             [(.004 + .009 * sin(i * .19 + j) ** 2) * (.35 + .65 * sin(pi * i / 81))
              for i in range(82)], sides=6)
    for z, width, r, material in [
        (.099, .113, .095, "brass_dark"), (.167, .021, .099, "brass"),
        (5.840, .056, .109, "brass_dark"), (5.929, .128, .116, "brass_dark"),
        (5.989, .038, .127, "brass"),
    ]:
        x, y, _ = center(z)
        band(material, x, y, z, r, r, width)
    grip = []
    for i in range(67):
        a = 5 * TAU * i / 66
        z = 4.485 + .345 * i / 66
        grip.append([bark(z + dz, a, offset) for dz, offset
                     in ((-.029, .012), (.029, .012), (.029, -.010), (-.029, -.010))])
    loft("leather_dark", [row[::-1] for row in grip])
    crystal()


def build():
    lower_body()
    hands()
    belts()
    staff()
