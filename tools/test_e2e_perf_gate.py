"""Pure-Python tests of tools/e2e_perf_gate.py (no game is started). Run:
`python3 -m unittest tools/test_e2e_perf_gate.py`."""
from __future__ import annotations

import contextlib
import io
import json
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import e2e_perf_gate as g  # noqa: E402

OLD = "avenue: retained-replay hits=120 avg=1.25ms draws=900 slot=0x3"
CHUNKS = "avenue: retained-replay hits=120 avg=1.25ms draws=900 chunks=40 culled=7 slot=0x3"
NEW = (
    "avenue: retained-replay hits=120 avg=0.80ms draws=850 chunks=40 culled=7 slot=0x3 slots=4 total_mb=12.5 "
    "replayed=2 tiles=30 tiles_culled=11 tiles_inside=5 shadow_skipped=1 casters_culled=9"
)


def run_cli(*argv: str) -> int:
    with mock.patch.object(sys, "argv", ["e2e_perf_gate.py", *argv]):
        try:
            return g.main()
        except SystemExit as e:
            return e.code


class ReplayRegex(unittest.TestCase):
    def test_old_line(self):
        r = g.parse_replay(OLD)
        self.assertEqual((r["hits"], r["avg"], r["draws"], r["slot"]), (120, 1.25, 900, "0x3"))
        self.assertIsNone(r["chunks"])
        self.assertIsNone(r["shadow_skipped"])

    def test_chunk_line(self):
        r = g.parse_replay(CHUNKS)
        self.assertEqual((r["chunks"], r["culled"], r["slot"]), (40, 7, "0x3"))
        self.assertIsNone(r["tiles"])

    def test_new_line(self):
        r = g.parse_replay(NEW)
        self.assertEqual(
            (r["draws"], r["chunks"], r["culled"], r["slot"], r["tiles"], r["tiles_culled"],
             r["shadow_skipped"], r["casters_culled"], r["avg"]),
            (850, 40, 7, "0x3", 30, 11, 1, 9, 0.80),
        )
        self.assertEqual(r["slots"], 4)
        self.assertAlmostEqual(r["total_mb"], 12.5)

    def test_non_match_and_summary(self):
        self.assertIsNone(g.parse_replay("avenue: retained-capture ok=true"))
        s = g.summarize_replays([g.parse_replay(NEW), g.parse_replay(OLD)])
        self.assertEqual(s["lines"], 2)
        self.assertAlmostEqual(s["avg_ms"], 1.025)
        self.assertEqual(s["shadow_skipped"], 1)  # only the new line logged it
        self.assertEqual(s["draws"], 875)

    def test_analyze_log_uses_it(self):
        ok, _, m = g.analyze_log("\n".join([OLD, NEW]), mode="session")
        self.assertEqual([r[2] for r in m["replays"]], ["0x3", "0x3"])


FRAME = "frame-log game [x] frames 600 fps 120.0 interval p50 8.3 p99 8.6 max 9.0 ms; tick p50 2.0 p99 3.0 ms; pacing-wait p50 6 p99 7 ms phases a=1"


def free3d_log() -> str:
    lines = ["[t=  1.00] avenue: entering city", "[t=  5.00] avenue: city view up", FRAME]
    for step in ("rdrag", "scroll"):
        # The block that ends right after a step still holds the previous phase; the next one is pure.
        lines += [f"city-input step {step}", FRAME, FRAME]
    lines += [NEW]
    return "\n".join(lines)


class Free3d(unittest.TestCase):
    def test_phases_and_replay(self):
        log = g.parse_frame_log(free3d_log(), step_kind=g._free3d_step_kind)
        self.assertIn("orbit", log["phases"])
        self.assertIn("pan", log["phases"])
        self.assertEqual(len(log["replays"]), 1)

    def test_step_kinds(self):
        self.assertEqual(g._free3d_step_kind("rdrag"), "orbit")
        self.assertEqual(g._free3d_step_kind("scroll"), "pan")
        self.assertEqual(g._free3d_step_kind("zoomin"), "zoom")
        self.assertEqual(g._step_kind("rdrag"), "pan")  # the shared kinds are unchanged

    def test_analyze_reports_short_run(self):
        ok, failures, m = g.analyze_free3d(free3d_log())
        self.assertFalse(ok)
        self.assertTrue(any("only" in f for f in failures))
        self.assertEqual(m["replay"]["shadow_skipped"], 1)

    def test_steps_script(self):
        steps = g.free3d_steps().split(",")
        self.assertIn("rdrag", steps)
        self.assertIn("scroll", steps)


class CliAndEnv(unittest.TestCase):
    def test_flags_parse(self):
        with mock.patch.object(g, "run_free3d", return_value=(True, [], {})) as r, mock.patch.object(g, "print_free3d"):
            self.assertEqual(run_cli("--free3d", "--with-horizon", "--vanilla", "--fps120"), 0)
            kw = r.call_args.kwargs
            self.assertTrue(kw["with_horizon"] and kw["vanilla"] and kw["enforce"])
        with mock.patch.object(g, "run_megacity", return_value=(True, [], {})) as r, mock.patch.object(g, "print_megacity"):
            self.assertEqual(run_cli("--giant", "--fps120"), 0)
            kw = r.call_args.kwargs
            self.assertEqual(kw["mods"], ("giant_city",))
            self.assertEqual(kw["limits"], g.GIANT_LIMITS)
            self.assertEqual(kw["region_dir"].name, "Giant City")
            run_cli("--megacity", "--fps120", "--vanilla")
            kw = r.call_args.kwargs
            self.assertEqual((kw["mods"], kw["vanilla"], kw["city_name"]), ((), True, "Swan's Pool"))

    def test_conflicts_rejected(self):
        self.assertEqual(run_cli("--giant", "--free3d"), 2)
        self.assertEqual(run_cli("--with-horizon"), 2)

    def test_vanilla_env(self):
        env = {"AVENUE_VANILLA": "stale"}
        self.assertEqual(g.apply_vanilla(env, False), ())
        self.assertNotIn("AVENUE_VANILLA", env)
        self.assertEqual(g.apply_vanilla(env, True), ("--vanilla",))
        self.assertEqual(env["AVENUE_VANILLA"], "1")

    def test_choices(self):
        text = g.choices_toml(("camera_3d", "endless_horizon"), {"camera_3d": "0.1.0", "endless_horizon": "0.2.0"})
        self.assertIn('enabled = ["camera_3d", "endless_horizon"]', text)
        self.assertIn('"camera_3d@0.1.0", "endless_horizon@0.2.0"', text)
        self.assertIn("trusted = []", g.choices_toml(()))
        self.assertRegex(g.mod_version("giant_city"), r"^\d+\.\d+\.\d+")

    def test_isolate_mods(self):
        env = {}
        with tempfile.TemporaryDirectory() as tmp:
            g.isolate_mods(env, Path(tmp) / "r", ("giant_city",))
            text = (Path(env["AVENUE_MODS_SETTINGS"]) / "choices.toml").read_text()
            self.assertIn('enabled = ["giant_city"]', text)
            self.assertTrue(Path(env["AVENUE_MODS"]).is_dir())

    def test_windows_exe(self):
        self.assertEqual(g.resolve_bin("win32", Path("C:/x")).name, "avenue.exe")
        self.assertEqual(g.resolve_bin("darwin", Path("/x")).name, "avenue")
        self.assertEqual(g.resolve_bin("linux", Path("/x")).name, "avenue")


PANIC = "thread 'main' panicked at src/lib.rs:1:1:"


class EmptyAndPanic(unittest.TestCase):
    def test_empty_log_fails_in_every_mode(self):
        for mode in ("classic", "sim", "session"):
            for text in ("", "   \n\n"):
                ok, failures, _ = g.analyze_log(text, mode=mode)
                self.assertFalse(ok, f"{mode} {text!r}")
                self.assertTrue(failures)

    def test_panic_fails_in_every_mode(self):
        for mode in ("classic", "sim", "session"):
            ok, failures, _ = g.analyze_log(f"avenue: city view up\n{PANIC}\nboom\n", mode=mode)
            self.assertFalse(ok, mode)
            self.assertTrue(any("panic" in f.lower() for f in failures), mode)

    def test_child_verdict(self):
        self.assertEqual(g.child_verdict(None, "fine"), [])
        self.assertEqual(g.child_verdict(0, "fine"), [])
        self.assertTrue(g.child_verdict(101, "fine"))
        self.assertTrue(g.child_verdict(-11, "fine"))
        self.assertTrue(g.child_verdict(None, PANIC))
        self.assertTrue(g.child_verdict(0, PANIC))


class FakeProc:
    """A game process that already exited with `code` and printed nothing to the pipe."""

    def __init__(self, code):
        self.code = code
        self.stdout = iter(())

    def poll(self):
        return self.code

    def wait(self, timeout=None):
        return self.code


class ChildExitCode(unittest.TestCase):
    def _classic(self, code, log_text):
        def popen(cmd, **kw):
            kw["stdout"].write(log_text)
            kw["stdout"].flush()
            return FakeProc(code)

        with tempfile.TemporaryDirectory() as tmp:
            fake_bin = Path(tmp) / "avenue"
            fake_bin.write_text("")
            real_exists = Path.exists
            with mock.patch.object(g, "BIN", fake_bin), mock.patch.object(g.subprocess, "Popen", popen), \
                    mock.patch.object(g.time, "sleep"), \
                    mock.patch.object(Path, "exists", lambda self: True if self.name.startswith("step-") else real_exists(self)):
                return g.run_classic_e2e(timeout_s=1)

    def test_classic_nonzero_exit_fails(self):
        ok, failures, _ = self._classic(101, "avenue: city view up\n")
        self.assertFalse(ok)
        self.assertTrue(any("exit code 101" in f for f in failures), failures)

    def test_classic_panic_fails(self):
        ok, failures, _ = self._classic(0, PANIC + "\n")
        self.assertFalse(ok)
        self.assertTrue(any("panic" in f.lower() for f in failures), failures)

    def test_fps120_nonzero_exit_and_panic_fail(self):
        good = "[t=  1.00] avenue: city view up\n" + "\n".join([FRAME] * 4)
        for code, text, needle in ((101, good, "exit code 101"), (0, good + "\n" + PANIC, "panic")):
            def run_logged(env, log_path, timeout_s, **kw):
                log_path.write_text(text, encoding="utf-8")
                return code, False

            with tempfile.TemporaryDirectory() as tmp:
                fake_bin = Path(tmp) / "avenue"
                fake_bin.write_text("")
                with mock.patch.object(g, "BIN", fake_bin), mock.patch.object(g, "run_logged", run_logged), \
                        mock.patch.object(g, "analyze_fps120", return_value=(True, [], {})):
                    ok, failures, _ = g.run_fps120(seconds=1)
            self.assertFalse(ok, needle)
            self.assertTrue(any(needle in f.lower() for f in failures), failures)

    def test_fps120_clean_exit_passes(self):
        def run_logged(env, log_path, timeout_s, **kw):
            log_path.write_text("fine", encoding="utf-8")
            return 0, False

        with tempfile.TemporaryDirectory() as tmp:
            fake_bin = Path(tmp) / "avenue"
            fake_bin.write_text("")
            with mock.patch.object(g, "BIN", fake_bin), mock.patch.object(g, "run_logged", run_logged), \
                    mock.patch.object(g, "analyze_fps120", return_value=(True, [], {})):
                ok, _, _ = g.run_fps120(seconds=1)
        self.assertTrue(ok)


class ReportOnlyExit(unittest.TestCase):
    def test_report_only_exits_3(self):
        with mock.patch.object(g, "run_free3d", return_value=(True, [], {})), mock.patch.object(g, "print_free3d"):
            self.assertEqual(run_cli("--free3d"), g.EXIT_REPORT_ONLY)
        self.assertEqual(g.EXIT_REPORT_ONLY, 3)
        with mock.patch.object(g, "run_megacity", return_value=(True, [], {})), mock.patch.object(g, "print_megacity"):
            self.assertEqual(run_cli("--megacity"), 3)
            self.assertEqual(run_cli("--giant"), 3)
            self.assertEqual(run_cli("--megacity", "--fps120"), 0)

    def test_report_only_failure_is_still_1(self):
        with mock.patch.object(g, "run_free3d", return_value=(False, ["x"], {})), mock.patch.object(g, "print_free3d"):
            self.assertEqual(run_cli("--free3d"), 1)

    def test_help_documents_code_3(self):
        self.assertIn("exit code 3", g.__doc__.lower())


CSV_HEADER = "t0_ms,interval_ms,acquire_ms,render_ms,hud_ms,present_ms"


def bimodal_intervals() -> list[float]:
    """1000 presented frames shaped like the owner's report: a 3.0 ms median with about one frame in five near
    19 ms, so the average is about 159 FPS. Shuffled by a fixed permutation, so percentiles need a sort."""
    values = [3.0] * 800 + [19.2] * 150 + [19.5] * 45 + [24.0] * 4 + [26.5]
    return [values[(i * 7) % len(values)] for i in range(len(values))]


def csv_rows(intervals: list[float], *, warmup_frames: int = 100) -> str:
    """A raw present CSV: `warmup_frames` 100 ms load frames (10 s), then `intervals`. The first row has no
    previous present, so its interval is 0."""
    rows = [CSV_HEADER, "5000.000,0.000,0.100,0.500,0.050,0.020"]
    t = 5000.0
    for _ in range(warmup_frames):
        t += 100.0
        rows.append(f"{t:.3f},100.000,90.000,9.000,0.050,0.020")
    for i, ms in enumerate(intervals):
        t += ms
        acquire = ms - 2.0 if ms > 10 else 0.2
        render = 4.0 if i % 50 == 0 else 1.0
        rows.append(f"{t:.3f},{ms:.3f},{acquire:.3f},{render:.3f},0.050,0.020")
    return "\n".join(rows) + "\n"


class RawCsvCase(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)

    def write(self, text: str) -> Path:
        path = self.tmp / "raw.csv"
        path.write_text(text, encoding="utf-8")
        return path


class RawPresentCsv(RawCsvCase):
    def test_bimodal_whole_window_stats(self):
        ok, failures, m = g.analyze_raw_present_csv(self.write(csv_rows(bimodal_intervals())))
        self.assertTrue(ok, failures)
        self.assertEqual(m["frames"], 1000)
        self.assertAlmostEqual(m["wall_s"], 6.28)
        self.assertAlmostEqual(m["avg_fps"], 1000 / 6.28)
        self.assertAlmostEqual(m["mean_ms"], 6.28)
        self.assertEqual(
            (m["p50_ms"], m["p95_ms"], m["p99_ms"], m["p999_ms"], m["max_ms"]), (3.0, 19.2, 19.5, 24.0, 26.5)
        )
        self.assertAlmostEqual(m["missed_refresh_pct"], 20.0)
        self.assertAlmostEqual(m["acquire_p50_ms"], 0.2)
        self.assertAlmostEqual(m["acquire_p99_ms"], 17.5)
        self.assertEqual((m["render_p50_ms"], m["render_p99_ms"]), (1.0, 4.0))
        self.assertIsNone(m["skipped_frames"])
        self.assertIsNone(m["skipped_pct"])

    def test_percentile_rank_rounds_like_the_engine(self):
        # `round((n - 1) * 0.5)` of four samples is index 2 (half away from zero), not 1.
        _, _, m = g.analyze_raw_present_csv(self.write(csv_rows([4.0, 1.0, 3.0, 2.0])))
        self.assertEqual(m["p50_ms"], 3.0)

    def test_warmup_is_dropped(self):
        path = self.write(csv_rows(bimodal_intervals()))
        _, _, kept = g.analyze_raw_present_csv(path, warmup_s=0.0)
        self.assertEqual((kept["frames"], kept["max_ms"]), (1100, 100.0))  # the interval-less first row never counts
        _, _, dropped = g.analyze_raw_present_csv(path)  # default: 10 s
        self.assertEqual((dropped["frames"], dropped["max_ms"]), (1000, 26.5))

    def test_refresh_rate_sets_the_missed_threshold(self):
        # 60 Hz: only intervals above 25 ms are misses (the single 26.5 ms frame).
        _, _, m = g.analyze_raw_present_csv(self.write(csv_rows(bimodal_intervals())), refresh_hz=60.0)
        self.assertAlmostEqual(m["missed_refresh_pct"], 0.1)

    def test_skipped_frames_gate(self):
        path = self.write(csv_rows([8.0] * 100))
        ok, failures, m = g.analyze_raw_present_csv(path, present_blocks=[(600, 0), (600, 10)])
        self.assertFalse(ok)
        self.assertEqual(m["skipped_frames"], 10)
        self.assertAlmostEqual(m["skipped_pct"], 100 * 10 / 1210)
        self.assertTrue(any("skipped" in f for f in failures), failures)
        ok, failures, m = g.analyze_raw_present_csv(path, present_blocks=[(600, 3), (600, 3)])  # 0.498%
        self.assertTrue(ok, failures)
        self.assertEqual(m["skipped_frames"], 6)

    def test_short_window_fails(self):
        ok, failures, _ = g.analyze_raw_present_csv(self.write(csv_rows([8.0] * 100)), min_wall_s=60.0)
        self.assertFalse(ok)
        self.assertTrue(any("measured" in f for f in failures), failures)

    def test_unusable_csv_fails(self):
        for text in ("", CSV_HEADER + "\n", "a,b,c\n1,2,3\n", csv_rows([]),
                     csv_rows([8.0] * 5) + "garbage\n" + "99999,8,1,1,0,0\n"):
            ok, failures, m = g.analyze_raw_present_csv(self.write(text))
            self.assertFalse(ok, repr(text[-40:]))
            self.assertTrue(failures)
        ok, failures, _ = g.analyze_raw_present_csv(self.tmp / "missing.csv")
        self.assertFalse(ok)
        self.assertTrue(failures)

    def test_empty_first_interval_is_accepted(self):
        text = csv_rows([8.0] * 100).replace("5000.000,0.000,", "5000.000,,")
        ok, failures, m = g.analyze_raw_present_csv(self.write(text))
        self.assertTrue(ok, failures)
        self.assertEqual(m["frames"], 100)

    def test_truncated_last_row_is_ignored(self):
        # A buffered writer stopped mid-row: no newline at the end.
        ok, failures, m = g.analyze_raw_present_csv(self.write(csv_rows([8.0] * 100) + "99999.000,8.0"))
        self.assertTrue(ok, failures)
        self.assertEqual(m["frames"], 100)


FORBIDDEN_ENV = ("AVENUE_BACKGROUND", "AVENUE_AUTOMATED", "AVENUE_FPS_DECOUPLE", "SC4TEST_GPU", "SC4TEST_WALLCLOCK")


class HonestEnv(unittest.TestCase):
    def test_env_never_carries_automation_switches(self):
        base = {k: "1" for k in FORBIDDEN_ENV}
        base.update(HOME="/h", AVENUE_GAMEDATA="/data", AVENUE_ORIGINAL_LOD="1", AVENUE_MAX_FPS="120",
                    AVENUE_CITY_INPUT="idle", AVENUE_LOG="error")
        env = g.honest_env(base, Path("/t/raw.csv"), seconds=90, city_index=21)
        for key in env:
            self.assertNotIn(key, ("AVENUE_BACKGROUND", "AVENUE_AUTOMATED", "AVENUE_FPS_DECOUPLE"))
            self.assertFalse(key.startswith("SC4TEST_"), key)
        for key in ("AVENUE_ORIGINAL_LOD", "AVENUE_CITY_INPUT", "AVENUE_LOG"):
            self.assertNotIn(key, env)
        self.assertEqual(
            (env["AVENUE_FRAME_LOG"], env["AVENUE_FPS_HUD"], env["AVENUE_FRAME_LOG_RAW"]),
            ("1", "advanced", str(Path("/t/raw.csv"))),
        )
        self.assertEqual((env["AVENUE_VSYNC"], env["AVENUE_MAX_FPS"]), ("0", "0"))  # the Launcher's defaults
        self.assertEqual((env["AVENUE_ENTER_CITY"], env["AVENUE_SECONDS"]), ("21", "90"))
        self.assertEqual((env["HOME"], env["AVENUE_GAMEDATA"]), ("/h", "/data"))
        self.assertIn("AVENUE_BACKGROUND", base)  # the caller's dict is not touched
        self.assertEqual(g.honest_env({}, Path("x"), seconds=1, city_index=0, vsync=True)["AVENUE_VSYNC"], "1")


SURFACE = "[t=  0.50] [INFO]  [engine] present mode Immediate (4112x2580, Bgra8Unorm)"
SCALE = "[t=  0.60] [INFO]  [engine] the 3D at 2x the screen's pixels"


def present_line(skipped: int = 0, t: float = 20.0) -> str:
    return (
        f"[t={t:8.2f}] avenue: frame-log present frames 600 fps 150.0 interval p50 3.00 p99 19.50 max 26.50 ms; "
        f"present-call p50 1.00 p99 18.00 ms; on the present thread; skipped {skipped}"
    )


def honest_log(*, surface: bool = True, scale: bool = True, skipped: int = 0, up: bool = True) -> str:
    lines = [SURFACE] if surface else []
    lines += [SCALE] if scale else []
    lines += ["[t=  4.00] avenue: city view up"] if up else []
    lines += [present_line(500, 8.0), "[t=  9.00] " + FRAME, "[t= 15.00] " + FRAME]  # first block: warm-up
    lines += [present_line(skipped, 30.0), present_line(0, 40.0)]
    return "\n".join(lines)


class HonestAnalysis(RawCsvCase):
    def analyze(self, log: str, intervals: list[float] | None = None, **kw):
        path = self.write(csv_rows(bimodal_intervals() if intervals is None else intervals))
        kw.setdefault("min_wall_s", 1.0)
        kw.setdefault("warmup_s", 6.0)
        return g.analyze_honest(log, path, **kw)

    def test_headline_is_presented_frames_and_game_thread_is_headroom(self):
        ok, failures, m = self.analyze(honest_log())
        self.assertTrue(ok, failures)
        self.assertEqual(m["source"], "raw-csv")
        self.assertAlmostEqual(m["avg_fps"], 1000 / 6.28)  # neither the log's 150 nor the game's 120
        self.assertEqual(m["cpu_headroom_ms"], {"tick_p50": 2.0, "tick_p99": 3.0})
        self.assertEqual((m["present_mode"], m["surface"], m["render_scale"]), ("Immediate", (4112, 2580), 2))
        self.assertEqual(m["skipped_frames"], 0)  # the warm-up block's 500 do not count

    def test_sixty_measured_seconds_are_required_by_default(self):
        for csv in (self.write(csv_rows(bimodal_intervals())), None):  # 6.28 s of CSV, 8 s of present blocks
            ok, failures, _ = g.analyze_honest(honest_log(), csv, warmup_s=6.0)
            self.assertFalse(ok, csv)
            self.assertTrue(any("need >= 60 s" in f for f in failures), failures)

    def test_load_time_is_added_to_the_warmup(self):
        # City up at 4 s, so 4 + 7 s of the CSV are dropped: the 10 s of load frames and 1 s of steady ones.
        _, _, m = self.analyze(honest_log(), warmup_s=7.0)
        self.assertLess(m["frames"], 1000)
        self.assertGreater(m["frames"], 700)

    def test_occluded_run_is_rejected(self):
        ok, failures, _ = self.analyze(honest_log(skipped=100))
        self.assertFalse(ok)
        self.assertTrue(any("skipped" in f for f in failures), failures)

    def test_invalid_rows(self):
        for log, needle in (
            (honest_log(surface=False), "surface"),
            (honest_log(scale=False), "render scale"),
            (honest_log(up=False), "city view"),
            ("\n".join([SURFACE, SCALE, "[t=  4.00] avenue: city view up"]), "skipped count unknown"),
            (honest_log() + "\n" + PANIC, "panic"),
        ):
            ok, failures, _ = self.analyze(log)
            self.assertFalse(ok, needle)
            self.assertTrue(any(needle in f.lower() for f in failures), (needle, failures))

    def test_enforce_applies_the_refresh_limits(self):
        ok, failures, _ = self.analyze(honest_log(), enforce=True)
        self.assertFalse(ok)
        for needle in ("p99", "max", "missed"):
            self.assertTrue(any(needle in f for f in failures), (needle, failures))
        ok, failures, _ = self.analyze(honest_log(), [8.33] * 1000, enforce=True)
        self.assertTrue(ok, failures)
        ok, failures, _ = self.analyze(honest_log(), [16.67] * 1000, enforce=True, refresh_hz=60.0)
        self.assertTrue(ok, failures)

    def test_without_csv_the_present_log_gives_the_fps(self):
        ok, failures, m = g.analyze_honest(honest_log(), None, min_wall_s=1.0)
        self.assertTrue(ok, failures)
        self.assertEqual(m["source"], "present-log")
        self.assertEqual((m["frames"], m["avg_fps"], m["p99_ms"], m["max_ms"]), (1200, 150.0, 19.5, 26.5))
        ok, failures, _ = g.analyze_honest(honest_log(), None, enforce=True, min_wall_s=1.0)
        self.assertFalse(ok)  # block percentiles cannot prove the whole-window limits
        self.assertTrue(any("raw CSV" in f for f in failures), failures)


class HonestRunAndCli(RawCsvCase):
    def _run(self, *, write_csv: bool = True, code: int = 0):
        fake_bin = self.tmp / "avenue"
        fake_bin.write_bytes(b"abc")
        seen = {}

        def run_logged(env, log_path, timeout_s, **kw):
            seen.update(env=env)
            log_path.write_text(honest_log(), encoding="utf-8")
            if write_csv:
                Path(env["AVENUE_FRAME_LOG_RAW"]).write_text(csv_rows([8.0] * 9000), encoding="utf-8")
            return code, False

        base = {k: "1" for k in FORBIDDEN_ENV}
        with mock.patch.object(g, "BIN", fake_bin), mock.patch.object(g, "run_logged", run_logged), \
                mock.patch.dict(g.os.environ, base):
            result = g.run_honest(seconds=90, keep_csv=self.tmp / "kept.csv")
        return result, seen, fake_bin

    def test_run_records_binary_and_uses_a_clean_env(self):
        (ok, failures, m), seen, fake_bin = self._run()
        self.assertTrue(ok, failures)
        for key in FORBIDDEN_ENV:
            self.assertNotIn(key, seen["env"])
        self.assertIn("AVENUE_MODS_SETTINGS", seen["env"])
        self.assertEqual(m["binary"], str(fake_bin))
        self.assertEqual(m["sha256"], "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        self.assertTrue((self.tmp / "kept.csv").exists())

    def test_run_without_raw_csv_or_with_a_crash_fails(self):
        (ok, failures, _), _, _ = self._run(write_csv=False)
        self.assertFalse(ok)
        self.assertTrue(any("raw CSV" in f for f in failures), failures)
        (ok, failures, _), _, _ = self._run(code=101)
        self.assertFalse(ok)
        self.assertTrue(any("exit code 101" in f for f in failures), failures)

    def test_cli(self):
        with mock.patch.object(g, "run_honest", return_value=(True, [], {})) as r, mock.patch.object(g, "print_honest"):
            self.assertEqual(run_cli("--honest-fullscreen"), g.EXIT_REPORT_ONLY)
            self.assertFalse(r.call_args.kwargs["enforce"])
            self.assertEqual(
                run_cli("--honest-fullscreen", "--fps120", "--vanilla", "--vsync", "--refresh-hz", "60"), 0
            )
            kw = r.call_args.kwargs
            self.assertTrue(kw["enforce"] and kw["vanilla"] and kw["vsync"])
            self.assertEqual((kw["refresh_hz"], kw["warmup_s"], kw["city_index"]), (60.0, 10.0, 21))
        for argv in (("--megacity",), ("--giant",), ("--free3d",), ("--sim",), ("--live",)):
            self.assertEqual(run_cli("--honest-fullscreen", *argv), 2, argv)
        self.assertEqual(run_cli("--raw-csv", "x.csv"), 2)
        self.assertEqual(run_cli("--honest-fullscreen", "--raw-csv", "x.csv"), 2)

    def test_cli_analyzes_saved_files_and_prints_the_row(self):
        log = self.tmp / "run.log"
        log.write_text(honest_log(), encoding="utf-8")
        csv = self.write(csv_rows(bimodal_intervals() * 10))  # 62.8 s: past the 60 s minimum
        with mock.patch("builtins.print") as out:
            code = run_cli("--honest-fullscreen", "--analyze-log", str(log), "--raw-csv", str(csv), "--warmup", "6")
        text = "\n".join(str(c.args[0]) for c in out.call_args_list)
        self.assertEqual(code, g.EXIT_REPORT_ONLY, text)
        for needle in ("presented FPS", "4112x2580", "Immediate", "render scale 2x", "cpu_headroom_ms", "120 Hz"):
            self.assertIn(needle, text)


class Fps120Label(unittest.TestCase):
    def test_output_says_cpu_headroom_not_presented_fps(self):
        text = "[t=  1.00] avenue: city view up\ncity-input step idle\n" + "\n".join([FRAME] * 4)
        for live, needle in ((False, "CPU headroom (hidden, not presented FPS)"),
                             (True, "CPU headroom (not presented FPS)")):
            ok, failures, metrics = g.analyze_fps120(text, live=live)
            with mock.patch("builtins.print") as out:
                g.print_fps120(ok, failures, metrics)
            printed = "\n".join(str(c.args[0]) for c in out.call_args_list)
            self.assertIn(needle, printed)
            self.assertNotIn("fps=", printed)

    def test_scenario_tables_say_their_fps_is_not_presented(self):
        phases = g.parse_frame_log(free3d_log())["phases"]
        for show in (g.print_megacity, g.print_free3d):
            with mock.patch("builtins.print") as out:
                show(True, [], {"phases": phases, "enforce": True})
            printed = "\n".join(str(c.args[0]) for c in out.call_args_list)
            self.assertIn("CPU headroom", printed)
            self.assertIn("not presented FPS", printed)


if __name__ == "__main__":
    unittest.main()


def game_line(tick_p50: float, mods: tuple[float, int] | None = None, frames: int = 600) -> str:
    """A `frame-log game` line as the game writes it, with the `mods` field when `mods` is given."""
    field = f"; mods {mods[0]:.3f} ms x{mods[1]}" if mods is not None else ""
    return (
        f"avenue: frame-log game [x] decoupled period 8 ms scale 1 frames {frames} fps 120.0 interval p50 8.33 "
        f"p99 8.60 max 9.00 ms; tick p50 {tick_p50:.2f} p99 3.00 ms; pacing-wait p50 6.00 p99 7.00 ms; stage 0.100 "
        f"ms x600; commit 0.050 ms x600; ui 3 KB/frame{field}; phases sim-slice 1.000 ms x600, ui-paint 0.200 ms x600"
    )


def ab_present_line(frames: int, skipped: int) -> str:
    return (
        f"avenue: frame-log present frames {frames} fps 120.0 interval p50 8.33 p99 8.60 max 9.00 ms; "
        f"present-call p50 0.1 p99 0.2; skipped {skipped}"
    )


def ab_log(tick_p50: float, mods: tuple[float, int] | None, blocks: int = 3, presents: list[str] | None = None) -> str:
    """A run log: the city view, a warm-up block that must be dropped (huge numbers), then `blocks` steady blocks."""
    lines = ["[t=  1.00] avenue: entered city 21", game_line(99.0, (9.0, 999) if mods else None)]
    lines += [game_line(tick_p50, mods) for _ in range(blocks)]
    lines += presents or []
    return "\n".join(lines) + "\n"


def quiet_stderr():
    return contextlib.redirect_stderr(io.StringIO())


class WasmModsParse(unittest.TestCase):
    def test_mods_field_is_parsed_from_the_game_line(self):
        self.assertEqual(g.parse_mods_field(game_line(2.0, (0.012, 345))), (0.012, 345))
        self.assertEqual(
            g.parse_mods_field("KB/frame; render-thread busy 1.0 ms/frame, queue 1; mods 1.250 ms x7"), (1.25, 7)
        )
        self.assertIsNone(g.parse_mods_field(game_line(2.0)))
        self.assertIsNone(g.parse_mods_field("phases mods-ish 0.5 ms x3"))

    def test_the_game_regex_still_matches_with_the_mods_field(self):
        m = g.RE_GAME.search(game_line(2.5, (0.01, 3)))
        self.assertIsNotNone(m)
        self.assertEqual(float(m.group(6)), 2.5)
        self.assertTrue(m.group(10).startswith("sim-slice"), "the mods field sits before the phases")

    def test_summary_drops_warmup_and_pre_city_blocks(self):
        text = game_line(50.0, (5.0, 5)) + "\n" + ab_log(2.0, (0.02, 40), blocks=2)
        s = g.wasm_mods_run_summary(text)
        self.assertEqual((s["blocks"], s["frames"], s["mods_blocks"], s["mod_calls"]), (2, 1200, 2, 80))
        self.assertAlmostEqual(s["tick_p50_ms"], 2.0)
        self.assertAlmostEqual(s["mod_p50_ms"], 0.02)
        self.assertAlmostEqual(s["interval_p50_ms"], 8.33)
        self.assertIsNone(s["skipped"])
        self.assertIsNone(s["skipped_fraction"])

    def test_mod_p50_is_frame_weighted(self):
        lines = ["avenue: entered city 21", game_line(2.0, (9.0, 1)), game_line(2.0, (0.01, 1), frames=900),
                 game_line(2.0, (0.30, 1), frames=100)]
        self.assertAlmostEqual(g.wasm_mods_run_summary("\n".join(lines))["mod_p50_ms"], 0.01)


class WasmModsAB(unittest.TestCase):
    def test_pass_under_the_limit(self):
        ok, failures, m = g.evaluate_wasm_mods_ab(ab_log(2.00, (0.0, 0)), ab_log(2.03, (0.012, 120)))
        self.assertTrue(ok, failures)
        self.assertAlmostEqual(m["mod_p50_ms"], 0.012)
        self.assertAlmostEqual(m["delta_p50_ms"], 0.03)
        self.assertEqual(m["max_overhead_ms"], 0.05)

    def test_mod_time_at_the_limit_fails(self):
        ok, failures, _ = g.evaluate_wasm_mods_ab(ab_log(2.0, None), ab_log(2.0, (0.05, 120)))
        self.assertFalse(ok)
        self.assertTrue(any("mods p50 0.050" in f for f in failures), failures)
        ok, _, _ = g.evaluate_wasm_mods_ab(ab_log(2.0, None), ab_log(2.0, (0.049, 120)))
        self.assertTrue(ok)

    def test_tick_delta_at_the_limit_fails(self):
        ok, failures, m = g.evaluate_wasm_mods_ab(ab_log(2.0, None), ab_log(2.05, (0.001, 10)))
        self.assertFalse(ok)
        self.assertAlmostEqual(m["delta_p50_ms"], 0.05)
        self.assertTrue(any("tick p50 delta +0.050" in f for f in failures), failures)
        ok, failures, m = g.evaluate_wasm_mods_ab(ab_log(2.0, None), ab_log(2.04, (0.001, 10)))
        self.assertTrue(ok, failures)
        ok, failures, m = g.evaluate_wasm_mods_ab(ab_log(2.0, None), ab_log(1.5, (0.001, 10)))
        self.assertTrue(ok, failures)
        self.assertLess(m["delta_p50_ms"], 0)

    def test_the_limit_is_configurable(self):
        ok, _, _ = g.evaluate_wasm_mods_ab(ab_log(2.0, None), ab_log(2.0, (0.03, 10)), max_overhead_ms=0.02)
        self.assertFalse(ok)

    def test_skipped_frames_above_half_a_percent_fail(self):
        presents = [ab_present_line(1000, 99), ab_present_line(1000, 5)]
        ok, failures, m = g.evaluate_wasm_mods_ab(ab_log(2.0, None), ab_log(2.0, (0.01, 9), presents=presents))
        self.assertTrue(ok, failures)
        self.assertAlmostEqual(m["modded"]["skipped_fraction"], 0.005)
        presents = [ab_present_line(1000, 0), ab_present_line(1000, 6)]
        ok, failures, _ = g.evaluate_wasm_mods_ab(ab_log(2.0, None), ab_log(2.0, (0.01, 9), presents=presents))
        self.assertFalse(ok)
        self.assertTrue(any("skipped 0.60%" in f for f in failures), failures)

    def test_runs_that_prove_nothing_fail(self):
        cases = [
            (ab_log(2.0, None), ab_log(2.0, None), "no `mods` field"),
            (ab_log(2.0, None), ab_log(2.0, (0.0, 0)), "made no mod call"),
            (ab_log(2.0, (0.01, 4)), ab_log(2.0, (0.01, 4)), "vanilla run called mods 12 times"),
            (ab_log(2.0, None), "avenue: region view\n" + game_line(2.0, (0.01, 3)), "modded run never entered"),
            (ab_log(2.0, None, blocks=0), ab_log(2.0, (0.01, 3)), "vanilla run has 0 steady-state frames"),
        ]
        for vanilla, modded, needle in cases:
            ok, failures, _ = g.evaluate_wasm_mods_ab(vanilla, modded)
            self.assertFalse(ok, needle)
            self.assertTrue(any(needle in f for f in failures), (needle, failures))


def make_citymod(folder: Path, mod_id: str, version: str = "1.2.3") -> Path:
    path = folder / f"{mod_id}.citymod"
    with zipfile.ZipFile(path, "w") as z:
        z.writestr("mod.toml", f'id = "{mod_id}"\nname = "{mod_id}"\nversion = "{version}"\nkind = "wasm"\n')
        z.writestr("mod.wasm", b"\0asm\1\0\0\0")
    return path


# The owner's data folder of a fake home, spelled in parts.
FAKE_DATA = Path("/Users/me") / "Library" / "Application Support"


class WasmModsIsolation(unittest.TestCase):
    def test_the_owners_settings_folder_is_refused(self):
        real = g.user_mod_settings_dir("darwin", Path("/Users/me"))
        self.assertEqual(real, FAKE_DATA / "sc4port" / "ModSettings")
        for bad in (real, real / "sub", real.parent, real.parent / "x" / ".." / "ModSettings"):
            with self.assertRaises(ValueError, msg=str(bad)):
                g.assert_isolated_settings(bad, real)
        g.assert_isolated_settings(Path("/tmp/orch/wasm_mods_ab/run-1/modded/ModSettings"), real)
        g.assert_isolated_settings(real.parent / "ModSettings-copy", real)

    def test_default_settings_folder_per_os(self):
        self.assertEqual(g.default_ab_root("darwin"), Path("/tmp/orch/wasm_mods_ab"))
        self.assertEqual(g.user_mod_settings_dir("win32", Path("C:/u"), {"APPDATA": "C:/u/AppData/Roaming"}),
                         Path("C:/u/AppData/Roaming/sc4port/ModSettings"))
        self.assertEqual(g.user_mod_settings_dir("linux", Path("/home/me"), {}),
                         Path("/home/me/.local/share/sc4port/ModSettings"))
        g.assert_isolated_settings(g.default_ab_root() / "x")

    def test_stage_copies_enables_and_trusts_every_package(self):
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp) / "src"
            src.mkdir()
            packages = [make_citymod(src, "alpha", "0.1.0"), make_citymod(src, "beta", "2.0.0")]
            env = {"AVENUE_MODS": "/owner/Mods", "AVENUE_MODS_SETTINGS": "/owner/ModSettings"}
            ids = g.stage_wasm_mods(env, Path(tmp) / "modded", packages)
            self.assertEqual(ids, ("alpha", "beta"))
            self.assertEqual(env["AVENUE_MODS"], str(Path(tmp) / "modded" / "Mods"))
            self.assertEqual(env["AVENUE_MODS_SETTINGS"], str(Path(tmp) / "modded" / "ModSettings"))
            self.assertEqual(sorted(p.name for p in (Path(tmp) / "modded" / "Mods").iterdir()),
                             ["alpha.citymod", "beta.citymod"])
            text = (Path(tmp) / "modded" / "ModSettings" / "choices.toml").read_text()
            self.assertIn('enabled = ["alpha", "beta"]', text)
            self.assertIn('trusted = ["alpha@0.1.0", "beta@2.0.0"]', text)

    def test_stage_refuses_the_owners_folder(self):
        with tempfile.TemporaryDirectory() as tmp:
            pkg = make_citymod(Path(tmp), "alpha")
            owner = Path(tmp) / "home" / "sc4port" / "ModSettings"
            with mock.patch.object(g, "user_mod_settings_dir", return_value=owner):
                with self.assertRaises(ValueError):
                    g.stage_wasm_mods({}, owner.parent, [pkg])
            self.assertFalse(owner.exists(), "nothing was written into the owner's folder")

    def test_a_package_without_identity_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            bad = Path(tmp) / "bad.citymod"
            with zipfile.ZipFile(bad, "w") as z:
                z.writestr("mod.toml", 'name = "x"\n')
            with self.assertRaises(ValueError):
                g.citymod_identity(bad)


class WasmModsRun(unittest.TestCase):
    def _run(self, logs: dict, code: int | None = None, **kw):
        seen = []

        def run_logged(env, log_path, timeout_s, **_):
            variant = log_path.stem
            record = dict(env)
            record["_choices"] = (Path(env["AVENUE_MODS_SETTINGS"]) / "choices.toml").read_text()
            record["_mods"] = sorted(p.name for p in Path(env["AVENUE_MODS"]).iterdir())
            seen.append((variant, record))
            log_path.write_text(logs[variant], encoding="utf-8")
            return code, False

        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp) / "pkgs"
            src.mkdir()
            make_citymod(src, "alpha")
            fake_bin = Path(tmp) / "avenue"
            fake_bin.write_text("")
            ab_root = Path(tmp) / "orch"
            with mock.patch.object(g, "BIN", fake_bin), mock.patch.object(g, "run_logged", run_logged), \
                    mock.patch.dict(g.os.environ, {"AVENUE_MODS_SETTINGS": "/owner/ModSettings",
                                                   "AVENUE_VANILLA": "1"}):
                result = g.run_wasm_mods_ab(src, seconds=5, ab_root=ab_root, **kw)
            leftovers = list(ab_root.rglob("*")) if ab_root.exists() else []
        return result, seen, leftovers, ab_root

    def test_ab_runs_vanilla_then_modded_in_isolated_folders(self):
        (ok, failures, metrics), seen, leftovers, ab_root = self._run(
            {"vanilla": ab_log(2.0, (0.0, 0)), "modded": ab_log(2.01, (0.01, 50))}
        )
        self.assertTrue(ok, failures)
        self.assertEqual([v for v, _ in seen], ["vanilla", "modded"])
        vanilla, modded = seen[0][1], seen[1][1]
        for env in (vanilla, modded):
            self.assertIn(ab_root, Path(env["AVENUE_MODS_SETTINGS"]).parents)
            self.assertIn(ab_root, Path(env["AVENUE_MODS"]).parents)
            self.assertNotIn("AVENUE_VANILLA", env)
            self.assertEqual((env["AVENUE_FRAME_LOG"], env["AVENUE_BACKGROUND"], env["AVENUE_SECONDS"]), ("1", "1", "5"))
        self.assertNotEqual(vanilla["AVENUE_MODS_SETTINGS"], modded["AVENUE_MODS_SETTINGS"])
        self.assertIn("enabled = []", vanilla["_choices"])
        self.assertEqual(vanilla["_mods"], [])
        self.assertIn('enabled = ["alpha"]', modded["_choices"])
        self.assertEqual(modded["_mods"], ["alpha.citymod"])
        self.assertEqual(metrics["mods"], ["alpha"])
        self.assertEqual(leftovers, [], "the run's folders are removed")

    def test_overhead_or_crash_fails_the_run(self):
        (ok, failures, _), *_ = self._run({"vanilla": ab_log(2.0, None), "modded": ab_log(2.2, (0.09, 50))})
        self.assertFalse(ok)
        self.assertEqual(len(failures), 2, failures)
        (ok, failures, _), *_ = self._run({"vanilla": ab_log(2.0, None), "modded": ab_log(2.0, (0.01, 5))}, code=101)
        self.assertFalse(ok)
        self.assertTrue(any(f.startswith("vanilla: ") and "exit code 101" in f for f in failures), failures)

    def test_no_package_or_binary_fails_without_running(self):
        with tempfile.TemporaryDirectory() as tmp:
            fake_bin = Path(tmp) / "avenue"
            fake_bin.write_text("")
            with mock.patch.object(g, "BIN", fake_bin), mock.patch.object(g, "run_logged") as r:
                ok, failures, _ = g.run_wasm_mods_ab(Path(tmp), ab_root=Path(tmp) / "orch")
            r.assert_not_called()
            self.assertFalse(ok)
            self.assertIn("No .citymod", failures[0])
            with mock.patch.object(g, "BIN", Path(tmp) / "missing"):
                ok, failures, _ = g.run_wasm_mods_ab(Path(tmp))
            self.assertIn("Release binary not found", failures[0])


class WasmModsCli(unittest.TestCase):
    def test_run_flags_reach_the_runner(self):
        with mock.patch.object(g, "run_wasm_mods_ab", return_value=(True, [], {})) as r, \
                mock.patch.object(g, "print_wasm_mods_ab"):
            self.assertEqual(run_cli("--wasm-mods", "--wasm-mods-dir", "/x/pkgs", "--max-mod-overhead-ms", "0.04",
                                     "--ab-root", "/tmp/orch/ab"), 0)
            self.assertEqual(r.call_args.args[0], Path("/x/pkgs"))
            kw = r.call_args.kwargs
            self.assertEqual((kw["max_overhead_ms"], kw["ab_root"], kw["seconds"]), (0.04, Path("/tmp/orch/ab"), 60))
        with mock.patch.object(g, "run_wasm_mods_ab", return_value=(False, ["x"], {})), \
                mock.patch.object(g, "print_wasm_mods_ab"):
            self.assertEqual(run_cli("--wasm-mods", "--wasm-mods-dir", "/x"), 1)

    def test_bad_combinations_are_rejected(self):
        with quiet_stderr():
            self.assertEqual(run_cli("--wasm-mods"), 2)
            self.assertEqual(run_cli("--wasm-mods", "--wasm-mods-dir", "/x", "--megacity"), 2)
            self.assertEqual(run_cli("--wasm-mods", "--wasm-mods-dir", "/x", "--vanilla"), 2)
            self.assertEqual(run_cli("--wasm-mods", "--wasm-mods-dir", "/x", "--max-mod-overhead-ms", "0"), 2)
            self.assertEqual(run_cli("--wasm-mods-dir", "/x"), 2)
            self.assertEqual(run_cli("--wasm-mods", "--analyze-log", "/x.log"), 2)

    def test_saved_logs_are_analyzed_and_printed_as_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            vanilla, modded = Path(tmp) / "v.log", Path(tmp) / "m.log"
            vanilla.write_text(ab_log(2.0, None))
            modded.write_text(ab_log(2.01, (0.02, 30)))
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                code = run_cli("--wasm-mods", "--analyze-log", str(modded), "--vanilla-log", str(vanilla))
            self.assertEqual(code, 0)
            text = out.getvalue()
            report = json.loads(text[: text.index("=== [")])
            self.assertTrue(report["ok"])
            self.assertAlmostEqual(report["mod_p50_ms"], 0.02)
            self.assertIn("=== [PASS] WASM mods A/B overhead", text)
            modded.write_text(ab_log(2.0, (0.06, 30)))
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(run_cli("--wasm-mods", "--analyze-log", str(modded), "--vanilla-log", str(vanilla)), 1)
