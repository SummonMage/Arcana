#!/usr/bin/env python3
"""Run the actual Studio command and dedicated Rust tests. Emit JSONL to stdout."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def run(*args, harness=()):
    cmd = ["cargo", "test", "--locked", "--offline", *args,
           "--", "--test-threads=1", *harness]
    result = subprocess.run(cmd, cwd=ROOT, stdout=subprocess.PIPE,
                            text=True, stderr=subprocess.STDOUT)
    if result.returncode or "test result: ok." not in result.stdout:
        sys.stderr.write(result.stdout)
        raise SystemExit(result.returncode or 1)
    return result.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--include-ignored", action="store_true",
                        help="also run opt-in example tests (e.g. private display)")
    parser.add_argument("--require-all", action="store_true",
                        help="fail if any catalogue prompt lacks a local starter")
    parser.add_argument("--upstream-showcase", action="store_true",
                        help="also exercise local Bevy showcase systems, requiring BEVY_ROOT or ../bevy")
    parser.add_argument("--upstream-libraries", action="store_true",
                        help="check no_std delivery, static reflection and fuzzy ranking upstream")
    args = parser.parse_args()
    rows = [json.loads(line) for line in (HERE / "queue.jsonl").read_text().splitlines()]
    ids = {row["id"] for row in rows}
    if len(ids) != len(rows) or len(ids) != 460:
        raise SystemExit("Expected 460 distinct example IDs")
    studio = ["-p", "arcana-studio", "--bin", "arcana-studio"]
    chat = run(*studio, "example_starters_submit_catalogue_through_chat",
               harness=("--nocapture",))
    reports = re.findall(r"example-chat (applied|unsupported) (\S+)$", chat, re.M)
    if len(reports) != len(ids) or {i for _, i in reports} != ids:
        raise SystemExit("Incomplete or duplicate Studio chat evidence")
    starters = {i for status, i in reports if status == "applied"}
    nav = run(*studio, "viewport_navigation::examples::")
    cameras = set(re.findall(r"^test windowed::viewport_navigation::examples::(\w+) "
                             r"\.\.\. ok$", nav, re.M)) & ids
    if not cameras:
        raise SystemExit("No Studio navigation tests ran")
    suites = sorted((ROOT / "crates/runtime/tests").glob("example_*.rs"))
    tests = [arg for path in suites for arg in ("--test", path.stem)]
    runtime = run("-p", "arcana-runtime", "--features", "sky", *tests,
                  harness=("--include-ignored",) if args.include_ignored else ())
    passed = set(re.findall(r"^test (?:\w+::)*(\w+)(?: - should panic)? \.\.\. ok$", runtime, re.M))
    # Only exact IDs, with a single leading underscore for Rust's numeric identifiers.
    behavior = {i for i in ids if i in passed or (i[0].isdigit() and "_" + i in passed)}
    # Multi-target examples use package:bin in the catalogue, package::bin in Rust.
    targets = re.findall(r"^test (\w+)::(\w+) \.\.\. ok$", runtime, re.M)
    behavior.update({f"{package}:{target}" for package, target in targets} & ids)
    if not suites or not behavior:
        raise SystemExit("No dedicated runtime tests ran")
    showcase = set()
    optional_ui = set()
    if args.upstream_showcase:
        checks = subprocess.run(["bash", str(HERE / "compare-showcase.sh")], cwd=ROOT,
                                text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        showcase = set(re.findall(r"^test \w+::(\w+) \.\.\. ok$", checks.stdout, re.M))
        games = {row["id"] for row in rows if row["category"] == "Games"}
        if "test ghost_nodes::layout_and_focus ... ok" in checks.stdout:
            optional_ui.add("ghost_nodes")
            showcase.discard("layout_and_focus")
        if checks.returncode or not games or showcase != games or not optional_ui:
            sys.stderr.write(checks.stdout)
            raise SystemExit("Expected all upstream game tests and the ghost layout test")
    libraries = set()
    if args.upstream_libraries:
        result = subprocess.run(["bash", HERE / "compare-libraries.sh"], cwd=ROOT,
                                stdout=subprocess.PIPE, text=True, check=True)
        libraries = set(re.findall(r"^library-check ok ([\w:]+)$", result.stdout, re.M))
        if libraries != {"no_std_library", "auto_register_static", "auto_register_static:main",
                         "fuzzy_search"} or not libraries <= ids:
            raise SystemExit("upstream library verification incomplete")
    for row in rows:
        i = row["id"]
        print(json.dumps(dict(id=i, category=row["category"],
                              local_chat_apply_undo=i in starters,
                              runtime_test=i in behavior, navigation_test=i in cameras,
                              upstream_showcase_test=i in showcase,
                              optional_ui_test=i in optional_ui,
                              upstream_library_test=i in libraries)))
    distinct = starters | behavior | cameras | showcase | libraries | optional_ui
    print(f"Studio local chat: {len(starters)} applied, {len(ids - starters)} unsupported; "
          f"runtime {len(behavior)}, navigation {len(cameras)}, upstream showcase {len(showcase)}, "
          f"upstream libraries {len(libraries)}, optional UI {len(optional_ui)}; "
          f"distinct {len(distinct)}, remaining {len(ids - distinct)}", file=sys.stderr)
    if args.require_all and ids - starters:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
