#!/usr/bin/env python3
"""Run one local generator binary, measure its process and inspect its output."""
import argparse
import array
import hashlib
import json
import math
import os
from pathlib import Path
import resource
import shutil
import signal
import statistics
import struct
import subprocess
import sys
import time
import wave


def resident_kib(fdinfo):
    """Deduplicate dup'd DRM descriptors. Unsupported counters are not zero."""
    clients = {}
    for fd in fdinfo.glob("*"):
        try:
            fields = {key: value.strip() for key, _, value in
                      (line.partition(":") for line in fd.read_text().splitlines())}
        except OSError:
            continue  # Descriptor closed during sampling.
        if "drm-client-id" not in fields or "drm-resident-vram" not in fields:
            continue
        size, unit = fields["drm-resident-vram"].split()
        if unit not in ("KiB", "MiB", "bytes"):
            continue
        scale = {"KiB": 1, "MiB": 1024, "bytes": 1 / 1024}[unit]
        key = (fields.get("drm-pdev"), fields["drm-client-id"])
        clients[key] = max(clients.get(key, 0), math.ceil(int(size) * scale))
    return sum(clients.values()) if clients else None


def run(cmd, seconds):
    start = time.monotonic()
    samples = 0
    peak = None
    timed_out = False
    with subprocess.Popen(cmd, start_new_session=True, stdout=sys.stderr) as child:
        try:
            while child.poll() is None:
                sample = resident_kib(Path(f"/proc/{child.pid}/fdinfo"))
                if sample is not None:
                    peak = max(peak or 0, sample)
                    samples += 1
                left = start + seconds - time.monotonic()
                if left <= 0:
                    timed_out = True
                    break
                try:
                    child.wait(timeout=min(0.25, left))
                except subprocess.TimeoutExpired:
                    pass
        finally:
            if child.poll() is None:
                os.killpg(child.pid, signal.SIGKILL)
                child.wait()
    # This is the first and only child so far. Exclude any later media decoder.
    return dict(elapsed_seconds=round(time.monotonic() - start, 3),
                exit_status=child.returncode, timed_out=timed_out,
                host_peak_kib=resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss,
                drm_samples=samples, drm_resident_vram_peak_kib=peak)


def pcm(path):
    with wave.open(str(path), "rb") as wav:
        if wav.getsampwidth() != 2 or wav.getnchannels() != 1:
            raise ValueError("expected mono PCM16")
        samples = array.array("h", wav.readframes(wav.getnframes()))
        if sys.byteorder != "little":
            samples.byteswap()
        if len(samples) != wav.getnframes() or not samples or min(samples) == max(samples):
            raise ValueError("empty, truncated or constant audio")
        return wav.getframerate(), samples


def sound(path, reference):
    rate, data = pcm(path)
    info = dict(sample_rate=rate, frames=len(data), peak=max(map(abs, data)),
                clipped=sum(x in (-32768, 32767) for x in data))
    if reference:
        other_rate, other = pcm(reference)
        if other_rate != rate or len(data) != len(other):
            raise ValueError("reference and output need matching rates and durations")

        def envelope(audio):
            size = rate // 50
            return [math.sqrt(statistics.fmean(x * x for x in audio[i:i+size]))
                    for i in range(0, len(audio) - size + 1, size)]

        info["waveform_correlation"] = statistics.correlation(data, other)
        info["rms_20ms_correlation"] = statistics.correlation(envelope(data), envelope(other))
    return info


def geometry(path, *, inspect_primitive=None):
    """Inspect the workers' embedded triangle GLBs, not general glTF."""
    with path.open("rb") as f:
        magic, version, total, size, kind = struct.unpack("<4sIII4s", f.read(20))
        if (magic, version, total, kind) != (b"glTF", 2, path.stat().st_size, b"JSON"):
            raise ValueError("invalid GLB container")
        doc = json.loads(f.read(size))
        length, kind = struct.unpack("<I4s", f.read(8))
        if kind != b"BIN\0" or length + f.tell() != total:
            raise ValueError("invalid GLB binary chunk")
        binary = memoryview(f.read(length))

    def values(index, typ, formats):
        a = doc["accessors"][index]
        view = doc["bufferViews"][a["bufferView"]]
        if (a["type"] != typ or "sparse" in a or view["buffer"] != 0
                or a["componentType"] not in formats or not a["count"]):
            raise ValueError(f"unsupported accessor {index}")
        item = struct.Struct("<" + formats[a["componentType"]])
        base, offset = view.get("byteOffset", 0), a.get("byteOffset", 0)
        stride = view.get("byteStride", item.size)
        end = offset + (a["count"] - 1) * stride + item.size
        if (min(base, offset) < 0 or stride < item.size or end > view["byteLength"]
                or base + view["byteLength"] > length):
            raise ValueError(f"invalid byte range for accessor {index}")
        for i in range(a["count"]):
            yield item.unpack_from(binary, base + offset + i * stride)

    primitives = []
    for mesh in doc["meshes"]:
        for part in mesh["primitives"]:
            if part.get("mode", 4) != 4:
                raise ValueError("expected triangle primitives")
            minimum, maximum = [math.inf] * 3, [-math.inf] * 3
            vertices = 0
            if inspect_primitive:
                positions, indices = [], []
            for point in values(part["attributes"]["POSITION"], "VEC3", {5126: "3f"}):
                if inspect_primitive:
                    positions.append(point)
                vertices += 1
                for i, x in enumerate(point):
                    if not math.isfinite(x):
                        raise ValueError("nonfinite vertex")
                    minimum[i], maximum[i] = min(minimum[i], x), max(maximum[i], x)
            count = vertices
            if "indices" in part:
                count = 0
                for index, in values(part["indices"], "SCALAR", {5121: "B", 5123: "H", 5125: "I"}):
                    if index >= vertices:
                        raise ValueError("out-of-bounds triangle index")
                    if inspect_primitive:
                        indices.append(index)
                    count += 1
            if not count or count % 3 or minimum == maximum:
                raise ValueError("empty or malformed geometry")
            primitives.append(dict(vertices=vertices, triangles=count // 3,
                                   minimum=minimum, maximum=maximum))
            if inspect_primitive:
                inspect_primitive(positions, indices or range(vertices))
    if not primitives:
        raise ValueError("no primitives")
    textures = []
    for image in doc.get("images", []):
        view = doc["bufferViews"][image["bufferView"]]
        offset = view.get("byteOffset", 0)
        end = offset + view["byteLength"]
        if view["buffer"] != 0 or offset < 0 or not offset < end <= length:
            raise ValueError("invalid texture range")
        rgb = subprocess.check_output(
            ["ffmpeg", "-v", "error", "-xerror", "-i", "pipe:0", "-frames:v", "1",
             "-pix_fmt", "rgb24", "-f", "rawvideo", "-"], input=binary[offset:end])
        if not rgb:
            raise ValueError("empty texture")
        channels = [rgb[i::3] for i in range(3)]
        textures.append(dict(pixels=len(rgb) // 3,
                             range_rgb=[max(c) - min(c) for c in channels],
                             mean_rgb=[round(sum(c) / len(c), 3) for c in channels]))
    return dict(primitives=primitives, meshes=len(doc["meshes"]), textures=textures)


def media(path):
    # Decode every frame, not just the header or the first packet.
    cmd = ["ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", str(path),
           "-map", "0:v:0", "-an", "-pix_fmt", "rgb24", "-f", "framemd5", "-"]
    output = subprocess.check_output(cmd, text=True)
    hashes = [line.rsplit(",", 1)[-1].strip() for line in output.splitlines()
              if line and not line.startswith("#")]
    if not hashes or (path.suffix.lower() == ".mp4" and len(set(hashes)) < 2):
        raise ValueError("no frames or static video")
    return dict(frames=len(hashes), distinct_frames=len(set(hashes)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--reference", type=Path, help="matching mono PCM16 WAV")
    parser.add_argument("worker", type=Path)
    parser.add_argument("arguments", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    dest = args.output.absolute()
    ext = dest.suffix.lower()
    if sys.platform != "linux" or args.seconds <= 0:
        parser.error("requires Linux and a positive timeout")
    if not args.worker.is_file() or not os.access(args.worker, os.X_OK):
        parser.error("supply an executable file path")
    if args.reference and (ext != ".wav" or not args.reference.is_file()):
        parser.error("supply an existing WAV reference for WAV output only")
    if ext != ".wav" and not shutil.which("ffmpeg"):
        parser.error("ffmpeg is required to validate media and embedded textures")
    if dest.exists() or dest.is_symlink() or not dest.parent.is_dir():
        parser.error("choose a new output file in an existing directory")
    if any(arg.split("=")[0] == "--output" for arg in args.arguments):
        parser.error("pass --output only to the measurement wrapper")
    report = run([str(args.worker.resolve()), *args.arguments, "--output", str(dest)], args.seconds)
    report["worker"] = args.worker.name
    report["profile"] = {k: os.environ.get(k) for k in
                         ("ARCANA_GENERATOR_Q4", "ARCANA_Q4_ROCM", "ARCANA_Q4_VULKAN")}
    if report["timed_out"] or report["exit_status"]:
        print(json.dumps(report))
        return 124 if report["timed_out"] else 1
    try:
        with dest.open("rb") as f:
            report["sha256"] = hashlib.file_digest(f, "sha256").hexdigest()
        if ext == ".wav":
            report["audio"] = sound(dest, args.reference)
        elif ext == ".glb":
            report["geometry"] = geometry(dest)
        else:
            report["media"] = media(dest)
    except (OSError, ValueError, KeyError, IndexError, TypeError, struct.error, wave.Error,
            EOFError, subprocess.CalledProcessError) as exc:
        report["output_error"] = str(exc)
    print(json.dumps(report, allow_nan=False))
    return int("output_error" in report)


if __name__ == "__main__":
    sys.exit(main())
