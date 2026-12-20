"""Exercise real pipe/EOF handling with an owned fake MCP peer, plus trace statistics."""
import contextlib
import hashlib
import io
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

from scripts import cua_latency as m
from scripts.cua_latency import SCHEMA, probe, summarize


PEER = '''
import json, sys, time
for line in sys.stdin:
    request = json.loads(line)
    method = request["method"]
    if method == "notifications/initialized":
        continue
    if method == "initialize":
        result = {"serverInfo": {"version": "1.14.0"}}
    elif method == "ping":
        if MODE == "timeout":
            time.sleep(60)
        if MODE == "malformed":
            print("not json", flush=True)
            continue
        result = {}
    else:
        raise RuntimeError("probe attempted a task or UI operation")
    print(json.dumps({"jsonrpc":"2.0", "id":request["id"], "result":result}), flush=True)
if MODE == "ignore_eof":
    time.sleep(60)
'''


class ProtocolTests(unittest.TestCase):
    def run_peer(self, mode="normal", version="1.14.0", trials=1):
        with tempfile.TemporaryDirectory() as directory:
            peer = Path(directory) / "peer.py"
            peer.write_text(f"MODE = {mode!r}\n" + PEER, encoding="utf-8")
            return probe([sys.executable, "-u", str(peer)], trials, 2, .5, version)

    def test_real_transport_cold_warm_and_eof(self):
        report = self.run_peer(trials=2)
        self.assertEqual(len({child["pid"] for child in report["children"]}), 2)
        self.assertTrue(all(child["eof_exit"] for child in report["children"]))
        self.assertEqual(len(report["samples"]), 8)
        self.assertTrue(all(s["outcome"] == "success" for s in report["samples"]))
        result = summarize(report)
        self.assertIn("capture", result["unmeasured_stages"])
        self.assertIn("queue", result["unmeasured_stages"])

    def test_wrong_version_stops_before_warm_measurement(self):
        report = self.run_peer(version="other")
        self.assertEqual(report["samples"][0]["outcome"], "error")
        self.assertFalse(any(s["phase"] == "warm" for s in report["samples"]))
        self.assertTrue(report["children"][0]["eof_exit"])

    def test_timeout_records_failure_and_reaps_only_owned_child(self):
        report = self.run_peer("timeout")
        self.assertTrue(any(s["outcome"] == "timeout" for s in report["samples"]))
        self.assertFalse(report["children"][0]["eof_exit"])
        self.assertEqual(report["samples"][-1]["outcome"], "error")

    def test_malformed_response_is_not_a_fast_success(self):
        report = self.run_peer("malformed")
        warm = [s for s in report["samples"] if s["phase"] == "warm"]
        self.assertEqual(len(warm), 1)
        self.assertEqual(warm[0]["outcome"], "error")

    def test_exit_timeout_is_separate_from_successful_requests(self):
        report = self.run_peer("ignore_eof")
        self.assertTrue(all(s["outcome"] == "success" for s in report["samples"][:-1]))
        self.assertEqual(report["samples"][-1]["outcome"], "error")


class StatisticsTests(unittest.TestCase):
    def report(self, samples, boundary="mcp_protocol"):
        return {"schema": SCHEMA, "boundary": boundary, "samples": samples}

    def sample(self, duration, outcome="success", phase="warm", stage="end_to_end", **extra):
        return dict(duration_ms=duration, outcome=outcome, phase=phase, stage=stage, **extra)

    def test_nearest_rank_keeps_tails_and_failures_visible(self):
        samples = [self.sample(n) for n in range(1, 101)]
        samples += [self.sample(1000, "timeout"), self.sample(1, "error")]
        group = summarize(self.report(samples))["groups"][0]
        self.assertEqual((group["p50_ms"], group["p95_ms"], group["max_ms"]), (50, 95, 100))
        self.assertEqual((group["attempts"], group["errors"], group["timeouts"]), (102, 1, 1))
        self.assertFalse(group["tail_sample_warning"])

    def test_all_failed_group_has_no_percentiles(self):
        group = summarize(self.report([self.sample(5, "error")]))["groups"][0]
        self.assertIsNone(group["p95_ms"])
        self.assertEqual(group["successes"], 0)

    def test_cold_and_warm_are_not_pooled(self):
        groups = summarize(self.report([self.sample(100, phase="cold"), self.sample(1)]))["groups"]
        self.assertEqual([g["p50_ms"] for g in groups], [100, 1])

    def test_native_requires_binding_and_does_not_pool_dimensions(self):
        binding = dict(provider="dcc-cua", runtime="1.14.0", pid=42, process_birth="2026-10-24T00:00:00Z",
                       hwnd=123, observation_mode="pixels_only", width=1280, height=720,
                       source_revision="a" * 40, binary_sha256="b" * 64)
        samples = [self.sample(10, stage="capture", binding=binding, scenario="capture", trial_id="one"),
                   self.sample(20, stage="capture", binding=dict(binding, width=1920), scenario="capture", trial_id="two")]
        self.assertEqual(len(summarize(self.report(samples, "native_task"))["groups"]), 2)
        del samples[0]["binding"]["process_birth"]
        with self.assertRaises(ValueError):
            summarize(self.report(samples, "native_task"))

    def test_native_scenarios_are_not_pooled(self):
        binding = dict(provider="dcc-cua", runtime="1.14.0", pid=42, process_birth="birth",
                       hwnd=123, observation_mode="pixels_only", width=1280, height=720,
                       source_revision="a" * 40, binary_sha256="b" * 64)
        samples = [self.sample(10, binding=binding, trial_id="one", scenario="click"),
                   self.sample(20, binding=binding, trial_id="two", scenario="drag")]
        self.assertEqual(len(summarize(self.report(samples, "native_task"))["groups"]), 2)
        del samples[0]["scenario"]
        with self.assertRaises(ValueError):
            summarize(self.report(samples, "native_task"))

    def test_native_requires_exact_source_and_artifact_identity(self):
        binding = dict(provider="dcc-cua", runtime="1.14.0", pid=42, process_birth="birth",
                       hwnd=123, observation_mode="pixels_only", width=1280, height=720,
                       source_revision="a" * 40, binary_sha256="b" * 64)
        samples = [self.sample(10, binding=binding, trial_id="one", scenario="click"),
                   self.sample(20, binding=dict(binding, binary_sha256="c" * 64), trial_id="two", scenario="click")]
        self.assertEqual(len(summarize(self.report(samples, "native_task"))["groups"]), 2)
        for key in ("source_revision", "binary_sha256"):
            with self.subTest(key=key):
                invalid = dict(binding, **{key: "short"})
                with self.assertRaises(ValueError):
                    summarize(self.report([self.sample(1, binding=invalid, trial_id="one", scenario="click")], "native_task"))

    def test_invalid_measurements_are_rejected(self):
        for duration in (-1, float("nan"), float("inf"), True, "1"):
            with self.subTest(duration=duration), self.assertRaises(ValueError):
                summarize(self.report([self.sample(duration)]))
        with self.assertRaises(ValueError):
            summarize(self.report([self.sample(0, stage="capture")]))


class HistoryTests(unittest.TestCase):
    """Synthetic CUA1 snapshots. No capture, runtime, or user history."""

    SHORT = "native-two-target-v1"
    LONG = "native-two-target-204-v1"

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.db = Path(tmp.name) / "private-example.sqlite3"
        self.con = sqlite3.connect(self.db)
        self.addCleanup(self.con.close)
        self.con.executescript(m.cua_operations.SCHEMA)

    def run_data(self, scenario=LONG, binary="a", count=None, state="ok"):
        steps = 204 if scenario == self.LONG else 12
        source = f"{self.con.total_changes:064x}"
        with self.con:
            self.con.execute("""
                INSERT INTO runs(source, scenario, utc, version, fingerprint, state, complete, closed,
                                 recording_ok, recorded, host, native_actions, observations,
                                 readbacks, errors, startup_us, initial_us, sequence_us)
                VALUES (?, ?, ?, '1.0.0', ?, ?, 1, 1, 1, 1, 'matched', ?, ?, ?, 0, 100, 100, 9000000)
            """, (source, scenario, str(self.con.total_changes), binary * 64,
                  state, steps, 1 + steps * 3 // 2, steps))
            for i in range(steps if count is None else count):
                # ABBA gives each side exactly one value per pair.
                duration = (10 if i % 4 in (0, 3) else 5) * 1000 + i // 2
                self.con.execute("INSERT INTO samples VALUES (?, ?, 1, 10, 100, 200, ?)",
                                 (source, i, duration))
        return source

    def compare(self, scenario=LONG, *args, fail=False):
        out, err = io.StringIO(), io.StringIO()
        command = ["probe", "compare-history", str(self.db), "--scenario", scenario, *args]
        with patch("sys.argv", command), contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            status = m.main()
        self.assertNotIn("private-example", out.getvalue() + err.getvalue())
        self.assertNotIn("a" * 64, out.getvalue() + err.getvalue())
        if fail:
            self.assertEqual(status, 2)
            self.assertEqual(out.getvalue(), "")
            return
        self.assertEqual(status, 0, err.getvalue())
        return json.loads(out.getvalue())

    def test_paired_observations_by_scenario_without_writes(self):
        self.run_data(self.SHORT)
        self.run_data()
        before = self.db.read_bytes()
        result = self.compare()
        self.assertEqual(result["verdict"], "descriptive_only")
        self.assertEqual(result["runs"], 1)
        self.assertEqual(result["refresh"]["samples"], 102)
        self.assertEqual(result["refresh"]["p50_ms"], 10.0505)
        self.assertEqual(result["reuse"]["p95_ms"], 5.096)
        self.assertEqual(result["change_ms"], {"p50": -5, "p95": -5})
        self.assertEqual(self.compare(self.LONG, "--metric", "action_ms")["reuse"]["p50_ms"], .1)
        short = self.compare(self.SHORT)
        self.assertEqual(short["verdict"], "insufficient_samples")
        self.assertEqual(short["reuse"]["samples"], 6)
        self.assertIsNone(short["change_ms"])
        self.assertEqual(self.db.read_bytes(), before)
        self.assertEqual(list(self.db.parent.iterdir()), [self.db])

    def test_failure_without_steps_and_unfinished_prefix_block_deltas(self):
        self.run_data()
        failed = self.run_data(count=0, state="failed")
        self.run_data(count=0, state="no_video")
        last = self.run_data(count=2, state="pending")
        with self.con:
            self.con.execute("UPDATE runs SET stage='start' WHERE source=?", (failed,))
            self.con.execute("UPDATE samples SET confirmed=0, verified_us=NULL WHERE source=? AND step=1",
                             (last,))
        result = self.compare()
        self.assertEqual(result["verdict"], "blocked_by_incomplete_evidence")
        self.assertEqual(result["states"], {"ok": 1, "failed": 1, "no_video": 1, "pending": 1})
        self.assertEqual(result["eligible_runs"], 1)
        self.assertEqual(result["failure_stages"], {"start": 1})
        self.assertEqual(result["reuse"]["attempted"], 103)
        self.assertEqual(result["reuse"]["unconfirmed"], 1)
        self.assertEqual(result["refresh"]["not_attempted"], 305)
        self.assertEqual(result["refresh"]["samples"], 102)
        self.assertIsNone(result["change_ms"])

    def test_complete_flag_cannot_hide_inconsistent_evidence(self):
        self.run_data()
        for sql in ("UPDATE runs SET closed=0", "UPDATE runs SET recorded=0",
                    "UPDATE runs SET host='absent'", "UPDATE runs SET observations=306",
                    "UPDATE runs SET errors=1", "UPDATE runs SET sequence_us=1",
                    "UPDATE samples SET verified_us=2 WHERE step=3",
                    "UPDATE samples SET confirmed=0 WHERE step=3",
                    "DELETE FROM samples WHERE step=203"):
            with self.subTest(sql=sql):
                self.con.execute(sql)
                self.con.commit()
                result = self.compare()
                self.assertIsNone(result["change_ms"])
                self.assertEqual(result["eligible_runs"], 0)
                self.assertEqual(result["states"], {"inconsistent": 1})
                self.assertIsNone(result["reuse"]["p95_ms"])
                self.con.executescript("DELETE FROM runs; DELETE FROM samples;")
                self.run_data()

    def test_private_or_unrecognized_failure_text_stays_local(self):
        self.run_data(count=0, state="failed")
        with self.con:
            self.con.execute("UPDATE runs SET stage='private-example'")
        result = self.compare()
        self.assertEqual(result["failure_stages"], {"unknown": 1})
        self.assertIsNone(result["change_ms"])

    def test_sparse_runs_do_not_earn_a_directional_verdict(self):
        for _ in range(16):
            self.run_data(self.SHORT)
        sparse = self.compare(self.SHORT)
        self.assertEqual(sparse["refresh"]["samples"], 96)
        self.assertEqual(sparse["verdict"], "insufficient_samples")
        self.assertIsNone(sparse["change_ms"])
        self.run_data(self.SHORT)
        self.assertEqual(self.compare(self.SHORT)["verdict"], "descriptive_only")

    def test_mixed_builds_are_never_pooled(self):
        self.run_data()
        self.run_data(binary="b")
        self.compare(fail=True)
        self.assertEqual(self.compare(self.LONG, "--binary-sha256", "a" * 64)["runs"], 1)
        with self.con:
            self.con.execute("UPDATE runs SET version='2.0.0', fingerprint=? WHERE fingerprint=?",
                             ("a" * 64, "b" * 64))
        self.compare(fail=True)

    def test_no_implicit_fallback_or_database_creation(self):
        self.run_data(self.SHORT)
        self.compare(fail=True)
        self.compare("unknown", fail=True)
        self.db = self.db.with_name("private-example-missing.db")
        self.compare(fail=True)
        self.assertFalse(self.db.exists())

    def test_bad_snapshot_or_steps_do_not_change_route_assignment(self):
        self.run_data()
        journal = self.db.with_name(self.db.name + "-wal")
        journal.touch()
        self.compare(fail=True)
        journal.unlink()
        with self.con:
            self.con.execute("UPDATE samples SET step=204 WHERE step=1")
        self.compare(fail=True)
        with self.con:
            self.con.execute("UPDATE samples SET step=1 WHERE step=204")
            self.con.execute("PRAGMA application_id=0")
        self.compare(fail=True)


class OperationImportTests(unittest.TestCase):
    """Only generated numeric reports. The recording sentinel is never decoded."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name) / "private-example"
        self.root.mkdir()
        self.report = self.root / "operations.json"
        self.db = self.root / "snapshot.sqlite3"
        self.native = self.root / "history/decisions/mcp-connection-test.json"
        self.native.parent.mkdir(parents=True)
        self.movie = self.root / "response.mp4"
        self.data = dict(provider="dcc-cua", scenario="native-two-target-v1",
                         utc="2000-01-01T00:00:00Z", version="1.0.0", runtime_sha256="a"*64,
                         recording="stagecut-window", complete=False, attempts=[])

    def complete(self, steps=12):
        self.data.update(scenario="native-two-target-204-v1" if steps == 204 else "native-two-target-v1",
                         complete=True, closed=True, recording_ok=True, startup_ms=1,
                         initial_read_ms=2, sequence_ms=steps * 10)
        for i in range(steps):
            refresh = i % 4 in (0, 3)
            self.data["attempts"].append(dict(n=i+1, route="refresh" if refresh else "reuse",
                confirmed=True, prepare_ms=3 if refresh else 0, action_ms=2, verification_ms=1.125,
                verified_ms=6.125 if refresh else 3.125))
        row = dict(traffic="benchmark", origin="task_jsonl", hint="program",
                   route="program_with_readback", session="0123456789abcdef0123", parent=None,
                   ended_ms=946684803000, elapsed_ms=3000, exclusive=True, contended=False,
                   queue_us=0, actions=steps, batches=0, observations=1+3*steps//2, readbacks=steps,
                   continuations=steps-1, errors=0, planned_steps=None, confirmed_steps=None, status="closed")
        self.event = dict(schema="dcc-cua.decisions.v1", version="1.0.0", revision=None,
                          updated_ms=946684803000, discarded=0, model=None, images=0, output_bytes=0,
                          rows=[row])
        self.native.write_text(json.dumps(self.event))
        self.movie.write_bytes(b"synthetic-size-sentinel")

    def command(self, *args, fail=False):
        out, err = io.StringIO(), io.StringIO()
        with patch("sys.argv", ["probe", *map(str, args)]), contextlib.redirect_stdout(out), \
                contextlib.redirect_stderr(err):
            code = m.main()
        for marker in ("private-example", "0123456789abcdef0123", "a"*64, "operations.json"):
            self.assertNotIn(marker, out.getvalue()+err.getvalue())
        if fail:
            self.assertEqual(code, 2)
            self.assertEqual(out.getvalue(), "")
            return
        self.assertEqual(code, 0, err.getvalue())
        return json.loads(out.getvalue())

    def ingest(self, *args, fail=False):
        self.report.write_text(json.dumps(self.data))
        return self.command("import-history", self.report, "--output", self.db, *args, fail=fail)

    def compare(self):
        return self.command("compare-history", self.db, "--scenario", self.data["scenario"])

    def test_one_file_does_not_discover_siblings_or_invent_proof(self):
        self.complete(204)
        self.native.write_text("invalid unrelated file")
        result = self.ingest()
        self.assertEqual(result["native_history"], "absent")
        self.assertFalse(result["recorded"])
        report = self.compare()
        self.assertEqual(report["refresh"]["confirmed"], 102)
        self.assertEqual(report["native_history"], {"absent": 1})
        self.assertEqual(report["verdict"], "blocked_by_incomplete_evidence")
        self.assertIsNone(report["change_ms"])

    def test_short_report_alone_never_becomes_eligible(self):
        self.complete()
        self.assertEqual(self.ingest()["state"], "no_video")
        self.assertEqual(self.compare()["eligible_runs"], 0)
        self.db.unlink()
        self.assertEqual(self.ingest("--recording", self.movie)["native_history"], "absent")
        self.assertIsNone(self.compare()["change_ms"])

    def test_full_round_trip_is_repeatable_and_anonymous(self):
        self.complete(204)
        result = self.ingest("--decisions", self.native, "--recording", self.movie)
        self.assertEqual(result["state"], "ok")
        before = self.db.read_bytes()
        report = self.compare()
        self.assertEqual(report, self.compare())
        self.assertEqual(report["verdict"], "descriptive_only")
        self.assertEqual(report["refresh"]["samples"], 102)
        self.assertEqual(report["reuse"]["p95_ms"], 3.125)
        self.assertEqual(report["change_ms"], {"p50": -3, "p95": -3})
        self.assertEqual(before, self.db.read_bytes())
        for marker in (b"private-example", b"0123456789abcdef0123", b"synthetic-size-sentinel",
                       b"operations.json", b"response.mp4", b"mcp-connection", b"task_jsonl"):
            self.assertNotIn(marker, before)
        with contextlib.closing(sqlite3.connect(self.db.as_uri()+"?mode=ro&immutable=1", uri=True)) as db:
            self.assertEqual(db.execute("PRAGMA quick_check").fetchall(), [("ok",)])
            self.assertEqual(db.execute("PRAGMA foreign_key_check").fetchall(), [])
            self.assertEqual(db.execute("SELECT COUNT(*), MIN(step), MAX(step) FROM samples").fetchone(),
                             (204, 0, 203))

    def test_start_failure_without_steps_is_retained(self):
        self.data["failure_stage"] = "start"
        self.assertEqual(self.ingest()["state"], "failed")
        report = self.compare()
        self.assertEqual(report["failure_stages"], {"start": 1})
        self.assertEqual(report["reuse"]["not_attempted"], 6)
        self.assertIsNone(report["change_ms"])

    def test_interruption_retains_partial_attempt(self):
        self.data["attempts"] = [
            dict(n=1, route="refresh", confirmed=True, prepare_ms=1, action_ms=2,
                 verification_ms=3, verified_ms=6),
            dict(n=2, route="reuse", confirmed=False, prepare_ms=0, action_ms=2)]
        self.assertEqual(self.ingest()["state"], "pending")
        report = self.compare()
        self.assertEqual(report["refresh"]["confirmed"], 1)
        self.assertEqual(report["reuse"]["unconfirmed"], 1)
        self.assertIsNone(report["change_ms"])

    def test_unconfirmed_terminal_attempt_never_counts_as_success(self):
        self.complete()
        self.data["attempts"][-1]["confirmed"] = False
        self.assertEqual(self.ingest("--decisions", self.native, "--recording", self.movie)["state"], "failed")
        self.assertEqual(self.compare()["refresh"]["unconfirmed"], 1)

    def test_bad_or_absent_evidence_cannot_promote_a_run(self):
        self.complete(204)
        for field, value in (("continuations", 202), ("observations", 306), ("errors", 1),
                             ("status", "interrupted"), ("route", "unattributed_multi")):
            with self.subTest(field=field):
                with patch.dict(self.event["rows"][0], {field: value}):
                    self.native.write_text(json.dumps(self.event))
                r = self.ingest("--decisions", self.native, "--recording", self.movie)
                self.assertEqual(r["native_history"], "not_verified")
                self.assertIsNone(self.compare()["change_ms"])
                self.db.unlink()
        self.native.write_text(json.dumps(self.event))
        self.assertEqual(self.ingest("--decisions", self.native)["state"], "no_video")
        self.assertIsNone(self.compare()["change_ms"])

    def test_private_fields_and_invalid_measurements_leave_no_file(self):
        self.complete()
        step = self.data["attempts"][0]
        for obj, key, bad in ((self.data, "title", "private-example"), (self.data, "utc", "local"),
                              (self.data, "runtime_sha256", "private-example"),
                              (self.data, "complete", 1), (self.data, "scenario", "private-example"),
                              (step, "text", "private-example"), (step, "n", True),
                              (step, "route", "reuse"), (step, "action_ms", False),
                              (step, "verification_ms", .0001), (step, "verified_ms", 1),
                              (step, "prepare_ms", -1), (step, "verified_ms", float("nan"))):
            with self.subTest(key=key), patch.dict(obj, {key: bad}):
                self.ingest(fail=True)
                self.assertFalse(self.db.exists())
        for raw in (b"{", b"\xff", b"{}"*70000, b'{"a":1,"a":2}'):
            self.report.write_bytes(raw)
            self.command("import-history", self.report, "--output", self.db, fail=True)
            self.assertFalse(self.db.exists())

    def test_native_user_traffic_and_cross_run_input_rejected(self):
        self.complete()
        for extra in ({"traffic": "user"}, {"text": "private-example"}, {"actions": 2**32}):
            with patch.dict(self.event["rows"][0], extra):
                self.native.write_text(json.dumps(self.event))
            self.ingest("--decisions", self.native, fail=True)
        other = self.root.parent / "response.mp4"
        other.write_bytes(b"unrelated")
        self.ingest("--recording", other, fail=True)
        self.assertFalse(self.db.exists())

    def test_partial_write_is_rolled_back_and_interrupt_cannot_publish(self):
        class FailingConnection(sqlite3.Connection):
            def executemany(self, sql, rows):
                super().executemany(sql, rows[:1])
                raise sqlite3.OperationalError("private-example")

        self.complete()
        connect = sqlite3.connect
        with patch.object(sqlite3, "connect", side_effect=lambda p: connect(p, factory=FailingConnection)):
            self.ingest(fail=True)
        self.assertFalse(self.db.exists())
        original = self.report.read_bytes()
        with patch("os.link", side_effect=KeyboardInterrupt), \
                patch("sys.argv", ["probe", "import-history", str(self.report), "--output", str(self.db)]), \
                contextlib.redirect_stderr(io.StringIO()) as err:
            self.assertEqual(m.main(), 130)
        self.assertNotIn("private-example", err.getvalue())
        self.assertFalse(self.db.exists())
        self.assertEqual(self.report.read_bytes(), original)
        self.assertEqual(set(self.root.iterdir()), {self.report, self.movie, self.root/"history"})

    def test_racing_writer_and_orphaned_journal_are_preserved(self):
        import os
        publish = os.link

        def create_first(staged, output):
            output.write_bytes(b"race winner")
            publish(staged, output)

        journal = self.db.with_name(self.db.name+"-journal")
        journal.write_bytes(b"existing journal")
        self.ingest(fail=True)
        self.assertFalse(self.db.exists())
        self.assertEqual(journal.read_bytes(), b"existing journal")
        journal.unlink()
        with patch("os.link", side_effect=create_first):
            self.ingest(fail=True)
        self.assertEqual(self.db.read_bytes(), b"race winner")

    def test_corrupt_json_is_rejected_before_creating_storage(self):
        self.complete()
        good = json.dumps(self.data)
        for payload in (good.replace('"n": 1,', '"n": 1, "n": 1,', 1),
                        good.replace('"complete": true', '"complete": false, "complete": true'),
                        good.replace('1.125', '1e999999999999999999999', 1),
                        good.replace('1.125', '1.125000000000000000000001', 1),
                        good.replace('"prepare_ms": 3, ', '', 1)):
            self.assertNotEqual(good, payload)
            self.report.write_text(payload)
            self.command("import-history", self.report, "--output", self.db, fail=True)
            self.assertFalse(self.db.exists())

    def test_zero_length_recording_and_sparse_verified_run_are_distinct(self):
        self.complete()
        self.movie.write_bytes(b"")
        args = ["--decisions", self.native, "--recording", self.movie]
        self.assertEqual(self.ingest(*args)["state"], "no_video")
        self.assertIsNone(self.compare()["change_ms"])
        self.db.unlink()
        self.movie.write_bytes(b"size-only")
        self.assertEqual(self.ingest(*args)["state"], "ok")
        sparse = self.compare()
        self.assertEqual(sparse["verdict"], "insufficient_samples")
        self.assertIsNone(sparse["change_ms"])

    def test_semantically_equal_reports_have_the_same_source(self):
        def digest():
            with contextlib.closing(sqlite3.connect(self.db.as_uri()+"?mode=ro&immutable=1", uri=True)) as db:
                return db.execute("SELECT source FROM runs").fetchone()[0]

        self.complete()
        self.ingest()
        source = digest()
        self.db.unlink()
        self.data["utc"] = self.data["utc"].replace("Z", ".000000+00:00")
        self.data = dict(reversed(self.data.items()))
        self.ingest()
        self.assertEqual(source, digest())

    def test_publication_never_overwrites_even_on_failure(self):
        self.complete()
        self.db.write_bytes(b"prior result")
        self.ingest(fail=True)
        self.assertEqual(self.db.read_bytes(), b"prior result")
        self.db.unlink()
        with patch("os.link", side_effect=OSError("private-example")):
            self.ingest(fail=True)
        self.assertFalse(self.db.exists())
        self.assertEqual(set(self.root.iterdir()), {self.report, self.movie, self.root/"history"})


class ReceiptTests(unittest.TestCase):
    def child(self, failure=None):
        child = Mock()
        child.process.pid = 123
        child.request.side_effect = failure or [{'serverInfo': {'version': '1.14.0'}}, {}]
        child.close.return_value = (True, 0.01, [], True)
        return child

    def run_main(self, factory):
        with tempfile.TemporaryDirectory() as directory:
            binary = Path(directory) / 'fixture-not-executed'
            binary.write_bytes(b'fixture')
            output = Path(directory) / 'report.json'
            args = ['probe', 'protocol', '--binary', str(binary), '--expected-sha256',
                    hashlib.sha256(b'fixture').hexdigest(), '--expected-version', '1.14.0',
                    '--trials', '3', '--warm-samples', '1', '--output', str(output)]
            with patch.object(m, 'ProtocolProcess', side_effect=factory) as constructor, \
                    patch('sys.argv', args), contextlib.redirect_stdout(io.StringIO()):
                status = m.main()
            report = json.loads(output.read_text())
            self.assertEqual(status, 1)
            self.assertTrue(report['samples'])
            return report, constructor.call_count

    def test_initialize_eof_preserves_prior_trial_and_cleanup(self):
        report, count = self.run_main([self.child(), self.child(EOFError()), self.child()])
        self.assertEqual(count, 3)
        self.assertEqual(len(report['children']), 3)
        self.assertEqual(sum(s['reason'] == 'EOFError' for s in report['samples'] if 'reason' in s), 1)
        self.assertEqual(sum(s['stage'] == 'cleanup' for s in report['samples']), 3)

    def test_ping_eof_preserves_startup_and_cleanup(self):
        bad = self.child([{'serverInfo': {'version': '1.14.0'}}, EOFError()])
        report, _ = self.run_main([bad, self.child(), self.child()])
        self.assertEqual(report['samples'][0]['outcome'], 'success')
        self.assertEqual(report['samples'][1]['reason'], 'EOFError')
        self.assertEqual(report['samples'][2]['stage'], 'cleanup')

    def test_spawn_failure_preserves_prior_trial_without_fake_child(self):
        report, count = self.run_main([self.child(), OSError(), self.child()])
        self.assertEqual(count, 2)
        self.assertEqual(len(report['children']), 1)
        self.assertEqual(report['samples'][-1]['reason'], 'OSError')
        self.assertTrue(report['run_aborted'])

    def test_reader_start_failure_keeps_child_and_cleanup(self):
        bad = self.child()
        bad.start_reader.side_effect = RuntimeError('thread unavailable')
        report, _ = self.run_main([bad, self.child(), self.child()])
        self.assertEqual(report['samples'][0]['reason'], 'RuntimeError')
        self.assertTrue(report['children'][0]['exit_confirmed'])
        bad.close.assert_called_once_with()

    def test_cleanup_exception_preserves_original_error_and_stops(self):
        for error in (OSError(), subprocess.TimeoutExpired('fixture', 1)):
            with self.subTest(error=type(error).__name__):
                bad = self.child(ValueError())
                bad.close.side_effect = error
                report, count = self.run_main([self.child(), bad, self.child()])
                self.assertEqual(count, 2)
                self.assertEqual(report['samples'][-2]['reason'], 'ValueError')
                self.assertEqual(report['samples'][-1]['errors'], [type(error).__name__])
                self.assertFalse(report['children'][-1]['exit_confirmed'])


class CleanupTests(unittest.TestCase):
    def owned(self):
        child = object.__new__(m.ProtocolProcess)
        child.timeout = 1
        child.process = Mock(returncode=0)
        child.reader = Mock()
        child.reader.is_alive.return_value = False
        return child

    def test_kill_failure_reports_unresolved_exit(self):
        child = self.owned()
        child.process.wait.side_effect = subprocess.TimeoutExpired('fixture', 1)
        child.process.kill.side_effect = OSError()
        clean, _, errors, exited = child.close()
        self.assertFalse(clean)
        self.assertFalse(exited)
        self.assertEqual(errors, ['OSError'])
        child.process.kill.assert_called_once_with()

    def test_second_wait_timeout_reports_unresolved_exit(self):
        child = self.owned()
        child.process.wait.side_effect = subprocess.TimeoutExpired('fixture', 1)
        clean, _, errors, exited = child.close()
        self.assertFalse(clean)
        self.assertFalse(exited)
        self.assertEqual(errors, ['TimeoutExpired'])
        self.assertEqual(child.process.wait.call_count, 2)

    def test_stdout_close_failure_does_not_erase_exit_evidence(self):
        child = self.owned()
        child.process.stdout.close.side_effect = OSError()
        clean, _, errors, exited = child.close()
        self.assertFalse(clean)
        self.assertTrue(exited)
        self.assertEqual(errors, ['OSError'])

    def test_unstarted_reader_is_not_joined(self):
        child = self.owned()
        child.reader.ident = None
        clean, _, errors, exited = child.close()
        self.assertTrue(clean)
        self.assertTrue(exited)
        self.assertEqual(errors, [])
        child.reader.join.assert_not_called()

    def test_live_reader_stream_is_not_closed(self):
        child = self.owned()
        child.reader.is_alive.return_value = True
        clean, _, errors, _ = child.close()
        self.assertFalse(clean)
        self.assertEqual(errors, ['ReaderUnresolved'])
        child.process.stdout.close.assert_not_called()



if __name__ == "__main__":
    unittest.main()
