"""Drift checks with a tiny Cargo metadata fixture; no Bevy checkout required."""

import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import check


class QueueTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory(dir=check.HERE)
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.cases = self.root / "cases.txt"
        self.queue = self.root / "queue.jsonl"
        self.cases.write_text("demo visual,hdr Toggle bloom.\ndemo:main runtime Print a count.\n")
        source = self.root / "examples/demo/src/lib.rs"
        source.parent.mkdir(parents=True)
        source.touch()
        source.with_name("main.rs").touch()
        self.example = {
            "name": "demo", "kind": ["example"], "src_path": str(source),
            "required-features": ["bloom"],
        }
        self.packages = [
            {
                "name": "bevy", "manifest_path": str(self.root / "Cargo.toml"),
                "targets": [self.example],
                "metadata": {"example": {"demo": {"category": "Post Processing"}}},
            },
            {
                "name": "demo", "manifest_path": str(source.parents[1] / "Cargo.toml"),
                "metadata": None,
                "targets": [
                    {"name": "demo", "kind": ["lib"], "src_path": str(source)},
                    {"name": "main", "kind": ["bin"], "src_path": str(source.with_name("main.rs"))},
                ],
            },
        ]

    def build(self):
        metadata = json.dumps({"packages": self.packages})
        with patch.object(check.subprocess, "check_output", return_value=metadata):
            return check.build_queue(self.root, self.cases)

    def write_queue(self, rows):
        self.queue.write_text("".join(json.dumps(row) + "\n" for row in rows))

    def test_shared_library_and_separate_binary(self):
        rows = self.build()
        self.packages.reverse()
        self.assertEqual(rows, self.build())
        self.assertEqual([row["id"] for row in rows], ["demo", "demo:main"])
        self.assertEqual(rows[0]["category"], "Post Processing")
        self.assertEqual(rows[0]["required_features"], ["bloom"])
        self.assertEqual(rows[0]["package_manifest"], "examples/demo/Cargo.toml")
        self.assertEqual(rows[0]["requires"], ["hdr"])
        self.assertEqual(rows[1]["reference"], "examples/demo/src/main.rs")
        self.assertTrue(all(row["status"] == "unverified" for row in rows))
        self.write_queue(rows)
        check.check_queue(self.queue, rows)

    def test_missing_source(self):
        self.example["src_path"] = str(self.root / "examples/gone.rs")
        with self.assertRaisesRegex(ValueError, "missing source"):
            self.build()

    def test_conflicting_manifest_ids_and_sources(self):
        target = self.packages[1]["targets"][0]
        target["name"] = "alias"
        with self.assertRaisesRegex(ValueError, "duplicate source"):
            self.build()
        target["name"] = "demo"
        target["src_path"] = self.packages[1]["targets"][1]["src_path"]
        with self.assertRaisesRegex(ValueError, "duplicate manifest ID"):
            self.build()

    def test_case_drift(self):
        self.cases.write_text("demo visual Draw.\ndemo visual Draw twice.\nextra runtime Exit.\n")
        with self.assertRaisesRegex(
            ValueError, "duplicate case IDs: demo; missing case IDs: demo:main; unexpected case IDs: extra"
        ):
            self.build()
        for case in ("demo", "demo other Draw.", "demo visual, Draw.",
                     "demo visual,hdr,hdr Draw.", "demo visual .", "demo visual Draw"):
            with self.subTest(case=case), self.assertRaisesRegex(ValueError, "cases.txt:1"):
                self.cases.write_text(case)
                self.build()

    def test_queue_id_drift(self):
        rows = self.build()
        self.write_queue([rows[0], rows[0], {"id": "extra"}])
        with self.assertRaisesRegex(
            ValueError, "duplicate queue IDs: demo; missing queue IDs: demo:main; unexpected queue IDs: extra"
        ):
            check.check_queue(self.queue, rows)

    def test_stale_queue(self):
        rows = self.build()
        for field, value in (("status", "passed"), ("prompt", "Different"), ("expected", "Different."),
                             ("reference", "examples/old.rs"), ("requires", [])):
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "stale queue case: demo"):
                self.write_queue([{**rows[0], field: value}, rows[1]])
                check.check_queue(self.queue, rows)
        self.write_queue(rows)
        self.example["required-features"] = ["new_feature"]
        with self.assertRaisesRegex(ValueError, "stale queue case: demo"):
            check.check_queue(self.queue, self.build())

    def test_malformed_queue(self):
        rows = self.build()
        for line in ("{", "[]", "{}", '{"id": 1}'):
            with self.subTest(line=line), self.assertRaisesRegex(ValueError, "queue.jsonl:1"):
                self.queue.write_text(line)
                check.check_queue(self.queue, rows)


if __name__ == "__main__":
    unittest.main()
