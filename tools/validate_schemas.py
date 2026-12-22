"""CORE-01: every schema passes check_schema, and every artifact in the given paths validates.

Artifacts are matched to schemas by their "schema" field ("mpe.beats/1" -> beats.schema.json).
Usage: python3 -I tools/validate_schemas.py [artifact.json | dir ...]
Needs: pip install jsonschema (>= 4.18, for `referencing`).
"""
import glob
import json
import os
import sys

from jsonschema import Draft202012Validator
from referencing import Registry, Resource

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCHEMA_DIR = os.path.join(ROOT, "spec", "schemas")

# "schema" field value prefix -> schema file
KIND = {
    "mpe.beats": "beats", "mpe.structure": "structure", "mpe.physics": "physics-profile",
    "mpe.physics-spec": "physics-spec", "mpe.level": "level", "mpe.verify": "verify-report",
    "mpe.override": "override", "mpe.fingerprint": "fingerprint", "mpe.match": "match",
    "mpe.alignment": "alignment", "mpe.audio-meta": "audio-meta", "mpe.calibration": "calibration",
    "mpe.replay": "replay", "mpe.score": "score-report", "mpe.level-share": "level-share",
    "mpe.tileset": "tileset-manifest", "mpe.tile-rules": "tile-rules", "mpe.gen-params": "gen-params",
    "mpe.version-features": "version-features",
}


def load_schemas():
    schemas = {}
    resources = []
    for path in sorted(glob.glob(os.path.join(SCHEMA_DIR, "*.schema.json"))):
        with open(path) as f:
            s = json.load(f)
        Draft202012Validator.check_schema(s)
        name = os.path.basename(path)[: -len(".schema.json")]
        schemas[name] = s
        resources.append((s["$id"], Resource.from_contents(s)))
    return schemas, Registry().with_resources(resources)


def schema_kinds(schemas):
    """Map each schema's `schema` const (if any) to its file name, then fall back to KIND."""
    m = {}
    for name, s in schemas.items():
        const = s.get("properties", {}).get("schema", {}).get("const")
        if const:
            m[const.rsplit("/", 1)[0]] = name
    for k, v in KIND.items():
        m.setdefault(k, v)
    return m


def main(paths):
    schemas, registry = load_schemas()
    kinds = schema_kinds(schemas)
    print("schemas: %d pass check_schema" % len(schemas))
    files = []
    for p in paths:
        if os.path.isdir(p):
            files += sorted(glob.glob(os.path.join(p, "**", "*.json"), recursive=True))
        else:
            files.append(p)
    bad = 0
    checked = 0
    for path in files:
        with open(path) as f:
            obj = json.load(f)
        if not isinstance(obj, dict) or "schema" not in obj or not str(obj["schema"]).startswith("mpe."):
            continue
        kind = str(obj["schema"]).rsplit("/", 1)[0]
        name = kinds.get(kind)
        if name is None:
            print("FAIL %s: no schema for %r" % (path, obj["schema"]))
            bad += 1
            continue
        v = Draft202012Validator(schemas[name], registry=registry)
        errs = sorted(v.iter_errors(obj), key=lambda e: list(e.absolute_path))
        checked += 1
        if errs:
            bad += 1
            for e in errs[:10]:
                print("FAIL %s: %s at /%s" % (path, e.message, "/".join(map(str, e.absolute_path))))
    print("artifacts: %d checked, %d invalid" % (checked, bad))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
