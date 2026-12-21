#!/usr/bin/env python3
"""Minimal draft-07 validation of the Arcana schemas against real Rust output.

Usage:
    cargo test -p arcana-package emit_schema_samples   # writes the samples
    python3 schemas/check.py                          # validates them

Implements only the draft-07 keywords the Arcana schemas use (type,
required, properties, definitions/$ref, items, additionalProperties,
pattern, enum, minimum, maximum, minLength); enough to check schema
fidelity without a full validator dependency.
"""

import json
import re
import sys
from pathlib import Path

SCHEMA_DIR = Path(__file__).parent
SAMPLE_DIR = (
    Path(sys.argv[1])
    if len(sys.argv) > 1
    else SCHEMA_DIR.parent / "target" / "arcana-schema-samples"
)

PAIRS = [
    ("arcana.project.schema.json", "project.json"),
    ("arcana.scene.schema.json", "scene.json"),
    ("arcana.asset-record.schema.json", "asset-record.json"),
    ("arcana.release.schema.json", "release.json"),
]

JSON_TYPES = {
    "object": dict,
    "array": list,
    "string": str,
    "null": type(None),
}


def type_matches(value, type_name):
    if type_name == "integer":
        return isinstance(value, int) and not isinstance(value, bool)
    if type_name == "number":
        return isinstance(value, (int, float)) and not isinstance(value, bool)
    if type_name == "boolean":
        return isinstance(value, bool)
    expected = JSON_TYPES[type_name]
    if expected is dict:
        return isinstance(value, dict)
    if expected is list:
        return isinstance(value, list)
    if expected is str:
        return isinstance(value, str)
    return value is None


def resolve(root, schema):
    if "$ref" in schema:
        ref = schema["$ref"]
        assert ref.startswith("#/"), ref
        node = root
        for part in ref[2:].split("/"):
            node = node[part]
        return node
    return schema


def validate(value, schema, root, path="$"):
    schema = resolve(root, schema)
    errors = []

    if "type" in schema:
        types = schema["type"] if isinstance(schema["type"], list) else [schema["type"]]
        if not any(type_matches(value, t) for t in types):
            errors.append(f"{path}: expected one of {types}, got {type(value).__name__}")
            return errors

    if "enum" in schema and value not in schema["enum"]:
        errors.append(f"{path}: {value!r} not in enum {schema['enum']}")

    if isinstance(value, str):
        if "minLength" in schema and len(value) < schema["minLength"]:
            errors.append(f"{path}: shorter than minLength {schema['minLength']}")
        if "pattern" in schema and not re.search(schema["pattern"], value):
            errors.append(f"{path}: {value!r} does not match pattern {schema['pattern']!r}")

    if isinstance(value, int) and not isinstance(value, bool):
        if "minimum" in schema and value < schema["minimum"]:
            errors.append(f"{path}: {value} < minimum {schema['minimum']}")
        if "maximum" in schema and value > schema["maximum"]:
            errors.append(f"{path}: {value} > maximum {schema['maximum']}")

    if isinstance(value, dict):
        for key in schema.get("required", []):
            if key not in value:
                errors.append(f"{path}: missing required property {key!r}")
        properties = schema.get("properties", {})
        for key, item in value.items():
            if key in properties:
                errors += validate(item, properties[key], root, f"{path}.{key}")
            elif schema.get("additionalProperties") is False:
                errors.append(f"{path}: unexpected property {key!r}")

    if isinstance(value, list) and "items" in schema:
        for index, item in enumerate(value):
            errors += validate(item, schema["items"], root, f"{path}[{index}]")

    return errors


def main():
    failures = 0
    for schema_name, sample_name in PAIRS:
        schema = json.loads((SCHEMA_DIR / schema_name).read_text())
        sample_path = SAMPLE_DIR / sample_name
        if not sample_path.is_file():
            print(f"SKIP {schema_name}: sample {sample_path} missing (run the emit test)")
            failures += 1
            continue
        sample = json.loads(sample_path.read_text())
        errors = validate(sample, schema, schema)
        if errors:
            failures += 1
            print(f"FAIL {schema_name} <- {sample_name}")
            for error in errors:
                print(f"  {error}")
        else:
            print(f"OK   {schema_name} <- {sample_name}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())