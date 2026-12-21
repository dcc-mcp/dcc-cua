"""Verify a named object by independently reopening a saved Blender fixture."""

import argparse
import json
from pathlib import Path
import sys

import bpy


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("blend", type=Path)
    parser.add_argument("--object", required=True)
    parser.add_argument("--type", required=True)
    args = parser.parse_args(sys.argv[sys.argv.index("--") + 1:])
    path = args.blend.resolve()
    if path.suffix.lower() != ".blend" or not path.is_file():
        raise RuntimeError("Expected an existing .blend artifact")

    bpy.ops.wm.open_mainfile(filepath=str(path), load_ui=False, use_scripts=False)
    scene = bpy.context.scene
    obj = scene.objects.get(args.object)
    actual = obj.type if obj is not None else None
    passed = actual == args.type
    print(json.dumps({
        "passed": passed,
        "reason": "matched" if passed else ("missing_object" if actual is None else "wrong_object_type"),
        "expected_type": args.type,
        "observed_type": actual,
        "object_count": len(scene.objects),
    }), flush=True)
    if not passed:
        raise RuntimeError("Reopened Blender scene did not satisfy the expected object contract")


if __name__ == "__main__":
    main()
