"""Small, independent Direct3D-V3-style bakes; no model weights required."""
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib

if __package__:
    from . import inspect_albedo
else:
    import inspect_albedo


def atlas(colors):
    """Six mapped texels in an 8x8 PNG with deliberately different gutters."""
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag+data))

    rows = [bytearray(b"\0" + b"\xff\xff\xff"*8) for _ in range(8)]
    for (x, y), color in zip([(1, 1), (2, 1), (3, 1), (1, 2), (2, 2), (1, 3)], colors):
        rows[y][1+3*x:4+3*x] = bytes(color)
    # V3 extends the hypotenuse for bilinear samples straddling the edge.
    for x, y in [(3, 2), (2, 3)]:
        rows[y][1+3*x:4+3*x] = rows[y-1][1+3*x:4+3*x]
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 8, 8, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(b"".join(rows))) + chunk(b"IEND", b""))


def bake(path, pages, transform=False, span=2):
    binary = bytearray()
    views, accessors, parts, images, textures, materials = [], [], [], [], [], []
    for i, (triangle, colors) in enumerate(pages):
        base = len(accessors)
        for offset, kind in [(0, "VEC3"), (12, "VEC3"), (24, "VEC2")]:
            accessors.append(dict(bufferView=len(views), byteOffset=offset,
                                  componentType=5126, type=kind, count=3))
        views.append(dict(buffer=0, byteOffset=len(binary), byteStride=32, byteLength=96))
        for xyz, (x, y) in zip(triangle, [(1, 1), (1+span, 1), (1, 3)]):
            binary.extend(struct.pack("<8f", *xyz, 0, -1, 0, (x+.5)/8, (y+.5)/8))
        parts.append(dict(attributes=dict(POSITION=base, NORMAL=base+1, TEXCOORD_0=base+2),
                          material=i))
        png = atlas(colors)
        images.append(dict(bufferView=len(views), mimeType="image/png"))
        views.append(dict(buffer=0, byteOffset=len(binary), byteLength=len(png)))
        binary.extend(png)
        binary.extend(b"\0" * (-len(binary) % 4))
        textures.insert(0, dict(sampler=0, source=i))
        materials.append(dict(pbrMetallicRoughness=dict(
            baseColorTexture=dict(index=len(pages)-1-i))))
    doc = dict(asset=dict(version="2.0"), scene=0, scenes=[dict(nodes=[0])], nodes=[dict(mesh=0)],
               meshes=[dict(primitives=parts)], buffers=[dict(byteLength=len(binary))],
               bufferViews=views, accessors=accessors, images=images, textures=textures,
               samplers=[dict(magFilter=9729, minFilter=9729, wrapS=33071, wrapT=33071)],
               materials=materials)
    if transform:
        doc["nodes"][0]["translation"] = [1, 2, 3]
    text = json.dumps(doc).encode()
    text += b" " * (-len(text) % 4)
    path.write_bytes(struct.pack("<4sIII4s", b"glTF", 2, 28+len(text)+len(binary), len(text), b"JSON")
                     + text + struct.pack("<I4s", len(binary), b"BIN\0") + binary)


FRONT = [(-1, -1, 1), (1, -1, 1), (-1, -1, -1)]
BACK = [(-1, 1, 1), (1, 1, 1), (-1, 1, -1)]
RIGHT = [(1, -1, 1), (1, 1, 1), (1, -1, -1)]


class AlbedoTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.model = Path(tmp.name) / "test.glb"
        self.preview = Path(tmp.name) / "test.png"

    def test_cli_depth_uv_and_multiple_pages(self):
        red, green, blue = (255, 0, 0), (0, 255, 0), (0, 0, 255)
        bake(self.model, [(FRONT, [red, red, green, blue, green, blue]),
                          (BACK, [(0, 0, 0)]*6), (RIGHT, [(42, 43, 44)]*6)])
        output = subprocess.check_output([sys.executable, "-B", inspect_albedo.__file__,
                                          self.model, "--preview", self.preview, "--size", "21"])
        report = json.loads(output)
        self.assertEqual(report["textures"][0]["mapped"]["mean_rgb"], [85]*3)
        self.assertEqual(report["textures"][1]["mapped"]["stddev_rgb"], [0]*3)
        self.assertEqual(report["textures"][2]["coverage"], 6/64)
        self.assertEqual(report["views"]["front"]["pixels"], 190)
        self.assertEqual(report["views"]["front"]["range_rgb"], [255]*3)
        self.assertEqual(report["views"]["right"]["mean_rgb"], [42, 43, 44])
        img = subprocess.check_output(["ffmpeg", "-v", "error", "-i", self.preview,
                                       "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        self.assertEqual(len(img), 42*21*3)

        def pixel(x, y):
            offset = (y*42+x)*3
            return tuple(img[offset:offset+3])

        self.assertEqual(pixel(1, 1), red)
        self.assertEqual(pixel(19, 1), green)
        self.assertEqual(pixel(1, 19), blue)
        self.assertEqual(pixel(10, 10), green)
        self.assertEqual(pixel(23, 5), (42, 43, 44))

    def test_linear_light_bilinear(self):
        rgb = bytes([0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255])
        self.assertEqual(inspect_albedo.sample(rgb, 2, .5, .5), bytes([137]*3))

    def test_y_up_and_no_overwrite(self):
        bake(self.model, [([(-1, 1, 0), (1, 1, 0), (-1, -1, 0)], [(0, 0, 0)]*6)])
        report = inspect_albedo.inspect(self.model, size=21, up="y")
        self.assertEqual(report["views"]["front"]["pixels"], 190)
        self.assertEqual(report["views"]["right"]["pixels"], 0)
        self.preview.write_bytes(b"keep")
        with self.assertRaises(FileExistsError):
            inspect_albedo.inspect(self.model, self.preview, 21)
        self.assertEqual(self.preview.read_bytes(), b"keep")

    def test_invalid_geometry(self):
        pages = [(FRONT, [(0, 0, 0)]*6)]
        bake(self.model, pages, transform=True)
        with self.assertRaisesRegex(ValueError, "untransformed"):
            inspect_albedo.inspect(self.model, size=21)
        bake(self.model, pages, span=10)
        with self.assertRaisesRegex(ValueError, "UV triangle"):
            inspect_albedo.inspect(self.model, size=21)


if __name__ == "__main__":
    unittest.main()
