"""Regression checks for the Linux benchmark wrapper; no model weights required."""
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
import wave

import measure
from inspect_parts import components


class MeasureTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def test_residency_deduplicates_by_card_and_client(self):
        self.assertIsNone(measure.resident_kib(self.root))
        for i, (card, client, memory) in enumerate([
            ("card0", 1, "32 KiB"), ("card0", 1, "32 KiB"),
            ("card1", 1, "2 MiB"), ("card1", 2, "2048 bytes"),
        ]):
            (self.root / str(i)).write_text(
                f"drm-pdev: {card}\ndrm-client-id: {client}\ndrm-resident-vram: {memory}\n")
        self.assertEqual(measure.resident_kib(self.root), 2082)

    def test_waveform_and_envelope(self):
        path = self.root / "audio.wav"
        with wave.open(str(path), "wb") as output:
            output.setparams((1, 2, 16000, 0, "NONE", ""))
            output.writeframes(struct.pack("<960h", *range(960)))
        result = measure.sound(path, path)
        self.assertEqual(result["peak"], 959)
        self.assertEqual(result["clipped"], 0)
        self.assertAlmostEqual(result["waveform_correlation"], 1.)
        self.assertAlmostEqual(result["rms_20ms_correlation"], 1.)
        path.write_bytes(path.read_bytes()[:-2])
        with self.assertRaisesRegex(ValueError, "truncated"):
            measure.sound(path, None)

    def test_bad_triangle_or_vertex(self):
        path = self.root / "check.glb"
        part = {"attributes": {"POSITION": 0}}
        doc = {"meshes": [{"primitives": [part]}],
               "bufferViews": [{"buffer": 0, "byteLength": 40}],
               "accessors": [{"bufferView": 0, "componentType": 5126,
                              "type": "VEC3", "count": 3},
                             {"bufferView": 0, "componentType": 5121, "byteOffset": 36,
                              "type": "SCALAR", "count": 3}]}

        def check(x=1., last=2):
            data = json.dumps(doc).encode()
            data += b" " * (-len(data) % 4)
            binary = struct.pack("<9f3Bx", 0., 0., 0., x, 0., 0., 0., 1., 0., 0, 1, last)
            path.write_bytes(struct.pack("<4sIII4s", b"glTF", 2, 28 + len(data) + len(binary),
                                         len(data), b"JSON") + data +
                             struct.pack("<I4s", len(binary), b"BIN\0") + binary)
            return measure.geometry(path)["primitives"][0]["triangles"]

        self.assertEqual(check(), 1)
        part["indices"] = 1
        self.assertEqual(check(), 1)
        with self.assertRaisesRegex(ValueError, "nonfinite"):
            check(x=float("nan"))
        with self.assertRaisesRegex(ValueError, "out-of-bounds"):
            check(last=3)
        doc["bufferViews"][0]["byteLength"] = 36
        with self.assertRaisesRegex(ValueError, "byte range"):
            check()

    def test_part_islands_and_degenerate_faces(self):
        points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0),
                  (0, 0, 0), (0, 0, 2), (1, 0, 2), (1, 1, 2)]
        result = components(points, [0, 1, 2, 4, 2, 3, 5, 6, 7, 0, 0, 5])
        self.assertEqual(result["components"], 2)
        self.assertEqual(result["degenerate"], 1)
        self.assertEqual(result["largest_triangles"], 2)
        self.assertAlmostEqual(result["largest_fraction"], 2 / 3)
        self.assertAlmostEqual(result["area"], 1.5)
        with self.assertRaisesRegex(ValueError, "nondegenerate"):
            components(points, [0, 1, 4])

    def test_wrapper_reports_process_and_output_failures(self):
        output = self.root / "result.wav"
        base = [sys.executable, measure.__file__, "--output", str(output), "--seconds", "1",
                sys.executable, "-c"]
        for source, status in [("import time; time.sleep(10)", 124),
                               ("raise SystemExit(7)", 1), ("pass", 1)]:
            result = subprocess.run([*base, source], capture_output=True, text=True)
            self.assertEqual(result.returncode, status)
            report = json.loads(result.stdout)
            self.assertEqual(report["timed_out"], status == 124)
            self.assertEqual("output_error" in report, source == "pass")
            self.assertIsNone(report["drm_resident_vram_peak_kib"])
            self.assertGreater(report["host_peak_kib"], 0)
        output.write_bytes(b"untouched")
        self.assertEqual(subprocess.run([*base, "pass"], capture_output=True).returncode, 2)
        self.assertEqual(output.read_bytes(), b"untouched")


if __name__ == "__main__":
    unittest.main()
