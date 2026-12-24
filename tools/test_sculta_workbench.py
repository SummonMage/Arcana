"""Real-CLI integration tests. Run with Sculta 0.4.7 on PATH."""

import json
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
TOOL = ROOT / "tools/sculta_workbench.py"


class Workbench(unittest.TestCase):
    def setUp(self):
        if shutil.which("sculta") is None:
            self.fail("Sculta not found; run from the Arcana nix-shell")
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.source = self.root / "edit"
        self.source.mkdir()
        self.output = self.root / "review"

    def bake(self, name, *options):
        return subprocess.run(
            [sys.executable, str(TOOL), str(self.source), str(self.output),
             name, "--size", "128", *options],
            capture_output=True, text=True, check=False,
        )

    def check_artifacts(self, name):
        result = self.output / name
        glb = (result / "model.glb").read_bytes()
        self.assertEqual(struct.unpack_from("<4sII", glb), (b"glTF", 2, len(glb)))
        for view in ("quad", "front", "right", "back", "iso"):
            self.assertEqual((result / f"{view}.png").read_bytes()[:8], b"\x89PNG\r\n\x1a\n")
        return glb, json.loads((result / "report.json").read_text())

    def test_native_revisions_are_immutable(self):
        scene = self.source / "model.sculta"
        scene.write_text("part = box(1,1,1)\n")
        first = self.bake("v01")
        self.assertEqual(first.returncode, 0, first.stderr)
        first_glb, _ = self.check_artifacts("v01")
        scene.write_text("part = box(1,2,1)\n")
        duplicate = self.bake("v01")
        self.assertNotEqual(duplicate.returncode, 0)
        self.assertIn("already exists", duplicate.stderr)
        second = self.bake("v02")
        self.assertEqual(second.returncode, 0, second.stderr)
        second_glb, _ = self.check_artifacts("v02")
        self.assertNotEqual(first_glb, second_glb)
        self.assertEqual(first_glb, (self.output / "v01/model.glb").read_bytes())
        self.assertEqual((self.output / "v01/source/model.sculta").read_text(),
                         "part = box(1,1,1)\n")

    def test_explicit_mesh_is_generated_and_baked(self):
        coat = ROOT / "examples/sculta/hooded-coat"
        for name in ("model.sculta", "generate.py"):
            shutil.copyfile(coat / name, self.source / name)
        run = self.bake("coat", "--generate", "--smooth", "40")
        self.assertEqual(run.returncode, 0, run.stderr)
        _, report = self.check_artifacts("coat")
        self.assertEqual(len(report["parts"]), 1)
        self.assertIn("WT=ok NM=0 B=0", report["text"])
        self.assertTrue((self.output / "coat/source/coat.obj").is_file())
        self.assertFalse((self.source / "coat.obj").exists())

    def test_external_import_cannot_publish_a_revision(self):
        scene = self.source / "model.sculta"
        mesh = self.root / "outside.obj"
        mesh.write_text("v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\n"
                        "f 1 3 2\nf 1 2 4\nf 2 3 4\nf 3 1 4\n")
        # Same valid solid first succeeds when it is inside the input workspace.
        shutil.copyfile(mesh, self.source / "inside.obj")
        scene.write_text('part = load("inside.obj")\n')
        inside = self.bake("inside")
        self.assertEqual(inside.returncode, 0, inside.stderr)
        scene.write_text(f'part = load({json.dumps(str(mesh))})\n')
        outside = self.bake("outside")
        self.assertNotEqual(outside.returncode, 0, outside.stdout)
        self.assertEqual([p.name for p in self.output.iterdir()], ["inside"])


if __name__ == "__main__":
    unittest.main()
