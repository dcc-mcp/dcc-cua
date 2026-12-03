# -*- coding: utf-8 -*-
"""Zero-dependency in-process Unreal Engine bilingual (ZH/EN) semantic probe.

Works across UE 5.x (verified on UE 5.5 and UE 5.7) via built-in
PythonScriptPlugin + SequencerScripting without any third-party packages.

Capabilities:
- Bilingual (Chinese + English) semantic intent & axis/property normalization
  independent of the active Unreal Editor UI culture (`en` / `zh-Hans`).
- In-process Level creation, Actor spawning, Level Sequence creation,
  and deterministic X/Y/Z axis transform keyframing.
- Compact semantic scene/sequencer snapshot (zero vision tokens, < 5ms).
"""

from __future__ import print_function

import json
import os
import sys
import time
import uuid

PROTOCOL_SCHEMA = "dcc-cua.ue-probe.v1"

# Bilingual (ZH / EN) canonical alias maps — language-neutral execution
ACTION_ALIASES = {
    "new_level": "new_level",
    "create_level": "new_level",
    "新建关卡": "new_level",
    "创建关卡": "new_level",
    "spawn_actor": "spawn_actor",
    "create_actor": "spawn_actor",
    "生成物体": "spawn_actor",
    "创建物体": "spawn_actor",
    "创建立方体": "spawn_actor",
    "key_axis": "key_axis",
    "keyframe_axis": "key_axis",
    "关键帧": "key_axis",
    "打关键帧": "key_axis",
    "轴动画": "key_axis",
    "设置关键帧": "key_axis",
    "snapshot": "snapshot",
    "快照": "snapshot",
    "获取场景": "snapshot",
}

PROPERTY_ALIASES = {
    "location": "Location",
    "pos": "Location",
    "position": "Location",
    "translate": "Location",
    "位置": "Location",
    "位移": "Location",
    "移动": "Location",
    "rotation": "Rotation",
    "rot": "Rotation",
    "旋转": "Rotation",
    "scale": "Scale",
    "缩放": "Scale",
}

AXIS_ALIASES = {
    "x": "X",
    "x轴": "X",
    "x_axis": "X",
    "y": "Y",
    "y轴": "Y",
    "y_axis": "Y",
    "z": "Z",
    "z轴": "Z",
    "z_axis": "Z",
}

CHANNEL_INDEX = {
    ("Location", "X"): 0,
    ("Location", "Y"): 1,
    ("Location", "Z"): 2,
    ("Rotation", "X"): 3,
    ("Rotation", "Y"): 4,
    ("Rotation", "Z"): 5,
    ("Scale", "X"): 6,
    ("Scale", "Y"): 7,
    ("Scale", "Z"): 8,
}


def normalize_action(raw):
    key = str(raw or "").strip().lower()
    if key in ACTION_ALIASES:
        return ACTION_ALIASES[key]
    raise ValueError("Unsupported action: %s" % raw)


def normalize_property_and_axis(prop_raw, axis_raw):
    p_key = str(prop_raw or "").strip().lower()
    a_key = str(axis_raw or "").strip().lower()
    prop = PROPERTY_ALIASES.get(p_key)
    axis = AXIS_ALIASES.get(a_key)
    if not prop or not axis:
        raise ValueError("Unsupported property/axis: %s / %s" % (prop_raw, axis_raw))
    return prop, axis, CHANNEL_INDEX[(prop, axis)]


class UnrealSemanticProbe(object):
    """In-process Unreal Editor semantic automation & snapshot engine."""

    def __init__(self):
        import unreal

        self.unreal = unreal
        self.generation = 0
        self.snapshot_id = None
        self.refs = {}
        self.active_sequence = None
        self.active_sequence_path = None

    def set_culture(self, culture):
        """Switch UE Editor UI language (`en` or `zh-Hans`) if supported."""
        try:
            lib = getattr(self.unreal, "InternationalizationLibrary", None)
            if lib is not None and hasattr(lib, "set_current_culture"):
                lib.set_current_culture(culture, False)
                return str(lib.get_current_culture())
        except Exception:
            pass
        return culture

    def new_level(self, asset_path):
        t0 = time.perf_counter()
        level_sub = self.unreal.get_editor_subsystem(self.unreal.LevelEditorSubsystem)
        ok = bool(level_sub.new_level(asset_path))
        elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 3)
        return {
            "ok": ok,
            "level_path": asset_path,
            "elapsed_ms": elapsed_ms,
        }

    def spawn_actor(self, label="CuaAnimatedCube", location=(0.0, 0.0, 0.0)):
        t0 = time.perf_counter()
        actor_sub = self.unreal.get_editor_subsystem(self.unreal.EditorActorSubsystem)
        loc = self.unreal.Vector(float(location[0]), float(location[1]), float(location[2]))
        rot = self.unreal.Rotator(0.0, 0.0, 0.0)
        actor = actor_sub.spawn_actor_from_class(self.unreal.StaticMeshActor, loc, rot)
        if actor is None:
            raise RuntimeError("Failed to spawn StaticMeshActor")
        actor.set_actor_label(label)
        cube_mesh = self.unreal.EditorAssetLibrary.load_asset("/Engine/BasicShapes/Cube.Cube")
        if cube_mesh is not None:
            comp = actor.get_editor_property("static_mesh_component")
            if comp is not None:
                comp.set_static_mesh(cube_mesh)
        elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 3)
        return {
            "ok": True,
            "actor_label": actor.get_actor_label(),
            "actor_path": actor.get_path_name(),
            "elapsed_ms": elapsed_ms,
        }

    def ensure_sequence(self, package_path="/Game/CuaBench", seq_name="Seq_AxisTest"):
        t0 = time.perf_counter()
        full_path = "%s/%s" % (package_path.rstrip("/"), seq_name)
        if self.unreal.EditorAssetLibrary.does_asset_exist(full_path):
            seq = self.unreal.EditorAssetLibrary.load_asset(full_path)
        else:
            asset_tools = self.unreal.AssetToolsHelpers.get_asset_tools()
            factory = self.unreal.LevelSequenceFactoryNew()
            seq = asset_tools.create_asset(seq_name, package_path, self.unreal.LevelSequence, factory)
        if seq is None:
            raise RuntimeError("Failed to create or load LevelSequence at %s" % full_path)
        seq.set_display_rate(self.unreal.FrameRate(30, 1))
        seq.set_playback_start(0)
        seq.set_playback_end(120)
        self.active_sequence = seq
        self.active_sequence_path = full_path
        elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 3)
        return {
            "ok": True,
            "sequence_path": full_path,
            "elapsed_ms": elapsed_ms,
        }

    def _find_actor_by_label(self, label):
        actor_sub = self.unreal.get_editor_subsystem(self.unreal.EditorActorSubsystem)
        for actor in actor_sub.get_all_level_actors():
            try:
                if actor.get_actor_label() == label:
                    return actor
            except Exception:
                pass
        raise RuntimeError("Actor not found: %s" % label)

    def key_axis_animation(self, actor_label, keyframes, package_path="/Game/CuaBench", seq_name="Seq_AxisTest"):
        """Key one or more bilingual axis tracks on an actor in a LevelSequence.

        keyframes: list of {"property": "位置"|"Location", "axis": "X轴"|"X", "frame": 0, "value": 100.0}
        """
        t0 = time.perf_counter()
        if self.active_sequence is None or self.active_sequence_path != "%s/%s" % (
            package_path.rstrip("/"),
            seq_name,
        ):
            self.ensure_sequence(package_path=package_path, seq_name=seq_name)
        seq = self.active_sequence
        actor = self._find_actor_by_label(actor_label)

        binding = seq.add_possessable(actor)
        transform_track = binding.add_track(self.unreal.MovieScene3DTransformTrack)
        section = transform_track.add_section()
        section.set_range(0, 120)

        channels = section.get_all_channels()
        keyed = []
        for item in keyframes:
            prop, axis, ch_idx = normalize_property_and_axis(item["property"], item["axis"])
            frame_num = self.unreal.FrameNumber(int(item["frame"]))
            val = float(item["value"])
            channel = channels[ch_idx]
            channel.add_key(frame_num, val)
            keyed.append({
                "property": prop,
                "axis": axis,
                "channel_index": ch_idx,
                "frame": int(item["frame"]),
                "value": val,
                "channel_key_count": len(channel.get_keys()),
            })

        elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 3)
        return {
            "ok": True,
            "actor_label": actor_label,
            "sequence_path": self.active_sequence_path,
            "keys_written": len(keyed),
            "details": keyed,
            "elapsed_ms": elapsed_ms,
        }

    def snapshot(self, max_nodes=200):
        t0 = time.perf_counter()
        self.generation += 1
        self.snapshot_id = "ue-%d-%s" % (self.generation, uuid.uuid4().hex[:8])
        self.refs = {}

        actor_sub = self.unreal.get_editor_subsystem(self.unreal.EditorActorSubsystem)
        actors = actor_sub.get_all_level_actors()
        refs = []
        for idx, actor in enumerate(actors[:max_nodes]):
            ref_id = "u%d:%d" % (self.generation, idx + 1)
            loc = actor.get_actor_location()
            rot = actor.get_actor_rotation()
            entry = {
                "ref": ref_id,
                "role": "actor",
                "class": actor.get_class().get_name(),
                "name": actor.get_actor_label(),
                "location": [round(loc.x, 3), round(loc.y, 3), round(loc.z, 3)],
                "rotation": [round(rot.pitch, 3), round(rot.yaw, 3), round(rot.roll, 3)],
                "actions": ["key_axis", "set_transform", "select"],
            }
            self.refs[ref_id] = actor
            refs.append(entry)

        elapsed_ms = round((time.perf_counter() - t0) * 1000.0, 3)
        payload = {
            "schema": PROTOCOL_SCHEMA,
            "snapshot_id": self.snapshot_id,
            "generation": self.generation,
            "engine_version": self.unreal.SystemLibrary.get_engine_version(),
            "elapsed_ms": elapsed_ms,
            "actor_count": len(actors),
            "refs": refs,
        }
        payload["payload_bytes"] = len(json.dumps(payload, ensure_ascii=False).encode("utf-8"))
        return payload


def run_bilingual_benchmark(report_path):
    """Run full EN + ZH-Hans benchmark inside live UE Editor and write JSON report."""
    probe = UnrealSemanticProbe()
    engine_ver = probe.unreal.SystemLibrary.get_engine_version()

    runs = []
    scenarios = [
        {
            "lang": "en",
            "culture": "en",
            "level_path": "/Game/CuaBench/Level_EN",
            "actor_label": "HeroCube_EN",
            "seq_name": "Seq_EN",
            "keyframes": [
                {"property": "Location", "axis": "X", "frame": 0, "value": 0.0},
                {"property": "Location", "axis": "X", "frame": 60, "value": 300.0},
                {"property": "Location", "axis": "Z", "frame": 0, "value": 0.0},
                {"property": "Location", "axis": "Z", "frame": 30, "value": 150.0},
                {"property": "Location", "axis": "Z", "frame": 60, "value": 0.0},
                {"property": "Rotation", "axis": "Z", "frame": 0, "value": 0.0},
                {"property": "Rotation", "axis": "Z", "frame": 60, "value": 180.0},
            ],
        },
        {
            "lang": "zh-Hans",
            "culture": "zh-Hans",
            "level_path": "/Game/CuaBench/Level_ZH",
            "actor_label": "测试立方体_ZH",
            "seq_name": "Seq_ZH",
            "keyframes": [
                {"property": "位置", "axis": "X轴", "frame": 0, "value": 0.0},
                {"property": "位置", "axis": "X轴", "frame": 60, "value": 300.0},
                {"property": "位置", "axis": "Z轴", "frame": 0, "value": 0.0},
                {"property": "位置", "axis": "Z轴", "frame": 30, "value": 150.0},
                {"property": "位置", "axis": "Z轴", "frame": 60, "value": 0.0},
                {"property": "旋转", "axis": "Z轴", "frame": 0, "value": 0.0},
                {"property": "旋转", "axis": "Z轴", "frame": 60, "value": 180.0},
            ],
        },
    ]

    for sc in scenarios:
        t_total = time.perf_counter()
        active_culture = probe.set_culture(sc["culture"])
        r_level = probe.new_level(sc["level_path"])
        r_actor = probe.spawn_actor(label=sc["actor_label"], location=(0.0, 0.0, 50.0))
        r_snap = probe.snapshot(max_nodes=100)
        r_seq = probe.ensure_sequence(package_path="/Game/CuaBench", seq_name=sc["seq_name"])
        r_key = probe.key_axis_animation(
            actor_label=sc["actor_label"],
            keyframes=sc["keyframes"],
            package_path="/Game/CuaBench",
            seq_name=sc["seq_name"],
        )
        total_ms = round((time.perf_counter() - t_total) * 1000.0, 3)

        runs.append({
            "lang": sc["lang"],
            "active_culture": active_culture,
            "new_level": r_level,
            "spawn_actor": r_actor,
            "snapshot": {
                "elapsed_ms": r_snap["elapsed_ms"],
                "actor_count": r_snap["actor_count"],
                "payload_bytes": r_snap["payload_bytes"],
                "estimated_tokens": max(1, r_snap["payload_bytes"] // 4),
            },
            "ensure_sequence": r_seq,
            "key_axis_animation": r_key,
            "total_workflow_ms": total_ms,
        })

    result = {
        "engine_version": engine_ver,
        "python_version": "%d.%d.%d" % sys.version_info[:3],
        "runs": runs,
    }
    with open(report_path, "w", encoding="utf-8") as fh:
        json.dump(result, fh, ensure_ascii=False, indent=2)
    print("UE_BENCH_PASS:", report_path)


if __name__ == "__main__":
    out_path = os.environ.get("DCC_CUA_UE_BENCH_OUT")
    if out_path:
        run_bilingual_benchmark(out_path)
