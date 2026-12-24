#!/usr/bin/env python3
"""Bake and review an editable Sculta workspace without Studio's draft limit."""

import argparse
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile


VIEWS = ("front", "right", "back", "iso")
SCULTA_VERSION = "0.4.7"


def run(command, cwd, timeout):
    result = subprocess.run(
        command, cwd=cwd, capture_output=True, text=True, timeout=timeout
    )
    if result.returncode:
        detail = "\n".join(s.strip() for s in (result.stdout, result.stderr) if s.strip())
        raise ValueError(f"{command[0]} exited {result.returncode}:\n{detail}")
    return result.stdout


def check_tree(root):
    # Do not archive links or follow special files when taking the source snapshot.
    for path in root.rglob("*"):
        if path.is_symlink() or not (path.is_file() or path.is_dir()):
            raise ValueError(f"workspace must contain only regular files and directories: {path}")


def build(args):
    source = args.source.resolve(strict=True)
    output = args.output.resolve()
    if not source.is_dir() or not (source / "model.sculta").is_file():
        raise ValueError("source must be a directory containing model.sculta")
    if output.is_relative_to(source) or source.is_relative_to(output / args.revision):
        raise ValueError("output revision and source directories must not overlap")
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]*", args.revision):
        raise ValueError("revision must be a simple name, such as coat-v02")
    if not 64 <= args.size <= 2048 or args.timeout <= 0:
        raise ValueError("size must be 64–2048 and timeout must be positive")
    dest = output / args.revision
    if dest.exists() or dest.is_symlink():
        raise ValueError(f"revision already exists: {dest}; use a new name")
    check_tree(source)
    executable = shutil.which(args.sculta)
    if executable is None:
        raise ValueError("Sculta not found; use nix-shell or pass --sculta /path/to/sculta")
    sculta = str(Path(executable).absolute())
    version = run([sculta, "--version"], source, args.timeout).strip()
    if version.split()[-1:] != [SCULTA_VERSION]:
        raise ValueError(f"expected Sculta {SCULTA_VERSION}, found {version!r}")

    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".sculta-", dir=output) as staging:
        revision = Path(staging) / "revision"
        snapshot = revision / "source"
        shutil.copytree(source, snapshot)
        if args.generate:
            generator = snapshot / "generate.py"
            if not generator.is_file():
                raise ValueError("--generate requires generate.py in the source directory")
            log = run([sys.executable, "-B", "generate.py"], snapshot, args.timeout)
            check_tree(snapshot)
            (revision / "generator.log").write_text(log, encoding="utf-8")

        options = ["--strict", "--scene", "--allow-import-dir", str(snapshot)]
        if args.smooth is not None:
            options.extend(["--smooth", str(args.smooth)])
        glb = revision / "model.glb"
        report = run(
            [sculta, "eval", *options, "--json", "--out", str(glb),
             "--render", str(revision / "quad.png"), "--size", str(args.size), "model.sculta"],
            snapshot, args.timeout,
        )
        observation = json.loads(report)
        if not observation.get("ok") or not observation.get("parts") or not glb.is_file():
            raise ValueError("Sculta did not export a nonempty scene")
        (revision / "report.json").write_text(
            json.dumps(observation, indent=2) + "\n", encoding="utf-8"
        )
        for view in VIEWS:
            run(
                [sculta, "render", *options, "--view", view, "--size", str(args.size),
                 "--out", str(revision / f"{view}.png"), "model.sculta"],
                snapshot, args.timeout,
            )
        for view in ("quad", *VIEWS):
            if not (revision / f"{view}.png").is_file():
                raise ValueError(f"Sculta did not render {view}.png")
        (revision / "build.json").write_text(
            json.dumps({"sculta": version, "generate": args.generate, "size": args.size,
                        "smooth": args.smooth, "note": args.note}, indent=2) + "\n", encoding="utf-8"
        )
        revision.rename(dest)
    return dest, observation


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="dedicated workspace containing model.sculta")
    parser.add_argument("output", type=Path, help="directory for versioned results (outside source)")
    parser.add_argument("revision", help="new revision name; existing revisions are kept")
    parser.add_argument("--sculta", default="sculta", help="path to Sculta 0.4.7")
    parser.add_argument("--generate", action="store_true",
                        help="run trusted generate.py as your user in the source snapshot")
    parser.add_argument("--size", type=int, default=640)
    parser.add_argument("--smooth", type=float, help="Sculta smoothing angle in degrees")
    parser.add_argument("--timeout", type=int, default=120, help="seconds per command")
    parser.add_argument("--note", default="", help="what changed or what to look for in this draft")
    try:
        dest, report = build(parser.parse_args())
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"sculta-workbench: {error}\n")
    print(report["text"])
    print(f"Saved {dest}")


if __name__ == "__main__":
    main()
