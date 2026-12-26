#!/usr/bin/env python3
"""Build or check the Arcana chat QA queue against a local Bevy checkout."""

import argparse
import json
import subprocess
import sys
from collections import Counter
from pathlib import Path


HERE = Path(__file__).resolve().parent


def inventory(root):
    # Cargo also resolves auto-discovered examples in nested workspace packages.
    root = root.resolve()
    cargo = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version=1", "--no-deps", "--offline", "--locked"],
        cwd=root,
    ))
    targets = {}
    sources = {}
    for package in cargo["packages"]:
        manifest = Path(package["manifest_path"]).relative_to(root)
        nested = manifest.parts[0] == "examples"
        if not nested and manifest != Path("Cargo.toml"):
            continue
        for target in package["targets"]:
            source = Path(target["src_path"]).relative_to(root)
            kind = target["kind"][0]
            if source.parts[0] != "examples" or kind not in ("example", "bin", "lib"):
                continue
            if not (root / source).is_file():
                raise ValueError(f"missing source: {source}")
            name = target["name"]
            info = (package["metadata"] or {}).get("example", {}).get(name, {})
            # Package examples and secondary binaries can reuse root IDs.
            if nested and (kind == "example" or name != package["name"]):
                name = f"{package['name']}:{name}"
            elif nested and kind == "bin" and any("lib" in t["kind"] for t in package["targets"]):
                name = f"{package['name']}:bin"
            category = source.parts[1].replace("_", " ").title()
            if len(source.parts) == 2:
                category = "App"
            row = {
                "id": name,
                "category": info.get("category", category),
                "reference": source.as_posix(),
                "required_features": target.get("required-features", []),
            }
            if nested:
                row["package_manifest"] = manifest.as_posix()
            if source in sources and sources[source] != name:
                raise ValueError(f"duplicate source: {source} ({sources[source]}, {name})")
            sources[source] = name
            if name in targets:
                # Two package libraries are also root examples of the same name.
                old = targets[name]
                if old["reference"] != row["reference"] or nested == ("package_manifest" in old):
                    raise ValueError(f"duplicate manifest ID: {name}")
                row = {**row, **old} if nested else {**old, **row}
            targets[name] = row
    return targets


def compare_ids(expected, actual, label):
    counts = Counter(actual)
    errors = []
    for issue, ids in (
        ("duplicate", {name for name, n in counts.items() if n > 1}),
        ("missing", set(expected) - counts.keys()),
        ("unexpected", counts.keys() - set(expected)),
    ):
        if ids:
            errors.append(f"{issue} {label} IDs: {', '.join(sorted(ids))}")
    if errors:
        raise ValueError("; ".join(errors))


def build_queue(root, cases_path=HERE / "cases.txt"):
    targets = inventory(root)
    cases = []
    for number, line in enumerate(cases_path.read_text(encoding="utf-8").splitlines(), 1):
        if not line or line.startswith("#"):
            continue
        fields = line.split(maxsplit=2)
        if len(fields) != 3:
            raise ValueError(f"invalid case at {cases_path}:{number}: {line}")
        name, tags, expected = fields
        mode, *requires = tags.split(",")
        if (mode not in ("visual", "runtime") or "" in requires
                or len(set(requires)) != len(requires) or not expected.rstrip(".")):
            raise ValueError(f"invalid case at {cases_path}:{number}: {line}")
        if not expected.endswith("."):
            raise ValueError(f"expected a final period at {cases_path}:{number}: {line}")
        cases.append((name, mode, requires, expected))
    compare_ids(targets, [case[0] for case in cases], "case")

    rows = []
    for name, mode, requires, expected in cases:
        request = "a scene" if mode == "visual" else "a runnable test with observable output"
        rows.append({
            **targets[name],
            "mode": mode,
            "requires": requires,
            "prompt": f"Build {request} in Arcana demonstrating Bevy's {name} behavior. {expected}",
            "expected": expected,
            "status": "unverified",
        })
    return rows


def check_queue(path, expected):
    rows = []
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        try:
            row = json.loads(line)
        except json.JSONDecodeError as error:
            raise ValueError(f"{path}:{number}: {error}") from error
        if not isinstance(row, dict) or not isinstance(row.get("id"), str):
            raise ValueError(f"expected a JSON object with string id at {path}:{number}")
        rows.append(row)
    compare_ids([row["id"] for row in expected], [row["id"] for row in rows], "queue")
    by_id = {row["id"]: row for row in rows}
    for row in expected:
        if by_id[row["id"]] != row:
            raise ValueError(f"stale queue case: {row['id']}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bevy", type=Path, default=Path.home() / "workspace/bevy")
    parser.add_argument("--queue", type=Path, default=HERE / "queue.jsonl")
    parser.add_argument("--generate", action="store_true", help="replace the queue before checking it")
    args = parser.parse_args()
    rows = build_queue(args.bevy)
    if args.generate:
        args.queue.write_text(
            "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows),
            encoding="utf-8",
        )
    check_queue(args.queue, rows)
    counts = Counter(row["mode"] for row in rows)
    print(f"{len(rows)} unverified cases: {counts['visual']} visual, {counts['runtime']} runtime")


if __name__ == "__main__":
    try:
        main()
    except (OSError, KeyError, TypeError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(f"Bevy queue error: {error}")
