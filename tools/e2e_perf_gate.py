#!/usr/bin/env python3
"""End-to-End Performance & Regression Gate for Avenue (avenue).

Runs the real `--release` binary on Big City Tutorial (4.7 MB, city 21) with
`AVENUE_FRAME_LOG=1` and asserts hard SLAs for:
  - Steady-state frame pacing / FPS
  - Multi-zoom VRAM cache return-zoom hits and latency
  - Zero multi-frame retained-scene re-capture storms (Classic & 3D/ModernCamera)
  - Bounded per-slot VRAM size
  - Clean resident-zoom swaps: between `zoom-commit skipped` and `zoom-swap done` no
    `draw3d-spike`, and the `zoom-swap done` line reports `partial_updates=0 dirty_rects=0`
    (the replayed scene is never partially redrawn from the half-swapped grid)
  - No `frame-spike` above 35 ms once a zoom has settled (after `zoom-swap done`, until the
    next zoom)

`--sim` runs the same zoom cycles twice with the simulation at speed 3, so the day/night
clock and the automata run while zooming: a day/night step that wipes the resident zoom
scenes shows up as missing return-zoom hits or major re-captures, an automata O(n^2) tick
as a settled frame spike.

`--fps120` is the Tier A hidden CPU benchmark of the 120 FPS goal: a decoupled 120 Hz run
(`AVENUE_FPS_DECOUPLE=1 AVENUE_VSYNC=0 AVENUE_MAX_FPS=120`, hidden, muted) that reads the
game thread's `frame-log game` lines and asserts the "game-thread CPU tick" p50/p99 against the
8.33 ms frame budget, printing the phase breakdown. That tick is the game thread's own CPU time
to build a frame: it is NOT the time the GPU takes to render and present it, so a passing tick
never means the player sees 120 FPS. The report therefore also prints the end-to-end frame
interval p50/p99, the game-loop rate and the skipped frames, aggregated over ALL steady-state
`frame-log game` blocks (the first warm-up block is dropped) of at least `MIN_FRAMES` frames,
and fails when the city view was never entered. Every number of that report except the `presented`
line is CPU headroom, not presented FPS.

`--honest-fullscreen` is the only mode whose headline is the FPS a player gets. It launches the release
binary the way a player does (`-f`, a visible window, the display's render scale; never
`AVENUE_BACKGROUND`, `AVENUE_AUTOMATED`, `AVENUE_FPS_DECOUPLE` or `SC4TEST_*`) on a paused city and reads
the present thread's per-frame CSV (`AVENUE_FRAME_LOG_RAW`): whole-window average FPS, interval
percentiles, missed refreshes and skipped frames, plus the binary's SHA-256, present mode, surface size
and render scale. A run with more than 0.5% skipped frames, under 60 s measured or without that metadata
is invalid. Game-thread numbers are shown as `cpu_headroom_ms` only. Do not touch the window. Without
`--fps120` it only reports; with it the limits of `honest_limits(--refresh-hz)` are enforced.
`--honest-fullscreen --analyze-log <log> [--raw-csv <csv>]` analyzes a saved run.

Exit codes: 0 = every enforced limit held, 1 = a failure, and exit code 3 = report-only run (`--megacity`, `--giant`,
`--free3d` or `--honest-fullscreen` without `--fps120`) that passed but enforced nothing; add `--fps120` to gate.

`--fps120 --live` runs the same benchmark WITHOUT `AVENUE_BACKGROUND=1`: a visible window with
the real render thread and compositor, the honest live-play number (do not touch the window).

`--megacity` benchmarks a big modded city (default: "Swan's Pool" of the Serpent Empire region with
its plugin folder). It builds a throw-away `AVENUE_DOCUMENTS` (the region is copied, the plugins folder
is linked), finds the city by name with `AVENUE_LIST_CITIES=1`, drives idle / pan / zoom / simulation
phases and measures the real frame intervals of the `AVENUE_FRAME_LOG=1` lines. With `--fps120` the
120 FPS limits (`MEGACITY_LIMITS`) are enforced; without it the run only reports, and fails on a
panic, a crash or an unfinished run. `--megacity --live` uses a visible window with `AVENUE_VSYNC=1`
and no frame cap.

Frame-log blocks cover 600 frames, so a block is credited to a phase only through the scripted input
steps logged while it ran; `frame-spike` and `retained-scene capture` lines are credited one by one.

`--free3d` benchmarks the free 3D camera (`mods/camera_3d`, enabled and trusted in a throw-away mods
settings folder; add `--with-horizon` for `endless_horizon` too) on Big City Tutorial: idle, then
continuous orbit (rotate + right drag), pan (scroll + right click) and zoom. It reports the idle / orbit /
pan interval p50, p99 and fps, plus the `retained-replay` counters (shadow passes skipped, casters culled,
chunks and tiles culled). Without `--fps120` it only reports; with it `FREE3D_LIMITS` are enforced.

`--giant` runs the megacity flow on a 512x512 Giant City region with `mods/giant_city` enabled and
trusted (`--region-dir`, `--city-name`): load time, idle, pan and Speed 3 simulation fps. With `--fps120`
the `GIANT_LIMITS` (megacity limits with a longer load budget) are enforced.

`--vanilla` (with any run above or the plain gates) sets `AVENUE_VANILLA=1`, passes `--vanilla` to avenue
and leaves every Avenue mod off, so the same command can be run with and without it for an A/B comparison.

`--wasm-mods --wasm-mods-dir <dir>` is the WASM mod overhead A/B: the same hidden decoupled 120 Hz run on
Big City Tutorial twice, first vanilla (no mod on), then with every `.citymod` of `<dir>` copied into an isolated
mods folder and enabled. Both runs get their own `AVENUE_MODS` / `AVENUE_MODS_SETTINGS` under
`/tmp/orch/wasm_mods_ab/` (`--ab-root`), never the owner's ModSettings. It reads the `mods <ms> ms x<calls>` field
of each `frame-log game` line and fails when the mods' own time p50 or the game-thread tick p50 delta (modded minus
vanilla) reaches `--max-mod-overhead-ms` (0.05 ms per frame), or when more than 0.5% of the modded run's presented
frames were skipped. `--wasm-mods --analyze-log <modded.log> --vanilla-log <vanilla.log>` checks two saved logs.

Can also analyze any saved `AVENUE_FRAME_LOG=1` session log via `--analyze-log <path>` (with
`--fps120` and/or `--megacity`). Load times need the `[t=<seconds>]` line prefix the runner writes.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import zipfile
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def resolve_bin(platform: str = sys.platform, root: Path = ROOT) -> Path:
    """The release binary: `avenue.exe` on Windows, `avenue` elsewhere."""
    return root / "target" / "release" / ("avenue.exe" if platform == "win32" else "avenue")


BIN = resolve_bin()

RE_CAPTURE = re.compile(
    r"retained-capture ok=(\w+) reason=(\S+) slot=(0x[0-9a-f]+) draws=(\d+) bytes=([\d.]+)MB slots=(\d+) total_mb=([\d.]+)"
)
RE_SCENE_CAP = re.compile(
    r"retained-scene capture ([\d.]+) ms ok=(\w+) slot=(0x[0-9a-f]+) major=(\w+) minor=(\w+) moving=(\w+)"
)
# The `retained-replay` summary line. Every field after `draws` is optional so that logs of older binaries
# (`draws=N slot=`), of the chunk-culling binary (`draws=N chunks=N culled=N slot=`) and of the current one
# (`... slot=0x.. slots=N total_mb=F replayed=N tiles=N tiles_culled=N tiles_inside=N shadow_skipped=N
# casters_culled=N`) all parse. The counters of the newest fields describe the last replay of the window.
RE_REPLAY = re.compile(
    r"retained-replay hits=(?P<hits>\d+) avg=(?P<avg>[\d.]+)ms draws=(?P<draws>\d+)"
    r"(?: chunks=(?P<chunks>\d+) culled=(?P<culled>\d+))?"
    r" slot=(?P<slot>0x[0-9a-f]+)"
    r"(?: slots=(?P<slots>\d+) total_mb=(?P<total_mb>[\d.]+) replayed=(?P<replayed>\d+)"
    r" tiles=(?P<tiles>\d+) tiles_culled=(?P<tiles_culled>\d+)(?: tiles_inside=(?P<tiles_inside>\d+))?"
    r" shadow_skipped=(?P<shadow_skipped>\d+) casters_culled=(?P<casters_culled>\d+))?"
)
REPLAY_COUNTERS = (
    "draws", "chunks", "culled", "tiles", "tiles_culled", "shadow_skipped", "casters_culled",
)


def parse_replay(line: str) -> dict | None:
    """The fields of a `retained-replay` line as numbers (`avg` a float, `slot` a string); a field the
    binary did not log is `None`. `None` when the line is no such summary."""
    m = RE_REPLAY.search(line)
    if not m:
        return None
    out: dict = {
        k: (None if v is None else int(v)) for k, v in m.groupdict().items() if k not in ("avg", "slot", "total_mb")
    }
    out["avg"] = float(m.group("avg"))
    out["slot"] = m.group("slot")
    out["total_mb"] = None if m.group("total_mb") is None else float(m.group("total_mb"))
    return out


def summarize_replays(replays: list[dict]) -> dict | None:
    """Mean `avg` and mean of every counter over the summary lines that logged it (`None` if none did)."""
    if not replays:
        return None
    out: dict = {"lines": len(replays), "avg_ms": sum(r["avg"] for r in replays) / len(replays)}
    for key in REPLAY_COUNTERS:
        values = [r[key] for r in replays if r.get(key) is not None]
        out[key] = sum(values) / len(values) if values else None
    return out
RE_ZOOM_SKIP = re.compile(r"zoom-commit skipped z=(\d+) rot=(\d+)")
RE_ZOOM_COMMIT = re.compile(r"zoom-commit z=(\d+) rot=(\d+) cells=(\d+) offscreen=(\d+) built=(\d+) time=([\d.]+) ms")
RE_ZOOM_BREAK = re.compile(
    r"zoom-breakdown \[z=(\d+)\] post_view_zoom=([\d.]+)ms/\d+ model_maker=([\d.]+)ms/\d+.*?draw_static=([\d.]+)ms/\d+"
)
RE_SWAP_DONE = re.compile(
    r"zoom-swap done z=(\d+) rot=(\d+) \(vram scene kept\)"
    r"(?: partial_updates=(\d+) dirty_rects=(\d+)(?: terrain_suppressed=(\d+))?)?"
)
RE_FRAME_SPIKE = re.compile(r"frame-spike ([\d.]+) ms")
RE_DRAW3D_SPIKE = re.compile(
    r"draw3d-spike ([\d.]+) ms \(queue=([\d.]+) static=([\d.]+) rest=([\d.]+) full=(\w+) qlen=(\d+)\)"
)
RE_PRESENT = re.compile(
    r"frame-log present frames (\d+) fps ([\d.]+) interval p50 ([\d.]+) p99 ([\d.]+) max ([\d.]+) ms;.*?skipped (\d+)"
)
RE_GAME = re.compile(
    r"frame-log game \[[^\]]*\].*?frames (\d+) fps ([\d.]+) interval p50 ([\d.]+) p99 ([\d.]+) max ([\d.]+) ms; "
    r"tick p50 ([\d.]+) p99 ([\d.]+) ms; pacing-wait p50 ([\d.]+) p99 ([\d.]+) ms.*?phases (.*)$"
)

# The 120 FPS frame budget and the `--fps120` limits. The tick is the game thread's own CPU time per frame
# ("game-thread CPU tick"), not the rendered frame time: the end-to-end interval is reported next to it.
FPS120_BUDGET_MS = 1000.0 / 120.0
FPS120_LIMITS = {"tick_p50_ms": FPS120_BUDGET_MS, "tick_p99_ms": FPS120_BUDGET_MS * 1.5}
# A run shorter than this many steady-state frames (after the warm-up block is dropped) proves nothing.
MIN_FRAMES = 300
# Lines that prove the city view was entered (the benchmark must not measure the region screen or the menu).
RE_CITY_ENTERED = re.compile(r"city-input |zoom-commit |retained-capture |retained-scene |enter-city|entered city", re.I)


# Hard limits of the swap / settle assertions (overridable from the command line).
LIMITS = {
    # A `frame-spike` once a zoom has settled.
    "settled_frame_spike_ms": 35.0,
    # `draw3d-spike` lines between `zoom-commit skipped` and `zoom-swap done`.
    "swap_draw3d_spikes": 0,
    # `partial_updates` / `dirty_rects` of a `zoom-swap done` line.
    "swap_partial_updates": 0,
    "swap_dirty_rects": 0,
    # Major re-captures of a slot captured before (day/night or a big edit wiped it).
    "major_recaptures": 0,
}


RE_PRESENT_CALL = re.compile(r"present-call p50 ([\d.]+) p99 ([\d.]+)")
RE_TIMESTAMP = re.compile(r"^\[t=\s*([\d.]+)\]")
RE_STEP = re.compile(r"city-input step (\S+)")
RE_STEP_STATE = re.compile(r"city-input (\d+) (\S+): .*?view target \(([^)]*)\)")
RE_SIM_DAY = re.compile(r"sim-log day (\d+)")
RE_ZOOM_READY = re.compile(r"zoom-ready .*?after=([\d.]+) ms path=(\S+)")
RE_PANIC = re.compile(r"panicked at|thread '[^']*' (?:\(\d+\) )?panicked|fatal runtime error")
RE_CITY_LIST = re.compile(r'avenue: city (\d+) at \(.*?Some\(\("((?:[^"\\]|\\.)*)", (true|false), ')

# `--megacity --fps120` limits. The interval limits apply to every steady block without a zoom step.
MEGACITY_LIMITS = {
    "load_s": 60.0,
    "interval_p50_ms": 8.40,
    "interval_p99_hidden_ms": 9.0,
    "interval_p99_live_ms": 8.60,
    "interval_max_ms": 16.7,
    "present_call_p99_ms": 1.0,
    "capture_spikes": 0,  # `retained-scene capture` over CAPTURE_SPIKE_MS while idle or panning
}
# `--giant`: the megacity limits with a longer load budget for a 512x512 city.
GIANT_LIMITS = {**MEGACITY_LIMITS, "load_s": 180.0}
# `--free3d --fps120`: interval limits of the idle and orbit phases (the pan phase is reported only).
FREE3D_LIMITS = {"interval_p50_ms": 8.40, "interval_p99_ms": 9.0, "interval_max_ms": 16.7}
FREE3D_REQUIRED = ("idle", "orbit")
CAPTURE_SPIKE_MS = 8.0
LONG_FRAME_MS = 33.0
MIN_PHASE_FRAMES = 300
# Phases a megacity run must have measured.
REQUIRED_PHASES = ("idle", "pan", "sim")
PHASE_ORDER = ("idle", "pan", "orbit", "sim", "mixed", "zoom")


def _step_kind(step: str) -> str:
    name = step.split("=")[0]
    if name in ("rdrag", "ldrag", "scroll", "rclick"):
        return "pan"
    if name in ("zoomin", "zoomout", "zoomkey", "wheel", "rotate", "rotatel"):
        return "zoom"
    return "idle"


def _free3d_step_kind(step: str) -> str:
    """`--free3d` phases: orbit (rotate + drags), pan (scroll, right click), zoom, else idle."""
    name = step.split("=")[0]
    if name in ("rotate", "rotatel", "rdrag", "ldrag"):
        return "orbit"
    if name in ("scroll", "rclick"):
        return "pan"
    return _step_kind(step)


def _new_phase() -> dict:
    return {"blocks": [], "present": [], "long_frames": 0, "capture_spikes": []}


def parse_frame_log(text: str, step_kind=None) -> dict:
    """Reads the real frame intervals of an `AVENUE_FRAME_LOG=1` log, split by phase.

    Everything before `city view up` is ignored. The first `frame-log game` block and the first
    `frame-log present` block after it are warm-up (they hold the load) and are dropped, as are the
    spikes and captures logged before the game warm-up block ends.

    A block is `zoom` when a zoom step ran in it, else the phase of its steps, else `mixed`. After a
    `speed3` step every non-zoom step is `sim`. Without scripted input everything is `idle`.
    `step_kind` maps a step to its phase (default `_step_kind`; `--free3d` passes `_free3d_step_kind`,
    which adds `orbit`).
    """
    step_kind = step_kind or _step_kind
    out = {
        "city_up": False,
        "load_s": None,
        "enter_to_up_s": None,
        "panics": [],
        "phases": defaultdict(_new_phase),
        "present": [],  # (frames, fps, interval p99, present-call p99)
        "zoom_ready_ms": [],
        "steps_run": 0,
        "last_state_step": 0,
        "sim_requested": False,
        "sim_advanced": False,
        "pan_requested": False,
        "pan_moved": False,
        "replays": [],  # parsed `retained-replay` lines after `city view up`
    }
    enter_t = None
    game_warm = present_warm = False
    sim = False
    current = "idle"
    game_kinds = {current}
    present_kinds = {current}
    last_target = None
    day_before_sim = None
    lines = text.splitlines()
    for number, line in enumerate(lines):
        stamp = RE_TIMESTAMP.match(line)
        if RE_PANIC.search(line):
            message = line.strip()
            if message.endswith(":") and number + 1 < len(lines):
                message += " " + lines[number + 1].strip()
            out["panics"].append(message[:240])
        if "avenue: entering city" in line and stamp:
            enter_t = float(stamp.group(1))
        if not out["city_up"]:
            if "avenue: city view up" in line:
                out["city_up"] = True
                if stamp:
                    out["load_s"] = float(stamp.group(1))
                    if enter_t is not None:
                        out["enter_to_up_s"] = out["load_s"] - enter_t
            continue

        if rp := parse_replay(line):
            out["replays"].append(rp)
            continue
        if m := RE_STEP.search(line):
            step = m.group(1)
            out["steps_run"] += 1
            if step == "speed3":
                sim = True
                out["sim_requested"] = True
            elif step == "pause":
                sim = False
            kind = step_kind(step)
            if kind == "pan":
                out["pan_requested"] = True
            current = "sim" if sim and kind != "zoom" else kind
            game_kinds.add(current)
            present_kinds.add(current)
            continue
        if m := RE_STEP_STATE.search(line):
            out["last_state_step"] = int(m.group(1))
            # The state line of step k shows the result of step k.
            if step_kind(m.group(2)) == "pan" and last_target not in (None, m.group(3)):
                out["pan_moved"] = True
            last_target = m.group(3)
            continue
        if m := RE_SIM_DAY.search(line):
            day = int(m.group(1))
            if not sim or day_before_sim is None:
                day_before_sim = day
            elif day > day_before_sim:
                out["sim_advanced"] = True
            continue

        if m := RE_GAME.search(line):
            if game_warm:
                kinds = game_kinds
                phase = "zoom" if "zoom" in kinds else (next(iter(kinds)) if len(kinds) == 1 else "mixed")
                out["phases"][phase]["blocks"].append(
                    # frames, fps, p50, p99, max
                    (int(m.group(1)), float(m.group(2)), float(m.group(3)), float(m.group(4)), float(m.group(5)))
                )
            game_warm = True
            game_kinds = {current}
        elif m := RE_PRESENT.search(line):
            call = RE_PRESENT_CALL.search(line)
            if present_warm and call:
                entry = (int(m.group(1)), float(m.group(2)), float(m.group(4)), float(call.group(2)))
                out["present"].append(entry)
                kinds = present_kinds
                phase = "zoom" if "zoom" in kinds else (next(iter(kinds)) if len(kinds) == 1 else "mixed")
                out["phases"][phase]["present"].append(entry)
            present_warm = True
            present_kinds = {current}
        elif not game_warm:
            continue
        elif m := RE_FRAME_SPIKE.search(line):
            if float(m.group(1)) > LONG_FRAME_MS:
                out["phases"][current]["long_frames"] += 1
        elif m := RE_SCENE_CAP.search(line):
            if float(m.group(1)) > CAPTURE_SPIKE_MS:
                out["phases"][current]["capture_spikes"].append(float(m.group(1)))
        elif m := RE_ZOOM_READY.search(line):
            out["zoom_ready_ms"].append(float(m.group(1)))
    out["phases"] = dict(out["phases"])
    return out


def interval_summary(blocks: list[tuple]) -> dict | None:
    """Aggregates `(frames, fps, p50, p99, max)` blocks: weighted median p50, worst p99 and max, and
    the effective FPS (all frames over all the time they took)."""
    if not blocks:
        return None
    frames = sum(b[0] for b in blocks)
    seconds = sum(b[0] / b[1] for b in blocks if b[1] > 0)
    return {
        "frames": frames,
        "fps": frames / seconds if seconds else 0.0,
        "p50": _weighted_percentile([(b[0], b[2]) for b in blocks], 50),
        "p99": max(b[3] for b in blocks),
        "max": max(b[4] for b in blocks),
    }


def analyze_megacity(
    text: str,
    *,
    live: bool = False,
    enforce: bool = True,
    expected_steps: int | None = None,
    limits: dict | None = None,
) -> tuple[bool, list[str], dict]:
    """Checks a megacity log. `enforce` applies the 120 FPS limits; panics and a city that never came
    up (or an unfinished input script) always fail."""
    lim = limits or MEGACITY_LIMITS
    log = parse_frame_log(text)
    metrics = {**log, "live": live, "enforce": enforce}
    failures: list[str] = []
    if log["panics"]:
        failures.append(f"{len(log['panics'])} panic line(s); first: {log['panics'][0]}")
    if not log["city_up"]:
        failures.append("The city view never came up (no `city view up` line)")
        return False, failures, metrics
    if expected_steps is not None and log["last_state_step"] < expected_steps:
        failures.append(f"Input script unfinished: step {log['last_state_step']} of {expected_steps}")
    if not enforce:
        return not failures, failures, metrics

    if log["load_s"] is None:
        failures.append("Load time unknown: the log has no `[t=...]` timestamps")
    elif log["load_s"] > lim["load_s"]:
        failures.append(f"Load to `city view up` {log['load_s']:.1f} s > {lim['load_s']:.0f} s")

    p99_limit = lim["interval_p99_live_ms" if live else "interval_p99_hidden_ms"]
    for name in PHASE_ORDER:
        phase = log["phases"].get(name, _new_phase())
        summary = interval_summary(phase["blocks"])
        if name in REQUIRED_PHASES:
            frames = summary["frames"] if summary else 0
            if frames < MIN_PHASE_FRAMES:
                failures.append(f"{name}: only {frames} steady frames (need >= {MIN_PHASE_FRAMES})")
        if summary and name != "zoom":
            for key, limit in (("p50", lim["interval_p50_ms"]), ("p99", p99_limit), ("max", lim["interval_max_ms"])):
                if summary[key] > limit:
                    failures.append(f"{name}: interval {key} {summary[key]:.2f} ms > {limit:.2f} ms")

    spikes = [ms for name in ("idle", "pan") for ms in log["phases"].get(name, _new_phase())["capture_spikes"]]
    if len(spikes) > lim["capture_spikes"]:
        failures.append(
            f"{len(spikes)} retained-scene capture(s) > {CAPTURE_SPIKE_MS:.0f} ms during idle/pan "
            f"(worst {max(spikes):.1f} ms)"
        )
    if not log["present"] and not live:
        # A hidden run never shows a swapchain frame, so the app logs no `frame-log present` block.
        metrics["present99"] = "n/a (hidden)"
    elif not log["present"]:
        failures.append("No steady `frame-log present` block: the present-call p99 cannot be checked")
    else:
        worst = max(e[3] for e in log["present"])
        if worst > lim["present_call_p99_ms"]:
            failures.append(f"present-call p99 {worst:.2f} ms > {lim['present_call_p99_ms']:.2f} ms")
    # Guards against a vacuous pass: input that was ignored, or a simulation that never ran.
    if log["pan_requested"] and not log["pan_moved"]:
        failures.append("Pan input was ignored: the view target never moved")
    if not log["sim_requested"]:
        failures.append("The simulation phase never started (no `speed3` step)")
    elif not log["sim_advanced"]:
        failures.append("The simulation never advanced after `speed3` (paused, or a modal pop-up)")
    return not failures, failures, metrics


GAME_FPS_NOTE = "  NOTE: the fps column is the game-thread loop rate: CPU headroom, not presented FPS"


def print_megacity(ok: bool, failures: list[str], metrics: dict) -> None:
    kind = "LIVE, vsync" if metrics.get("live") else "hidden"
    if metrics.get("vanilla"):
        kind += ", VANILLA"
    gate = "120 FPS limits" if metrics.get("enforce") else "report only; add --fps120 to enforce the limits"
    print(f"=== [{'PASS' if ok else 'FAIL'}] {metrics.get('label', 'Megacity')} ({kind}; {gate}) ===")
    load, enter = metrics.get("load_s"), metrics.get("enter_to_up_s")
    load_text = f"{load:.1f} s" if load is not None else "n/a"
    enter_text = f" ({enter:.1f} s after `entering city`)" if enter is not None else ""
    print(f"  load to city view up: {load_text}{enter_text}; panics: {len(metrics.get('panics', []))}")
    print(GAME_FPS_NOTE)
    print(
        f"  {'phase':<6} {'frames':>7} {'fps':>7} {'p50':>8} {'p99':>8} {'max':>9} "
        f"{'present99':>9} {'capt>8ms':>8} {'>33ms':>6}"
    )
    for name in PHASE_ORDER:
        phase = metrics.get("phases", {}).get(name)
        if not phase:
            continue
        s = interval_summary(phase["blocks"])
        cols = (
            f"{s['frames']:>7} {s['fps']:>7.1f} {s['p50']:>8.2f} {s['p99']:>8.2f} {s['max']:>9.2f}"
            if s
            else f"{0:>7} {'-':>7} {'-':>8} {'-':>8} {'-':>9}"
        )
        present = f"{max(e[3] for e in phase['present']):.2f}" if phase["present"] else "-"
        # Spikes and captures are credited line by line to a real phase, never to `mixed` blocks.
        captures, long_frames = ("-", "-") if name == "mixed" else (len(phase["capture_spikes"]), phase["long_frames"])
        print(f"  {name:<6} {cols} {present:>9} {captures:>8} {long_frames:>6}")
    if metrics.get("present99"):
        print(f"  present-call p99: {metrics['present99']}")
    if metrics.get("present"):
        print(f"  present-call p99, worst of all steady blocks: {max(e[3] for e in metrics['present']):.2f} ms")
    zoom = sorted(metrics.get("zoom_ready_ms", []))
    if zoom:
        print(f"  time to show a new zoom (not gated): p50={zoom[len(zoom) // 2]:.1f} max={zoom[-1]:.1f} ms")
    for f in failures:
        print(f"  [FAIL] {f}")


def megacity_steps() -> str:
    """The scripted input. Each step lasts 20 frames. The first click gives the view the focus (pans
    are ignored without it); `idle` and `simidle` are no-ops. The first idle stretch is long because
    part of it falls into the warm-up block."""
    pairs = ["rclick=200:384", "rclick=824:384"]
    steps = ["lclick=390:220", *["idle"] * 90, "zoomin", *["idle"] * 45]
    steps += [*["rdrag"] * 45, *["scroll"] * 30, *pairs * 20]
    steps += ["zoomin", *["idle"] * 30, *pairs * 15]
    steps += ["speed3", *["simidle"] * 60, *pairs * 20]
    steps += ["zoomout", "zoomin"] * 15
    return ",".join(steps)


def _stop(proc: subprocess.Popen) -> None:
    """Ends a game process this script started."""
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


def run_logged(
    env: dict,
    log_path: Path,
    timeout_s: float,
    *,
    stop_re: re.Pattern | None = None,
    settle_s: float = 0.0,
    extra_args: tuple[str, ...] = (),
) -> tuple[int | None, bool]:
    """Runs the game, writing each output line with its `[t=<seconds>]` arrival time.

    Ends when the game exits, `settle_s` after a line matches `stop_re`, or after `timeout_s`.
    Returns the exit code if the game ended by itself (else None) and whether `stop_re` matched.
    """
    matched = threading.Event()
    with open(log_path, "w", encoding="utf-8") as lf:
        t0 = time.monotonic()
        proc = subprocess.Popen(
            [str(BIN), "-intro:off", "-f", *extra_args],
            cwd=str(ROOT),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
        )

        def pump() -> None:
            for raw in proc.stdout:
                line = raw.decode("utf-8", "replace").rstrip("\r\n")
                lf.write(f"[t={time.monotonic() - t0:8.2f}] {line}\n")
                if stop_re is not None and stop_re.search(line):
                    matched.set()

        reader = threading.Thread(target=pump, daemon=True)
        reader.start()
        code = None
        stop_at = None
        try:
            while time.monotonic() - t0 < timeout_s:
                code = proc.poll()
                if code is not None:
                    break
                if matched.is_set():
                    stop_at = stop_at or time.monotonic() + settle_s
                    if time.monotonic() >= stop_at:
                        break
                time.sleep(0.2)
        finally:
            _stop(proc)
            reader.join(timeout=10)
    return code, matched.is_set()


def mod_version(mod_id: str) -> str:
    """The version from a packaged `<id>.citymod` in `AVENUE_OFFICIAL_WASM_DIST` (if present), else `"0.1.0"`."""
    dist = os.environ.get("AVENUE_OFFICIAL_WASM_DIST")
    if dist:
        pkg = Path(dist) / f"{mod_id}.citymod"
        if pkg.is_file():
            with zipfile.ZipFile(pkg) as zf:
                text = zf.read("mod.toml").decode("utf-8")
            m = re.search(r'^version\s*=\s*"([^"]+)"', text, re.M)
            if m:
                return m.group(1)
    return "0.1.0"


def choices_toml(mod_ids: tuple[str, ...], versions: dict[str, str] | None = None) -> str:
    """The `choices.toml` text that enables and trusts `mod_ids` (nothing on for an empty tuple)."""
    versions = versions or {}
    enabled = ", ".join(f'"{i}"' for i in mod_ids)
    trusted = ", ".join(f'"{i}@{versions.get(i) or mod_version(i)}"' for i in mod_ids)
    return f"enabled = [{enabled}]\ntrusted = [{trusted}]\n"


def isolate_mods(env: dict, root: Path, mod_ids: tuple[str, ...]) -> None:
    """Gives the run its own empty mods folder and a settings folder where exactly `mod_ids` are on, so the
    owner's mods never leak in and a vanilla run (no ids) really has every Avenue mod off. When `mod_ids` are
    requested and `AVENUE_OFFICIAL_WASM_DIST` holds matching `<id>.citymod` packages, copies them into `Mods/`."""
    mods_dir = root / "Mods"
    mods_dir.mkdir(parents=True, exist_ok=True)
    if mod_ids:
        dist = os.environ.get("AVENUE_OFFICIAL_WASM_DIST")
        if dist:
            dist_dir = Path(dist)
            for mod_id in mod_ids:
                pkg = dist_dir / f"{mod_id}.citymod"
                if pkg.is_file():
                    shutil.copyfile(pkg, mods_dir / pkg.name)
    (root / "ModSettings").mkdir(parents=True, exist_ok=True)
    (root / "ModSettings" / "choices.toml").write_text(choices_toml(mod_ids), encoding="utf-8")
    env["AVENUE_MODS"] = str(mods_dir)
    env["AVENUE_MODS_SETTINGS"] = str(root / "ModSettings")


def apply_vanilla(env: dict, vanilla: bool) -> tuple[str, ...]:
    """`--vanilla`: sets `AVENUE_VANILLA=1` and returns the `--vanilla` argument for avenue ((), when off)."""
    env.pop("AVENUE_VANILLA", None)
    if not vanilla:
        return ()
    env["AVENUE_VANILLA"] = "1"
    return ("--vanilla",)


def _link_dir(source: Path, link: Path) -> str:
    """Makes `link` show the folder `source`: a symlink, else (Windows without the symlink
    privilege) a directory junction, else a copy. Returns which one was made."""
    try:
        os.symlink(source, link, target_is_directory=True)
        return "symlink"
    except OSError:
        if sys.platform != "win32":
            raise
    junction = subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(source)], capture_output=True)
    if junction.returncode == 0:
        return "junction"
    shutil.copytree(source, link)
    return "copy"


def _unlink_dir(link: Path, kind: str) -> None:
    """Removes a link made by `_link_dir` without ever touching the folder it points to."""
    if kind == "symlink":
        link.unlink()
    elif kind == "junction":
        os.rmdir(link)


def parse_city_list(text: str) -> list[tuple[int, str, bool]]:
    """`(index, name, established)` of the `AVENUE_LIST_CITIES=1` lines."""
    return [
        (int(m.group(1)), re.sub(r"\\(.)", r"\1", m.group(2)), m.group(3) == "true")
        for m in RE_CITY_LIST.finditer(text)
    ]


def find_city(cities: list[tuple[int, str, bool]], name: str) -> int | None:
    """Case-insensitive substring match; an exact name wins, then an established city."""
    wanted = name.casefold()
    matches = [c for c in cities if wanted in c[1].casefold()]
    matches.sort(key=lambda c: (c[1].casefold() != wanted, not c[2], c[0]))
    return matches[0][0] if matches else None


def _list_cities(env: dict, regions: Path, region_name: str, log_path: Path) -> str:
    """Lists the cities of the copied region. A first start may add the game's default regions to the
    user folder: they are removed from the throw-away copy and the list is taken again."""
    list_env = {**env, "AVENUE_BACKGROUND": "1", "AVENUE_LIST_CITIES": "1", "AVENUE_ENTER_CITY": "0"}
    list_env["AVENUE_SECONDS"] = "600"
    list_env.pop("AVENUE_CITY_INPUT", None)
    for _ in range(2):
        run_logged(list_env, log_path, 630, stop_re=re.compile(r"avenue: city 0 at "), settle_s=1.0)
        extra = [d for d in regions.iterdir() if d.is_dir() and d.name not in (region_name, "Downloads")]
        if not extra:
            break
        for d in extra:
            shutil.rmtree(d)
    return log_path.read_text(encoding="utf-8", errors="replace")


def run_megacity(
    *,
    region_dir: Path,
    plugins_dir: Path,
    city_name: str,
    city_index: int | None,
    seconds: int,
    live: bool,
    enforce: bool,
    keep_log: Path | None = None,
    mods: tuple[str, ...] = (),
    vanilla: bool = False,
    limits: dict | None = None,
    label: str = "Megacity",
) -> tuple[bool, list[str], dict]:
    empty = {"live": live, "enforce": enforce, "label": label, "vanilla": vanilla}
    if not BIN.exists():
        return False, [f"Release binary not found: {BIN}"], empty
    for label, folder in (("Region", region_dir), ("Plugins", plugins_dir)):
        if not folder.is_dir():
            return False, [f"{label} folder not found: {folder}"], empty

    tmp = Path(tempfile.mkdtemp(prefix="avenue_megacity_"))
    link, link_kind = None, ""
    try:
        user = tmp / "Documents" / "SimCity 4"
        regions = user / "Regions"
        region_name = region_dir.resolve().name
        shutil.copytree(region_dir, regions / region_name)
        link = user / "Plugins"
        link_kind = _link_dir(plugins_dir.resolve(), link)

        env = os.environ.copy()
        # The owner's real saves and any inherited run switches must not leak into the benchmark.
        for key in ("AVENUE_REAL_USER_DIR", "AVENUE_BACKGROUND", "AVENUE_MAX_FPS", "AVENUE_CITY_INPUT_SHOT",
                    "AVENUE_LIST_CITIES"):
            env.pop(key, None)
        env.update(
            AVENUE_DOCUMENTS=str(tmp / "Documents"), AVENUE_MUTE="1", AVENUE_FPS_DECOUPLE="1", AVENUE_FRAME_LOG="1",
            AVENUE_AUTO_DISMISS_POPUPS="1",
        )
        if live:
            env["AVENUE_VSYNC"] = "1"
        else:
            env.update(AVENUE_BACKGROUND="1", AVENUE_VSYNC="0", AVENUE_MAX_FPS="120")
        extra_args = apply_vanilla(env, vanilla)
        if mods or vanilla:
            isolate_mods(env, tmp / "modroot", () if vanilla else mods)

        listing = _list_cities(env, regions, region_name, tmp / "list.log")
        if city_index is None:
            cities = parse_city_list(listing)
            city_index = find_city(cities, city_name)
            if city_index is None:
                names = ", ".join(sorted({c[1] for c in cities})) or "none listed"
                return False, [f"No city matching {city_name!r} in {region_name} ({names})"], empty
        print(f"megacity: region {region_name!r}, city index {city_index}, plugins by {link_kind}", flush=True)

        steps = megacity_steps()
        total = len(steps.split(","))
        env.update(AVENUE_ENTER_CITY=str(city_index), AVENUE_CITY_INPUT=steps, AVENUE_SECONDS=str(seconds))
        log_path = tmp / "megacity.log"
        code, done = run_logged(
            env, log_path, seconds + 30, stop_re=re.compile(rf"city-input {total} "), settle_s=8.0,
            extra_args=extra_args,
        )
        if keep_log is not None:
            shutil.copyfile(log_path, keep_log)
        ok, failures, metrics = analyze_megacity(
            log_path.read_text(encoding="utf-8", errors="replace"), live=live, enforce=enforce, expected_steps=total,
            limits=limits,
        )
        metrics.update(label=label, vanilla=vanilla)
        if code not in (None, 0) and not done:
            failures.insert(0, f"The game crashed (exit code {code})")
            ok = False
        return ok, failures, metrics
    finally:
        if link is not None and link_kind:
            _unlink_dir(link, link_kind)
        shutil.rmtree(tmp, ignore_errors=True)


EXIT_REPORT_ONLY = 3


def child_verdict(code: int | None, text: str) -> list[str]:
    """Failures for a finished game run: a panic in its log, or an exit code other than None (still running when
    the script stopped it) or 0."""
    failures = []
    panics = [line.strip() for line in text.splitlines() if RE_PANIC.search(line)]
    if panics:
        failures.append(f"The game panicked: {panics[0][:200]}")
    if code not in (None, 0):
        failures.append(f"The game exited with exit code {code}")
    return failures


def analyze_log(text: str, *, mode: str = "classic", limits: dict | None = None) -> tuple[bool, list[str], dict]:
    lim = {**LIMITS, **(limits or {})}
    lines = text.splitlines()
    if not text.strip():
        return False, ["The log is empty (the game printed nothing)"], {}

    captures = []
    consec_same_slot = 0
    max_consec_same_slot = 0
    last_cap_slot = None
    max_slot_mb = 0.0
    max_cap_ms = 0.0
    replays = []
    zoom_skips = []
    zoom_commits = []
    return_zoom_breakdowns = []
    present_blocks = []

    seen_zooms: set[int] = set()
    last_event_was_skip = False

    # Resident-zoom swap window (`zoom-commit skipped` .. `zoom-swap done`) and the settled
    # window (`zoom-swap done` .. next zoom event).
    in_swap = False
    settled = False
    swap_draw3d_spikes: list[tuple[int, float, float]] = []  # (zoom, total ms, rest ms)
    swap_dones: list[tuple[int, int | None, int | None, int | None]] = []
    settled_frame_spikes: list[float] = []
    all_frame_spikes = 0
    swap_zoom = -1
    captured_slots: set[str] = set()
    major_recaptures: list[str] = []
    in_city = (mode == "session")

    for line in lines:
        if "city-input " in line or "zoom-commit " in line:
            in_city = True
        if m := RE_SWAP_DONE.search(line):
            nums = [int(g) if g is not None else None for g in m.group(3, 4, 5)]
            swap_dones.append((int(m.group(1)), nums[0], nums[1], nums[2]))
            in_swap = False
            settled = True
            continue
        if m := RE_DRAW3D_SPIKE.search(line):
            if in_swap:
                swap_draw3d_spikes.append((swap_zoom, float(m.group(1)), float(m.group(4))))
            continue
        if m := RE_FRAME_SPIKE.search(line):
            all_frame_spikes += 1
            ms = float(m.group(1))
            if settled and ms > lim["settled_frame_spike_ms"]:
                settled_frame_spikes.append(ms)
            continue
        if RE_ZOOM_SKIP.search(line) or RE_ZOOM_COMMIT.search(line):
            # A new zoom: the previous one's settled window ends.
            settled = False
            in_swap = False
        if m := RE_CAPTURE.search(line):
            slot = m.group(3)
            mb = float(m.group(5))
            max_slot_mb = max(max_slot_mb, mb)
            captures.append((slot, mb))
            if slot == last_cap_slot:
                consec_same_slot += 1
            else:
                last_cap_slot = slot
                consec_same_slot = 1
            max_consec_same_slot = max(max_consec_same_slot, consec_same_slot)
        elif m := RE_SCENE_CAP.search(line):
            max_cap_ms = max(max_cap_ms, float(m.group(1)))
            slot = m.group(3)
            if in_city:
                if m.group(4) == "true" and slot in captured_slots:
                    major_recaptures.append(slot)
                if m.group(2) == "true":
                    captured_slots.add(slot)
        elif rp := parse_replay(line):
            replays.append((rp["hits"], rp["avg"], rp["slot"]))
            last_cap_slot = None
            consec_same_slot = 0
        elif m := RE_ZOOM_SKIP.search(line):
            z = int(m.group(1))
            zoom_skips.append(z)
            last_event_was_skip = True
            in_swap = True
            swap_zoom = z
        elif m := RE_ZOOM_COMMIT.search(line):
            z = int(m.group(1))
            zoom_commits.append((z, float(m.group(6))))
            seen_zooms.add(z)
            last_event_was_skip = False
        elif m := RE_ZOOM_BREAK.search(line):
            z = int(m.group(1))
            pvz = float(m.group(2))
            mm = float(m.group(3))
            ds = float(m.group(4))
            if last_event_was_skip:
                return_zoom_breakdowns.append((z, pvz, mm, ds))
                last_event_was_skip = False
        elif m := RE_PRESENT.search(line):
            present_blocks.append(
                (float(m.group(2)), float(m.group(3)), float(m.group(4)), int(m.group(6)))
            )

    failures: list[str] = [
        f"The game panicked: {line.strip()[:200]}" for line in lines if RE_PANIC.search(line)
    ][:1]
    if max_consec_same_slot > 3:
        failures.append(
            f"Capture storm detected: {max_consec_same_slot} consecutive captures on the same slot (limit <= 3)"
        )
    if max_slot_mb > 150.0:
        failures.append(f"Single VRAM slot bloated to {max_slot_mb:.1f} MB (limit <= 150 MB)")

    if len(swap_draw3d_spikes) > lim["swap_draw3d_spikes"]:
        worst = max(swap_draw3d_spikes, key=lambda t: t[1])
        failures.append(
            f"{len(swap_draw3d_spikes)} draw3d-spike(s) during resident-zoom swaps "
            f"(limit <= {lim['swap_draw3d_spikes']}; worst z={worst[0]} {worst[1]:.1f} ms rest={worst[2]:.1f} ms)"
        )
    for z, partial, dirty, _supp in swap_dones:
        if partial is None or dirty is None:
            failures.append(f"zoom-swap done z={z} without partial_updates/dirty_rects counters (old binary?)")
            continue
        if partial > lim["swap_partial_updates"] or dirty > lim["swap_dirty_rects"]:
            failures.append(
                f"zoom-swap done z={z}: partial_updates={partial} dirty_rects={dirty} "
                f"(limits <= {lim['swap_partial_updates']} / <= {lim['swap_dirty_rects']})"
            )
    if settled_frame_spikes:
        failures.append(
            f"{len(settled_frame_spikes)} frame-spike(s) > {lim['settled_frame_spike_ms']:.0f} ms after a zoom settled "
            f"(worst {max(settled_frame_spikes):.1f} ms)"
        )
    if len(major_recaptures) > lim["major_recaptures"]:
        failures.append(
            f"{len(major_recaptures)} major re-capture(s) of resident slots {sorted(set(major_recaptures))} "
            f"(limit <= {lim['major_recaptures']}; day/night or an edit wiped the VRAM zoom scenes)"
        )

    if mode in ("classic", "sim"):
        if mode == "classic" and zoom_skips and not swap_dones:
            failures.append("zoom-commit skipped without any zoom-swap done (swap never finished)")
        if len(zoom_skips) < 5:
            failures.append(f"Expected >= 5 return-zoom VRAM hits, got {len(zoom_skips)}")
        for z, pvz, mm, ds in return_zoom_breakdowns:
            if pvz > 30.0:
                failures.append(f"Return zoom z={z} post_view_zoom={pvz:.1f} ms (limit <= 30 ms)")
            if mm > 1.0:
                failures.append(f"Return zoom z={z} model_maker={mm:.1f} ms (limit <= 1 ms)")
            if ds > 12.0:
                if mode == "sim" and z >= 3 and ds <= 30.0:
                    # After panning outside a z=3/4 slot's +128m margin in --sim, one fast
                    # regional re-capture (~20ms) is expected.
                    pass
                else:
                    failures.append(f"Return zoom z={z} draw_static={ds:.1f} ms (limit <= 12 ms)")

    if replays:
        worst_replay = max(r[1] for r in replays)
        if worst_replay > 8.5:
            failures.append(f"Worst retained-replay avg={worst_replay:.2f} ms (limit <= 8.5 ms)")

    metrics = {
        "captures": len(captures),
        "max_consec_same_slot": max_consec_same_slot,
        "max_slot_mb": max_slot_mb,
        "max_cap_ms": max_cap_ms,
        "zoom_skips": len(zoom_skips),
        "return_zoom_breakdowns": return_zoom_breakdowns,
        "replays": replays,
        "present_blocks": present_blocks,
        "swap_dones": swap_dones,
        "swap_draw3d_spikes": swap_draw3d_spikes,
        "settled_frame_spikes": settled_frame_spikes,
        "frame_spikes": all_frame_spikes,
        "major_recaptures": major_recaptures,
    }
    return len(failures) == 0, failures, metrics


ZOOM_CYCLE = "zoomin,zoomin,zoomin,zoomout,zoomout,zoomout,zoomin,zoomin,zoomin"


def run_classic_e2e(
    timeout_s: int = 35, *, sim: bool = False, limits: dict | None = None, vanilla: bool = False
) -> tuple[bool, list[str], dict]:
    if not BIN.exists():
        return False, [f"Release binary not found: {BIN}"], {}

    with tempfile.TemporaryDirectory(prefix="avenue_e2e_") as tmp:
        shot_prefix = str(Path(tmp) / "step")
        log_path = Path(tmp) / ("sim.log" if sim else "classic.log")
        if sim:
            # The simulation (and with it the day/night clock and the automata) runs at speed 3
            # through two zoom cycles and a pan between them.
            steps = f"lclick=390:220,speed3,zoomout,rclick=1140:680,{ZOOM_CYCLE},rclick=300:300,zoomout,{ZOOM_CYCLE}"
        else:
            steps = f"lclick=390:220,zoomout,rclick=1140:680,{ZOOM_CYCLE}"
        final_shot = Path(f"{shot_prefix}-{len(steps.split(','))}.png")

        env = os.environ.copy()
        env["AVENUE_ENTER_CITY"] = "21"
        env["AVENUE_FRAME_LOG"] = "1"
        env["AVENUE_CITY_INPUT"] = steps
        env["AVENUE_CITY_INPUT_SHOT"] = shot_prefix
        extra_args = apply_vanilla(env, vanilla)
        if vanilla:
            isolate_mods(env, Path(tmp) / "modroot", ())

        with open(log_path, "w") as lf:
            proc = subprocess.Popen(
                [str(BIN), "-intro:off", "-f", *extra_args],
                cwd=str(ROOT),
                env=env,
                stdout=lf,
                stderr=subprocess.STDOUT,
            )
            t0 = time.monotonic()
            try:
                while time.monotonic() - t0 < timeout_s:
                    if final_shot.exists():
                        # Wait long enough for the final resident zoom's background swap to drain
                        # and emit `zoom-swap done` + settle frame checks.
                        time.sleep(5.0)
                        break
                    if proc.poll() is not None:
                        break
                    time.sleep(0.2)
            finally:
                # The exit code only counts when the game ended by itself, not when this script stopped it.
                code = proc.poll()
                _stop(proc)

        text = log_path.read_text(errors="replace")
        ok, failures, metrics = analyze_log(text, mode="sim" if sim else "classic", limits=limits)
        exit_failures = [f for f in child_verdict(code, text) if "exit code" in f]
        if exit_failures:
            failures[:0] = exit_failures
            ok = False
        if not final_shot.exists():
            failures.insert(0, f"Timed out or crashed before final step ({final_shot.name})")
            ok = False
        return ok, failures, metrics


def _weighted_percentile(blocks: list[tuple[int, float]], pct: float) -> float:
    """The `pct` percentile of per-block percentiles, weighted by each block's frame count."""
    ordered = sorted(blocks, key=lambda b: b[1])
    total = sum(n for n, _ in ordered)
    acc = 0.0
    for n, value in ordered:
        acc += n
        if acc >= total * pct / 100.0:
            return value
    return ordered[-1][1]


def analyze_fps120(
    text: str, limits: dict | None = None, *, min_frames: int = MIN_FRAMES, live: bool = False
) -> tuple[bool, list[str], dict]:
    """Checks the game-thread CPU tick against the 120 FPS budget over all steady-state `frame-log game` blocks.

    The first block (warm-up: shader compile, first city draw) is dropped; the others are aggregated, weighted by
    their frame counts. The end-to-end frame interval, fps and skipped frames (from the `present` blocks) are
    reported next to the tick so a cheap CPU tick is never read as a rendered frame rate.
    """
    lim = {**FPS120_LIMITS, **(limits or {})}
    lines = text.splitlines()
    if not any(RE_GAME.search(line) for line in lines):
        return False, ["No `frame-log game` line in the log (run too short, or an old binary?)"], {}
    failures: list[str] = []
    # Only the blocks logged after the first city-view line count: the splash and region screen come before it.
    games: list[re.Match] = []
    presents_all: list[re.Match] = []
    entered_city = False
    for line in lines:
        if not entered_city and RE_CITY_ENTERED.search(line):
            entered_city = True
        if entered_city:
            if m := RE_GAME.search(line):
                games.append(m)
            elif m := RE_PRESENT.search(line):
                presents_all.append(m)
    if not entered_city:
        failures.append("The city view was never entered (no city-input / zoom / retained-scene line in the log)")
        return False, failures, {"frames": 0, "entered_city": False, "live": live}
    if not games:
        failures.append("No `frame-log game` block was logged after the city view was entered")
        return False, failures, {"frames": 0, "entered_city": True, "live": live}
    steady = games[1:]  # drop the warm-up block
    if not steady:
        failures.append("Only the warm-up `frame-log game` block was logged: no steady-state data (run too short)")
        steady = games
    frames = sum(int(m.group(1)) for m in steady)
    if frames < min_frames:
        failures.append(f"Only {frames} steady-state frames (need >= {min_frames}); the run was too short to trust")

    def block(m: re.Match, index: int) -> tuple[int, float]:
        return int(m.group(1)), float(m.group(index))

    def weighted_mean(index: int) -> float:
        total = sum(int(m.group(1)) for m in steady) or 1
        return sum(int(m.group(1)) * float(m.group(index)) for m in steady) / total

    # Skipped frames and the presented-frame rate come from the compositor side, steady-state blocks only.
    presents = presents_all[1:]
    metrics = {
        "frames": frames,
        "blocks": len(steady),
        "live": live,
        "fps": weighted_mean(2),
        "interval_p50": _weighted_percentile([block(m, 3) for m in steady], 50),
        "interval_p99": _weighted_percentile([block(m, 4) for m in steady], 99),
        "tick_p50": _weighted_percentile([block(m, 6) for m in steady], 50),
        "tick_p99": _weighted_percentile([block(m, 7) for m in steady], 99),
        "wait_p50": _weighted_percentile([block(m, 8) for m in steady], 50),
        "wait_p99": _weighted_percentile([block(m, 9) for m in steady], 99),
        "present_fps": (sum(float(m.group(2)) for m in presents) / len(presents)) if presents else None,
        "present_interval_p99": max((float(m.group(4)) for m in presents), default=None),
        "skipped": sum(int(m.group(6)) for m in presents) if presents else None,
        "entered_city": entered_city,
        "phases": steady[-1].group(10).strip(),
    }
    real = parse_frame_log(text)
    metrics["real"] = interval_summary([b for phase in real["phases"].values() for b in phase["blocks"]])
    metrics["present_call_p99"] = max((e[3] for e in real["present"]), default=None)
    metrics["long_frames"] = sum(phase["long_frames"] for phase in real["phases"].values())
    metrics["load_s"] = real["load_s"]
    if metrics["tick_p50"] > lim["tick_p50_ms"]:
        failures.append(
            f"game-thread CPU tick p50 {metrics['tick_p50']:.2f} ms > {lim['tick_p50_ms']:.2f} ms (120 FPS budget)"
        )
    if metrics["tick_p99"] > lim["tick_p99_ms"]:
        failures.append(f"game-thread CPU tick p99 {metrics['tick_p99']:.2f} ms > {lim['tick_p99_ms']:.2f} ms")
    return not failures, failures, metrics


def run_fps120(
    seconds: int = 40, limits: dict | None = None, *, live: bool = False, vanilla: bool = False
) -> tuple[bool, list[str], dict]:
    """Runs the decoupled 120 Hz benchmark. `live` leaves out `AVENUE_BACKGROUND=1`: a visible window with the
    real render thread and compositor, so the numbers include what the player sees."""
    if not BIN.exists():
        return False, [f"Release binary not found: {BIN}"], {}
    env = os.environ.copy()
    if not live:
        env["AVENUE_BACKGROUND"] = "1"
    env.update(
        AVENUE_MUTE="1",
        AVENUE_FPS_DECOUPLE="1",
        AVENUE_VSYNC="0",
        AVENUE_MAX_FPS="120",
        AVENUE_ENTER_CITY="21",
        AVENUE_FRAME_LOG="1",
        AVENUE_SECONDS=str(seconds),
    )
    extra_args = apply_vanilla(env, vanilla)
    with tempfile.TemporaryDirectory(prefix="avenue_fps120_") as tmp:
        if vanilla:
            isolate_mods(env, Path(tmp) / "modroot", ())
        log_path = Path(tmp) / "fps120.log"
        code, _ = run_logged(env, log_path, seconds + 30, extra_args=extra_args)
        text = log_path.read_text(encoding="utf-8", errors="replace")
        ok, failures, metrics = analyze_fps120(text, limits, live=live)
        verdict = child_verdict(code, text)
        if verdict:
            failures = verdict + failures
            ok = False
        return ok, failures, metrics


def print_fps120(ok: bool, failures: list[str], metrics: dict) -> None:
    kind = "LIVE: real render thread + compositor" if metrics.get("live") else "hidden CPU benchmark"
    print(f"=== [{'PASS' if ok else 'FAIL'}] 120 FPS Tier A ({kind}, tick budget {FPS120_BUDGET_MS:.2f} ms) ===")
    hidden = "" if metrics.get("live") else "hidden, "
    print(
        f"  WARNING: CPU headroom ({hidden}not presented FPS). Game-thread numbers are cpu_headroom_ms; "
        "measure FPS with --honest-fullscreen"
    )
    if metrics.get("blocks"):
        print(
            f"  steady state: {metrics['frames']} frames in {metrics['blocks']} block(s) (warm-up block dropped), "
            f"city entered={metrics['entered_city']}"
        )
        print(
            f"  game-thread CPU tick (NOT the rendered frame time): p50={metrics['tick_p50']:.2f} "
            f"p99={metrics['tick_p99']:.2f} ms; pacing-wait p50={metrics['wait_p50']:.2f} p99={metrics['wait_p99']:.2f} ms"
        )
        print(
            f"  game-thread interval: p50={metrics['interval_p50']:.2f} p99={metrics['interval_p99']:.2f} ms; "
            f"game-loop rate={metrics['fps']:.1f}/s"
        )
        if metrics["skipped"] is not None:
            print(
                f"  presented: fps={metrics['present_fps']:.1f} worst interval p99={metrics['present_interval_p99']:.2f} ms; "
                f"skipped frames={metrics['skipped']}"
            )
        else:
            print("  presented: no `frame-log present` block (skipped frames unknown)")
        if real := metrics.get("real"):
            call = metrics["present_call_p99"]
            load = metrics["load_s"]
            print(
                f"  game-thread interval from `city view up`: p50={real['p50']:.2f} p99={real['p99']:.2f} "
                f"max={real['max']:.2f} ms; effective game-loop rate={real['fps']:.1f}/s; {real['frames']} frames"
            )
            print(
                f"  present-call p99={f'{call:.2f} ms' if call is not None else 'n/a'}; "
                f"frames > {LONG_FRAME_MS:.0f} ms={metrics['long_frames']}; "
                f"load={f'{load:.1f} s' if load is not None else 'n/a'}"
            )
        else:
            print("  game-thread interval from `city view up`: n/a (no steady block)")
        print(f"  phases {metrics['phases']}")
    for f in failures:
        print(f"  [FAIL] {f}")


# --- The honest real-user gate (`--honest-fullscreen`): FPS is presented frames over wall seconds. ---

RAW_CSV_HEADER = "t0_ms,interval_ms,acquire_ms,render_ms,hud_ms,present_ms"
RE_PRESENT_MODE = re.compile(r"present mode (\w+) \((\d+)x(\d+), \w+\)")
RE_RENDER_SCALE = re.compile(r"the 3D at (\d+)x the screen's pixels")
# A hidden or occluded window skips its presents, so such a run measures nothing.
MAX_SKIPPED_PCT = 0.5
HONEST_MIN_WALL_S = 60.0
# Load, the 10 s warm-up and the 60 s minimum, with room to spare.
HONEST_SECONDS = 120
# The only inherited `AVENUE_*` variables of an honest run: where the game's files are.
HONEST_KEEP_ENV = ("AVENUE_GAMEDATA", "AVENUE_DOCUMENTS")


def honest_limits(refresh_hz: float) -> dict:
    """No missed refresh: p99 within the refresh period (plus jitter), no frame over two periods."""
    period = 1000.0 / refresh_hz
    return {"p99_ms": period + 0.27, "max_ms": 2 * period + 0.05, "missed_refresh_pct": 0.5}


def _nearest_rank(ordered: list[float], fraction: float) -> float:
    """The percentile as the engine's frame log and HUD take it: the sample at `round((n - 1) * fraction)`."""
    return ordered[math.floor((len(ordered) - 1) * fraction + 0.5)]


def _read_raw_csv(path: Path) -> list[list[float]]:
    """The rows of an `AVENUE_FRAME_LOG_RAW` file. A last line without a newline was cut off by the end of
    the process and is dropped; any other malformed line is an error."""
    text = Path(path).read_text(encoding="utf-8")
    lines = text.split("\n")[:-1]
    rows = []
    for number, line in enumerate(lines, 1):
        line = line.strip()
        if not line or line == RAW_CSV_HEADER:
            continue
        fields = line.split(",")
        # The first present has no previous one, so its interval may be left empty.
        if len(fields) == 6 and not fields[1]:
            fields[1] = "0"
        try:
            values = [float(f) for f in fields]
        except ValueError:
            values = []
        if len(values) != 6 or not all(math.isfinite(v) for v in values):
            raise ValueError(f"line {number} is not `{RAW_CSV_HEADER}`: {line[:80]!r}")
        rows.append(values)
    return rows


def _skipped_stats(present_blocks: list[tuple[int, int]] | None) -> tuple[int | None, float | None, list[str]]:
    """`(skipped frames, skipped %, failures)` of `(presented, skipped)` blocks; `None`s when there is none."""
    if not present_blocks:
        return None, None, []
    skipped = sum(s for _, s in present_blocks)
    total = skipped + sum(n for n, _ in present_blocks)
    pct = 100.0 * skipped / total if total else 0.0
    failures = []
    if pct > MAX_SKIPPED_PCT:
        failures.append(
            f"{skipped} skipped frames ({pct:.2f}% > {MAX_SKIPPED_PCT}%): the window was hidden or occluded"
        )
    return skipped, pct, failures


def analyze_raw_present_csv(
    path: Path,
    warmup_s: float = 10.0,
    refresh_hz: float = 120.0,
    *,
    present_blocks: list[tuple[int, int]] | None = None,
    min_wall_s: float = 0.0,
) -> tuple[bool, list[str], dict]:
    """Whole-window statistics of the present thread's per-frame CSV, one row per presented frame.

    Intervals that start in the first `warmup_s` seconds after the first row are dropped. Skipped frames are
    not rows, so they come from the `(presented, skipped)` counts of the `frame-log present` blocks.
    """
    try:
        rows = _read_raw_csv(path)
    except (OSError, ValueError) as e:
        return False, [f"Unusable raw CSV {path}: {e}"], {}
    # 0.002 ms: the rounding of the CSV's decimals.
    start = rows[0][0] + warmup_s * 1000.0 - 0.002 if rows else 0.0
    kept = [r for r in rows if r[1] > 0 and r[0] - r[1] >= start]
    if not kept:
        return False, [f"No presented frame after the {warmup_s:.0f} s warm-up in {path}"], {}

    intervals = sorted(r[1] for r in kept)
    acquire = sorted(r[2] for r in kept)
    render = sorted(r[3] for r in kept)
    frames = len(intervals)
    wall_s = sum(intervals) / 1000.0
    missed = sum(1 for ms in intervals if ms > 1.5 * 1000.0 / refresh_hz)
    skipped, skipped_pct, failures = _skipped_stats(present_blocks)
    if wall_s < min_wall_s:
        failures.append(f"Only {wall_s:.1f} s measured after the warm-up (need >= {min_wall_s:.0f} s)")
    metrics = {
        "source": "raw-csv",
        "frames": frames,
        "wall_s": wall_s,
        "avg_fps": frames / wall_s,
        "mean_ms": wall_s * 1000.0 / frames,
        "p50_ms": _nearest_rank(intervals, 0.50),
        "p95_ms": _nearest_rank(intervals, 0.95),
        "p99_ms": _nearest_rank(intervals, 0.99),
        "p999_ms": _nearest_rank(intervals, 0.999),
        "max_ms": intervals[-1],
        "acquire_p50_ms": _nearest_rank(acquire, 0.50),
        "acquire_p99_ms": _nearest_rank(acquire, 0.99),
        "render_p50_ms": _nearest_rank(render, 0.50),
        "render_p99_ms": _nearest_rank(render, 0.99),
        "missed_refresh_pct": 100.0 * missed / frames,
        "skipped_frames": skipped,
        "skipped_pct": skipped_pct,
    }
    return not failures, failures, metrics


def parse_honest_log(text: str) -> dict:
    """What an honest row needs from the game's log: surface, present mode, render scale, the load time, the
    steady `frame-log present` blocks and the game thread's tick (the first block of each kind after the city
    view came up is warm-up)."""
    log = parse_frame_log(text)
    out = {
        "city_up": log["city_up"],
        "load_s": log["load_s"],
        "panics": log["panics"],
        "present_mode": None,
        "surface": None,
        "render_scale": None,
        "cpu_headroom_ms": None,
    }
    presents: list[re.Match] = []
    games: list[re.Match] = []
    up = False
    for line in text.splitlines():
        if m := RE_PRESENT_MODE.search(line):
            out["present_mode"] = m.group(1)
            out["surface"] = (int(m.group(2)), int(m.group(3)))
        elif m := RE_RENDER_SCALE.search(line):
            out["render_scale"] = int(m.group(1))
        elif "avenue: city view up" in line:
            up = True
        elif up and (m := RE_PRESENT.search(line)):
            presents.append(m)
        elif up and (m := RE_GAME.search(line)):
            games.append(m)
    # frames, fps, p50, p99, max, skipped
    out["present_blocks"] = [
        (int(m.group(1)), float(m.group(2)), float(m.group(3)), float(m.group(4)), float(m.group(5)), int(m.group(6)))
        for m in presents[1:]
    ]
    if steady := games[1:]:
        out["cpu_headroom_ms"] = {
            "tick_p50": _weighted_percentile([(int(m.group(1)), float(m.group(6))) for m in steady], 50),
            "tick_p99": _weighted_percentile([(int(m.group(1)), float(m.group(7))) for m in steady], 99),
        }
    return out


def analyze_honest(
    log_text: str,
    raw_csv: Path | None,
    *,
    warmup_s: float = 10.0,
    refresh_hz: float = 120.0,
    min_wall_s: float = HONEST_MIN_WALL_S,
    enforce: bool = False,
) -> tuple[bool, list[str], dict]:
    """One honest row from a run's log and raw CSV. The load time (when the log has timestamps) is added to the
    warm-up, because the CSV starts with the first present. Without a CSV the FPS comes from the present
    thread's blocks, which cannot carry the enforced limits."""
    log = parse_honest_log(log_text)
    blocks = log["present_blocks"]
    skip_blocks = [(b[0], b[5]) for b in blocks]
    failures: list[str] = []
    if log["panics"]:
        failures.append(f"The game panicked: {log['panics'][0]}")
    if not log["city_up"]:
        failures.append("The city view never came up (no `city view up` line)")
    if log["surface"] is None:
        failures.append("Invalid row: no `present mode` line, so the surface size and present mode are unknown")
    if log["render_scale"] is None:
        failures.append("Invalid row: the render scale is unknown (no `the 3D at Nx` line)")
    if not blocks:
        failures.append("Invalid row: skipped count unknown (no steady `frame-log present` block)")

    if raw_csv is not None:
        _, csv_failures, metrics = analyze_raw_present_csv(
            raw_csv, (log["load_s"] or 0.0) + warmup_s, refresh_hz, present_blocks=skip_blocks, min_wall_s=min_wall_s
        )
        failures += csv_failures
    else:
        skipped, skipped_pct, skip_failures = _skipped_stats(skip_blocks)
        failures += skip_failures
        metrics = {}
        if summary := interval_summary([b[:5] for b in blocks]):
            wall_s = summary["frames"] / summary["fps"] if summary["fps"] else 0.0
            metrics = {
                "source": "present-log",
                "frames": summary["frames"],
                "wall_s": wall_s,
                "avg_fps": summary["fps"],
                "p50_ms": summary["p50"],
                "p99_ms": summary["p99"],
                "max_ms": summary["max"],
                "skipped_frames": skipped,
                "skipped_pct": skipped_pct,
            }
            if wall_s < min_wall_s:
                failures.append(f"Only {wall_s:.1f} s measured after the warm-up (need >= {min_wall_s:.0f} s)")

    if enforce:
        if metrics.get("source") != "raw-csv":
            failures.append("The limits need the whole-window raw CSV")
        else:
            for key, limit in honest_limits(refresh_hz).items():
                if metrics[key] > limit:
                    failures.append(f"{key.replace('_', ' ')} {metrics[key]:.2f} > {limit:.2f}")

    for key in ("present_mode", "surface", "render_scale", "cpu_headroom_ms", "load_s"):
        metrics[key] = log[key]
    metrics.update(refresh_hz=refresh_hz, enforce=enforce)
    return not failures, failures, metrics


def honest_env(base: dict, raw_csv: Path, *, seconds: int, city_index: int, vsync: bool = False) -> dict:
    """The environment of an honest run: `base` without any engine or test switch, then the Launcher's present
    settings and the logs the analyzer reads."""
    env = {k: v for k, v in base.items() if k in HONEST_KEEP_ENV or not k.startswith(("AVENUE_", "SC4TEST_"))}
    env.update(
        AVENUE_FRAME_LOG="1",
        AVENUE_FRAME_LOG_RAW=str(raw_csv),
        AVENUE_FPS_HUD="advanced",
        AVENUE_VSYNC="1" if vsync else "0",
        AVENUE_MAX_FPS="0",
        AVENUE_ENTER_CITY=str(city_index),
        AVENUE_SECONDS=str(seconds),
        AVENUE_MUTE="1",
    )
    return env


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def run_honest(
    *,
    seconds: int = HONEST_SECONDS,
    enforce: bool = False,
    vanilla: bool = False,
    vsync: bool = False,
    exclusive_fullscreen: bool = False,
    city_index: int = 21,
    warmup_s: float = 10.0,
    refresh_hz: float = 120.0,
    keep_log: Path | None = None,
    keep_csv: Path | None = None,
) -> tuple[bool, list[str], dict]:
    """Plays a paused city (default Big City Tutorial) fullscreen with every mod off and analyzes the presents."""
    if not BIN.exists():
        return False, [f"Release binary not found: {BIN}"], {}
    identity = {"binary": str(BIN), "sha256": file_sha256(BIN)}
    with tempfile.TemporaryDirectory(prefix="avenue_honest_") as tmp:
        raw_csv = Path(tmp) / "present.csv"
        env = honest_env(os.environ, raw_csv, seconds=seconds, city_index=city_index, vsync=vsync)
        extra_args = apply_vanilla(env, vanilla)
        if exclusive_fullscreen:
            extra_args = (*extra_args, "--exclusive-fullscreen")
        isolate_mods(env, Path(tmp) / "modroot", ())
        log_path = Path(tmp) / "honest.log"
        code, _ = run_logged(env, log_path, seconds + 60, extra_args=extra_args)
        text = log_path.read_text(encoding="utf-8", errors="replace")
        if keep_log is not None:
            shutil.copyfile(log_path, keep_log)
        written = raw_csv.exists()
        if written and keep_csv is not None:
            shutil.copyfile(raw_csv, keep_csv)
        _, failures, metrics = analyze_honest(
            text, raw_csv if written else None, warmup_s=warmup_s, refresh_hz=refresh_hz, enforce=enforce
        )
    if not written:
        failures.insert(0, "No raw CSV was written (binary without AVENUE_FRAME_LOG_RAW, or nothing was presented)")
    failures[:0] = [f for f in child_verdict(code, text) if "exit code" in f]
    metrics.update(identity)
    return not failures, failures, metrics


def print_honest(ok: bool, failures: list[str], metrics: dict) -> None:
    gate = "limits enforced" if metrics.get("enforce") else "report only; add --fps120 to enforce the limits"
    print(f"=== [{'PASS' if ok else 'FAIL'}] Honest real-user FPS, fullscreen ({gate}) ===")
    if "binary" in metrics:
        print(f"  binary: {metrics['binary']}")
        print(f"  sha256: {metrics['sha256']}")
    if surface := metrics.get("surface"):
        scale = metrics["render_scale"]
        print(
            f"  surface {surface[0]}x{surface[1]}, present mode {metrics['present_mode']}, "
            f"render scale {f'{scale}x' if scale else 'unknown'}"
        )
    if "avg_fps" in metrics:
        hz = metrics["refresh_hz"]
        print(
            f"  presented FPS ({metrics['source']}): {metrics['avg_fps']:.1f}, {metrics['frames']} frames in "
            f"{metrics['wall_s']:.1f} s; the display ({hz:.0f} Hz, as declared) shows at most {hz:.0f} Hz"
        )
        names = {"mean_ms": "mean", "p50_ms": "p50", "p95_ms": "p95", "p99_ms": "p99", "p999_ms": "p99.9",
                 "max_ms": "max"}
        print("  interval ms: " + " ".join(f"{n}={metrics[k]:.2f}" for k, n in names.items() if k in metrics))
        if "acquire_p50_ms" in metrics:
            print(
                f"  acquire ms p50={metrics['acquire_p50_ms']:.2f} p99={metrics['acquire_p99_ms']:.2f}; "
                f"render ms p50={metrics['render_p50_ms']:.2f} p99={metrics['render_p99_ms']:.2f}; "
                f"missed refresh {metrics['missed_refresh_pct']:.2f}%"
            )
        if metrics["skipped_frames"] is not None:
            print(f"  skipped frames: {metrics['skipped_frames']} ({metrics['skipped_pct']:.2f}%)")
    if headroom := metrics.get("cpu_headroom_ms"):
        print(
            f"  cpu_headroom_ms (game-thread tick, not FPS): p50={headroom['tick_p50']:.2f} "
            f"p99={headroom['tick_p99']:.2f}"
        )
    for f in failures:
        print(f"  [FAIL] {f}")


def free3d_steps() -> str:
    """The `--free3d` input: focus the view, idle, then continuous orbit (rotate + right drag), pan (scroll +
    right clicks) and a zoom, twice. Each step lasts 20 frames. The pitch itself is driven by the mod's own
    right-drag orbit; the scripted steps cannot press mod keys, so the skyline view is whatever the drag reaches."""
    pairs = ["rclick=200:384", "rclick=824:384"]
    steps = ["lclick=390:220", *["idle"] * 90]
    for _ in range(2):
        steps += [*["rdrag"] * 45, *["rotate", "rotatel"] * 15]
        steps += [*["scroll"] * 30, *pairs * 15]
        steps += ["zoomin", *["idle"] * 30]
    return ",".join(steps)


def analyze_free3d(
    text: str, *, enforce: bool = False, expected_steps: int | None = None, limits: dict | None = None
) -> tuple[bool, list[str], dict]:
    """Checks a `--free3d` log: idle and orbit phases measured, intervals within `FREE3D_LIMITS` when `enforce`.
    Panics and an unfinished script always fail. Adds the mean `retained-replay` counters as `replay`."""
    lim = {**FREE3D_LIMITS, **(limits or {})}
    log = parse_frame_log(text, step_kind=_free3d_step_kind)
    metrics = {**log, "enforce": enforce, "replay": summarize_replays(log["replays"])}
    failures: list[str] = []
    if log["panics"]:
        failures.append(f"{len(log['panics'])} panic line(s); first: {log['panics'][0]}")
    if not log["city_up"]:
        failures.append("The city view never came up (no `city view up` line)")
        return False, failures, metrics
    if expected_steps is not None and log["last_state_step"] < expected_steps:
        failures.append(f"Input script unfinished: step {log['last_state_step']} of {expected_steps}")
    for name in FREE3D_REQUIRED:
        summary = interval_summary(log["phases"].get(name, _new_phase())["blocks"])
        frames = summary["frames"] if summary else 0
        if frames < MIN_PHASE_FRAMES:
            failures.append(f"{name}: only {frames} steady frames (need >= {MIN_PHASE_FRAMES})")
        elif enforce:
            for key in ("p50", "p99", "max"):
                if summary[key] > lim[f"interval_{key}_ms"]:
                    failures.append(f"{name}: interval {key} {summary[key]:.2f} ms > {lim[f'interval_{key}_ms']:.2f} ms")
    if log["pan_requested"] and not log["pan_moved"]:
        failures.append("Pan input was ignored: the view target never moved")
    return not failures, failures, metrics


def run_free3d(
    *, seconds: int, with_horizon: bool, enforce: bool, vanilla: bool, live: bool = False,
    city_index: int = 21, keep_log: Path | None = None,
) -> tuple[bool, list[str], dict]:
    """Runs the free 3D camera benchmark on a city (default Big City Tutorial) with `camera_3d` on (and
    `endless_horizon` with `with_horizon`); `vanilla` runs the same script with every Avenue mod off."""
    empty = {"enforce": enforce, "vanilla": vanilla, "with_horizon": with_horizon}
    if not BIN.exists():
        return False, [f"Release binary not found: {BIN}"], empty
    mods = ("camera_3d", "endless_horizon") if with_horizon else ("camera_3d",)
    env = os.environ.copy()
    for key in ("AVENUE_BACKGROUND", "AVENUE_CITY_INPUT_SHOT", "AVENUE_LIST_CITIES"):
        env.pop(key, None)
    steps = free3d_steps()
    total = len(steps.split(","))
    env.update(
        AVENUE_MUTE="1", AVENUE_FPS_DECOUPLE="1", AVENUE_FRAME_LOG="1", AVENUE_AUTO_DISMISS_POPUPS="1",
        AVENUE_ENTER_CITY=str(city_index), AVENUE_CITY_INPUT=steps, AVENUE_SECONDS=str(seconds),
    )
    if live:
        env["AVENUE_VSYNC"] = "1"
    else:
        env.update(AVENUE_BACKGROUND="1", AVENUE_VSYNC="0", AVENUE_MAX_FPS="120")
    extra_args = apply_vanilla(env, vanilla)
    with tempfile.TemporaryDirectory(prefix="avenue_free3d_") as tmp:
        isolate_mods(env, Path(tmp) / "modroot", () if vanilla else mods)
        log_path = Path(tmp) / "free3d.log"
        code, done = run_logged(
            env, log_path, seconds + 30, stop_re=re.compile(rf"city-input {total} "), settle_s=8.0,
            extra_args=extra_args,
        )
        if keep_log is not None:
            shutil.copyfile(log_path, keep_log)
        ok, failures, metrics = analyze_free3d(
            log_path.read_text(encoding="utf-8", errors="replace"), enforce=enforce, expected_steps=total
        )
    metrics.update(vanilla=vanilla, with_horizon=with_horizon, mods=() if vanilla else mods)
    if code not in (None, 0) and not done:
        failures.insert(0, f"The game crashed (exit code {code})")
        ok = False
    return ok, failures, metrics


def print_free3d(ok: bool, failures: list[str], metrics: dict) -> None:
    mods = "VANILLA (no mods)" if metrics.get("vanilla") else "+".join(metrics.get("mods", ())) or "?"
    gate = f"limits p50<={FREE3D_LIMITS['interval_p50_ms']}/p99<={FREE3D_LIMITS['interval_p99_ms']} ms" if metrics.get(
        "enforce") else "report only; add --fps120 to enforce the limits"
    print(f"=== [{'PASS' if ok else 'FAIL'}] Free 3D camera ({mods}; {gate}) ===")
    load = metrics.get("load_s")
    print(f"  load to city view up: {f'{load:.1f} s' if load is not None else 'n/a'}; panics: {len(metrics.get('panics', []))}")
    print(GAME_FPS_NOTE)
    print(f"  {'phase':<6} {'frames':>7} {'fps':>7} {'p50':>8} {'p99':>8} {'max':>9}")
    for name in PHASE_ORDER:
        phase = metrics.get("phases", {}).get(name)
        s = interval_summary(phase["blocks"]) if phase else None
        if s:
            print(f"  {name:<6} {s['frames']:>7} {s['fps']:>7.1f} {s['p50']:>8.2f} {s['p99']:>8.2f} {s['max']:>9.2f}")
    r = metrics.get("replay")
    if r:
        def f(key: str) -> str:
            return "n/a" if r[key] is None else f"{r[key]:.1f}"
        print(
            f"  retained-replay ({r['lines']} line(s)): avg={r['avg_ms']:.2f} ms draws={f('draws')} chunks={f('chunks')} "
            f"culled={f('culled')} tiles={f('tiles')} tiles_culled={f('tiles_culled')} "
            f"shadow_skipped={f('shadow_skipped')} casters_culled={f('casters_culled')}"
        )
    else:
        print("  retained-replay: no summary line (perf logging off, or no replay)")
    for msg in failures:
        print(f"  [FAIL] {msg}")


def print_report(title: str, ok: bool, failures: list[str], metrics: dict) -> None:
    status = "PASS" if ok else "FAIL"
    print(f"=== [{status}] {title} ===")
    print(
        f"  captures={metrics.get('captures', 0)} "
        f"max_consec_same_slot={metrics.get('max_consec_same_slot', 0)} "
        f"max_slot_mb={metrics.get('max_slot_mb', 0.0):.1f}MB "
        f"max_cap_ms={metrics.get('max_cap_ms', 0.0):.1f}ms "
        f"return_zoom_hits={metrics.get('zoom_skips', 0)}"
    )
    for z, pvz, mm, ds in metrics.get("return_zoom_breakdowns", []):
        print(f"  return z={z}: post_view_zoom={pvz:.1f}ms model_maker={mm:.1f}ms draw_static={ds:.1f}ms")
    for hits, avg, slot in metrics.get("replays", []):
        print(f"  replay slot={slot}: hits={hits} avg={avg:.2f}ms")
    for z, partial, dirty, supp in metrics.get("swap_dones", []):
        print(f"  zoom-swap done z={z}: partial_updates={partial} dirty_rects={dirty} terrain_suppressed={supp}")
    print(
        f"  swap_draw3d_spikes={len(metrics.get('swap_draw3d_spikes', []))} "
        f"frame_spikes={metrics.get('frame_spikes', 0)} "
        f"settled_frame_spikes={len(metrics.get('settled_frame_spikes', []))} "
        f"major_recaptures={len(metrics.get('major_recaptures', []))}"
    )
    for f in failures:
        print(f"  [FAIL] {f}")


# `--wasm-mods`: the mods' own time on the `frame-log game` line (`mods <ms per frame> ms x<timed calls>`), and the
# A/B limits: every running mod together may cost less than 0.05 ms per frame, and skip no more than 0.5% of frames.
RE_MODS = re.compile(r"; mods ([\d.]+) ms x(\d+)(?:;|$)")
WASM_MODS_MAX_OVERHEAD_MS = 0.05
WASM_MODS_MAX_SKIPPED_FRACTION = 0.005
WASM_MODS_SECONDS = 60


def default_ab_root(platform: str = sys.platform) -> Path:
    """Where the A/B runs keep their isolated mods and settings folders (the orchestrator's scratch on macOS/Linux)."""
    if platform == "win32":
        return Path(tempfile.gettempdir()) / "orch" / "wasm_mods_ab"
    return Path("/tmp/orch/wasm_mods_ab")


def user_mod_settings_dir(platform: str = sys.platform, home: Path | None = None, environ: dict | None = None) -> Path:
    """The owner's real ModSettings folder (the game's per-OS data folder), which no benchmark may ever touch."""
    home = home or Path.home()
    environ = os.environ if environ is None else environ
    if platform == "darwin":
        base = home / "Library" / "Application Support"
    elif platform == "win32":
        base = Path(environ.get("APPDATA") or home / "AppData" / "Roaming")
    else:
        base = Path(environ.get("XDG_DATA_HOME") or home / ".local" / "share")
    return base / "sc4port" / "ModSettings"


def assert_isolated_settings(path: Path, real: Path | None = None) -> None:
    """Raises ValueError when `path` is the owner's real ModSettings folder, inside it, or an ancestor of it."""
    real = (real or user_mod_settings_dir()).expanduser().resolve()
    candidate = Path(path).expanduser().resolve()
    if candidate == real or real in candidate.parents or candidate in real.parents:
        raise ValueError(f"refusing to use {candidate}: it overlaps the owner's ModSettings folder {real}")


def parse_mods_field(line: str) -> tuple[float, int] | None:
    """`(ms per frame, timed calls)` of a `frame-log game` line's `mods` field; None when the line has none."""
    m = RE_MODS.search(line)
    return (float(m.group(1)), int(m.group(2))) if m else None


def wasm_mods_run_summary(text: str) -> dict:
    """The steady-state numbers of one `--wasm-mods` run: the `frame-log game` blocks after the city view was
    entered, the first (warm-up) one dropped, weighted by frame count; and the steady `frame-log present` blocks'
    skipped frames (None for a hidden run, which presents nothing)."""
    games: list[tuple[re.Match, tuple[float, int] | None]] = []
    presents: list[re.Match] = []
    entered_city = False
    for line in text.splitlines():
        if not entered_city and RE_CITY_ENTERED.search(line):
            entered_city = True
        if not entered_city:
            continue
        if m := RE_GAME.search(line):
            games.append((m, parse_mods_field(line)))
        elif m := RE_PRESENT.search(line):
            presents.append(m)
    steady = games[1:]
    frames = sum(int(m.group(1)) for m, _ in steady)
    with_mods = [(int(m.group(1)), field) for m, field in steady if field is not None]
    steady_presents = presents[1:]
    presented = sum(int(m.group(1)) for m in steady_presents)
    skipped = sum(int(m.group(6)) for m in steady_presents) if steady_presents else None
    return {
        "entered_city": entered_city,
        "blocks": len(steady),
        "frames": frames,
        "tick_p50_ms": _weighted_percentile([(int(m.group(1)), float(m.group(6))) for m, _ in steady], 50)
        if steady else None,
        "interval_p50_ms": _weighted_percentile([(int(m.group(1)), float(m.group(3))) for m, _ in steady], 50)
        if steady else None,
        "mods_blocks": len(with_mods),
        "mod_p50_ms": _weighted_percentile([(n, field[0]) for n, field in with_mods], 50) if with_mods else None,
        "mod_calls": sum(field[1] for _, field in with_mods),
        "skipped": skipped,
        "skipped_fraction": (skipped / presented) if skipped is not None and presented else None,
    }


def evaluate_wasm_mods_ab(
    vanilla_frame_log: str,
    modded_frame_log: str,
    max_overhead_ms: float = WASM_MODS_MAX_OVERHEAD_MS,
    *,
    min_frames: int = MIN_FRAMES,
    max_skipped_fraction: float = WASM_MODS_MAX_SKIPPED_FRACTION,
) -> tuple[bool, list[str], dict]:
    """The A/B verdict of a vanilla and a modded `AVENUE_FRAME_LOG=1` run of the same scenario.

    `mod_p50_ms` is the p50 of the modded run's `mods` field (the mods' own time per frame); `delta_p50_ms` is the
    modded minus the vanilla game-thread tick p50 (the frame's CPU time; the frame interval is paced and reported
    only). Either at or above `max_overhead_ms` fails, as do skipped frames above `max_skipped_fraction` of the
    modded run's presented frames, a run that never entered the city or has too few steady frames, a modded run with
    no `mods` field or no mod call (the mods did not load), and a vanilla run whose mods were called."""
    vanilla = wasm_mods_run_summary(vanilla_frame_log)
    modded = wasm_mods_run_summary(modded_frame_log)
    failures: list[str] = []
    for label, run in (("vanilla", vanilla), ("modded", modded)):
        if not run["entered_city"]:
            failures.append(f"The {label} run never entered the city view")
        elif run["frames"] < min_frames:
            failures.append(f"The {label} run has {run['frames']} steady-state frames (need >= {min_frames})")
    if modded["mods_blocks"] == 0 and modded["blocks"]:
        failures.append("The modded run's `frame-log game` lines have no `mods` field (an old binary?)")
    elif modded["blocks"] and modded["mod_calls"] == 0:
        failures.append("The modded run made no mod call: the mods did not load")
    if vanilla["mod_calls"] > 0:
        failures.append(f"The vanilla run called mods {vanilla['mod_calls']} times: it was not isolated")
    mod_p50 = modded["mod_p50_ms"]
    if mod_p50 is not None and mod_p50 >= max_overhead_ms:
        failures.append(f"mods p50 {mod_p50:.3f} ms/frame >= {max_overhead_ms:.3f} ms")
    delta = None
    if vanilla["tick_p50_ms"] is not None and modded["tick_p50_ms"] is not None:
        # Rounded far below the log's 0.01 ms resolution, so 2.05 - 2.00 is the 0.05 the log says, not 0.0499...
        delta = round(modded["tick_p50_ms"] - vanilla["tick_p50_ms"], 6)
        if delta >= max_overhead_ms:
            failures.append(f"tick p50 delta {delta:+.3f} ms/frame (modded - vanilla) >= {max_overhead_ms:.3f} ms")
    skipped_fraction = modded["skipped_fraction"]
    if skipped_fraction is not None and skipped_fraction > max_skipped_fraction:
        failures.append(
            f"The modded run skipped {skipped_fraction:.2%} of its presented frames (> {max_skipped_fraction:.2%})"
        )
    metrics = {
        "max_overhead_ms": max_overhead_ms,
        "mod_p50_ms": mod_p50,
        "delta_p50_ms": delta,
        "vanilla": vanilla,
        "modded": modded,
    }
    return not failures, failures, metrics


RE_MANIFEST_ID = re.compile(r'^id\s*=\s*"([^"]+)"', re.M)
RE_MANIFEST_VERSION = re.compile(r'^version\s*=\s*"([^"]+)"', re.M)


def citymod_identity(package: Path) -> tuple[str, str]:
    """`(id, version)` from the `mod.toml` inside a `.citymod` archive; ValueError when it has none."""
    with zipfile.ZipFile(package) as z:
        text = z.read("mod.toml").decode("utf-8")
    mod_id, version = RE_MANIFEST_ID.search(text), RE_MANIFEST_VERSION.search(text)
    if not (mod_id and version):
        raise ValueError(f"{package.name}: mod.toml has no id or version")
    return mod_id.group(1), version.group(1)


def stage_wasm_mods(env: dict, root: Path, packages: list[Path]) -> tuple[str, ...]:
    """Copies `packages` into `<root>/Mods`, enables and trusts them in `<root>/ModSettings/choices.toml` and points
    `env` at both folders. Returns the enabled ids. Refuses a root that overlaps the owner's ModSettings."""
    assert_isolated_settings(root / "ModSettings")
    identities = [citymod_identity(p) for p in packages]
    ids = tuple(mod_id for mod_id, _ in identities)
    isolate_mods(env, root, ())
    for package in packages:
        shutil.copyfile(package, root / "Mods" / package.name)
    (root / "ModSettings" / "choices.toml").write_text(choices_toml(ids, dict(identities)), encoding="utf-8")
    return ids


def wasm_mods_env(base: dict, seconds: int, *, live: bool = False) -> dict:
    """The environment of one A/B run: the hidden decoupled 120 Hz run of `--fps120` on Big City Tutorial."""
    env = dict(base)
    env.pop("AVENUE_VANILLA", None)
    if not live:
        env["AVENUE_BACKGROUND"] = "1"
    env.update(
        AVENUE_MUTE="1",
        AVENUE_FPS_DECOUPLE="1",
        AVENUE_VSYNC="0",
        AVENUE_MAX_FPS="120",
        AVENUE_ENTER_CITY="21",
        AVENUE_FRAME_LOG="1",
        AVENUE_SECONDS=str(seconds),
    )
    return env


def run_wasm_mods_ab(
    mods_dir: Path,
    *,
    seconds: int = WASM_MODS_SECONDS,
    max_overhead_ms: float = WASM_MODS_MAX_OVERHEAD_MS,
    ab_root: Path | None = None,
    live: bool = False,
    keep_log: Path | None = None,
) -> tuple[bool, list[str], dict]:
    """Runs the vanilla run, then the run with every `.citymod` of `mods_dir` on, each in its own isolated mods and
    settings folders under `ab_root`, and returns `evaluate_wasm_mods_ab` of their logs (plus any crash)."""
    if not BIN.exists():
        return False, [f"Release binary not found: {BIN}"], {}
    packages = sorted(Path(mods_dir).glob("*.citymod"))
    if not packages:
        return False, [f"No .citymod package in {mods_dir}"], {}
    root = (ab_root or default_ab_root()) / f"run-{os.getpid()}-{int(time.time())}"
    try:
        assert_isolated_settings(root)
        texts: dict[str, str] = {}
        verdicts: list[str] = []
        ids: tuple[str, ...] = ()
        for variant in ("vanilla", "modded"):
            env = wasm_mods_env(os.environ, seconds, live=live)
            if variant == "vanilla":
                assert_isolated_settings(root / variant / "ModSettings")
                isolate_mods(env, root / variant, ())
            else:
                ids = stage_wasm_mods(env, root / variant, packages)
            log_path = root / f"{variant}.log"
            code, _ = run_logged(env, log_path, seconds + 30)
            texts[variant] = log_path.read_text(encoding="utf-8", errors="replace")
            verdicts += [f"{variant}: {v}" for v in child_verdict(code, texts[variant])]
            if keep_log:
                shutil.copyfile(log_path, keep_log.with_name(f"{keep_log.stem}.{variant}{keep_log.suffix or '.log'}"))
    except ValueError as e:
        return False, [str(e)], {}
    finally:
        shutil.rmtree(root, ignore_errors=True)
    ok, failures, metrics = evaluate_wasm_mods_ab(texts["vanilla"], texts["modded"], max_overhead_ms)
    metrics["mods"] = list(ids)
    return ok and not verdicts, verdicts + failures, metrics


def print_wasm_mods_ab(ok: bool, failures: list[str], metrics: dict) -> None:
    """The A/B verdict as JSON, then a table."""
    print(json.dumps({"ok": ok, "failures": failures, **metrics}, indent=2, sort_keys=True))
    limit = metrics.get("max_overhead_ms", WASM_MODS_MAX_OVERHEAD_MS)
    print(f"=== [{'PASS' if ok else 'FAIL'}] WASM mods A/B overhead (limit < {limit:.3f} ms/frame) ===")

    def ms(value) -> str:
        return "-" if value is None else f"{value:.3f}"

    print(f"  {'run':<8} {'frames':>7} {'tick p50':>9} {'interval p50':>13} {'mods p50':>9} {'mod calls':>10} {'skipped':>8}")
    for label in ("vanilla", "modded"):
        run = metrics.get(label) or {}
        print(
            f"  {label:<8} {run.get('frames', 0):>7} {ms(run.get('tick_p50_ms')):>9} "
            f"{ms(run.get('interval_p50_ms')):>13} {ms(run.get('mod_p50_ms')):>9} {run.get('mod_calls', 0):>10} "
            f"{'-' if run.get('skipped') is None else run['skipped']:>8}"
        )
    print(f"  mods p50 {ms(metrics.get('mod_p50_ms'))} ms/frame; tick p50 delta {ms(metrics.get('delta_p50_ms'))} ms")
    for failure in failures:
        print(f"  FAIL {failure}")


def _exit_code(ok: bool, *, enforced: bool) -> int:
    """1 on a failure, 0 on a pass; a report-only run (limits not enforced) that passes returns
    `EXIT_REPORT_ONLY` so a script cannot mistake it for a gate that held."""
    if not ok:
        return 1
    return 0 if enforced else EXIT_REPORT_ONLY


def main() -> int:
    ap = argparse.ArgumentParser(
        description="Avenue E2E performance gate. Exit codes: 0 pass, 1 failure, 3 report-only run that passed "
        "(--megacity/--giant/--free3d/--honest-fullscreen without --fps120)."
    )
    ap.add_argument("--analyze-log", type=Path, help="Analyze an existing AVENUE_FRAME_LOG=1 log file")
    ap.add_argument("--mode", choices=("classic", "sim", "session"), default="session")
    ap.add_argument(
        "--timeout", type=int, default=None, help="Run timeout in s (default 35, 70 with --sim, 900 with --megacity)"
    )
    ap.add_argument(
        "--sim",
        action="store_true",
        help="Sustained play: the simulation, day/night clock and automata run at speed 3 while zooming",
    )
    ap.add_argument(
        "--fps120",
        action="store_true",
        help="Tier A benchmark: decoupled 120 Hz run, game-thread CPU tick p50/p99 vs the 8.33 ms budget, "
        "plus the end-to-end frame interval, fps and skipped frames",
    )
    ap.add_argument(
        "--live",
        action="store_true",
        help="With --fps120 or --megacity: do not set AVENUE_BACKGROUND=1, so the real render thread and "
        "compositor run in a visible window (leave it alone). With --megacity also AVENUE_VSYNC=1 and no frame cap",
    )
    ap.add_argument(
        "--megacity",
        action="store_true",
        help="Big modded city benchmark on real frame intervals; add --fps120 to enforce the 120 FPS limits",
    )
    ap.add_argument(
        "--free3d",
        action="store_true",
        help="Free 3D camera benchmark: mods/camera_3d on, continuous orbit + pan + zoom; reports idle/orbit/pan "
        "p50/p99/fps and the retained-replay culling counters; add --fps120 to enforce the limits",
    )
    ap.add_argument("--with-horizon", action="store_true", help="With --free3d: also enable mods/endless_horizon")
    ap.add_argument(
        "--giant",
        action="store_true",
        help="512x512 Giant City benchmark (mods/giant_city on): load time, idle, pan and Speed 3 fps; "
        "add --fps120 to enforce the limits. Needs --region-dir (and --city-name) of the giant region",
    )
    ap.add_argument(
        "--vanilla",
        action="store_true",
        help="Run with AVENUE_VANILLA=1 / --vanilla and every Avenue mod off, for an A/B comparison "
        "against the same command without it",
    )
    home = Path.home() / "SC4Test" / "avenue-mods"
    ap.add_argument(
        "--region-dir",
        type=Path,
        default=None,
        help="With --megacity / --giant: region folder, copied before use "
        f"(default: {home / 'Regions' / 'Serpent Empire'} / {home / 'Regions' / 'Giant City'})",
    )
    ap.add_argument(
        "--plugins-dir",
        type=Path,
        default=home / "Plugins",
        help="With --megacity: plugins folder, linked into the run (default: %(default)s)",
    )
    ap.add_argument(
        "--city-name", default=None, help="With --megacity / --giant: city to open (default: Swan's Pool / Giant City)"
    )
    ap.add_argument("--city-index", type=int, help="With --megacity: city index, instead of searching by name")
    ap.add_argument(
        "--keep-log", type=Path, help="With a scenario or --honest-fullscreen: also write the run's log to this file"
    )
    ap.add_argument(
        "--honest-fullscreen",
        action="store_true",
        help="The FPS a player gets: fullscreen, visible, paused city, statistics of the presented frames; "
        "add --fps120 to enforce the limits (do not touch the window)",
    )
    ap.add_argument("--raw-csv", type=Path, help="With --honest-fullscreen --analyze-log: the run's raw present CSV")
    ap.add_argument("--keep-csv", type=Path, help="With --honest-fullscreen: also write the run's raw CSV to this file")
    ap.add_argument("--refresh-hz", type=float, default=120.0, help="With --honest-fullscreen: the display's refresh")
    ap.add_argument("--warmup", type=float, default=10.0, help="With --honest-fullscreen: seconds dropped after load")
    ap.add_argument("--vsync", action="store_true", help="With --honest-fullscreen: AVENUE_VSYNC=1 (default 0)")
    ap.add_argument(
        "--exclusive-fullscreen",
        action="store_true",
        help="With --honest-fullscreen: pass --exclusive-fullscreen for native Direct-to-Display",
    )
    ap.add_argument("--max-settled-frame-spike-ms", type=float, default=LIMITS["settled_frame_spike_ms"])
    ap.add_argument("--max-swap-draw3d-spikes", type=int, default=LIMITS["swap_draw3d_spikes"])
    ap.add_argument("--max-swap-partial-updates", type=int, default=LIMITS["swap_partial_updates"])
    ap.add_argument("--max-swap-dirty-rects", type=int, default=LIMITS["swap_dirty_rects"])
    ap.add_argument(
        "--max-major-recaptures",
        type=int,
        default=None,
        help="Major re-captures of resident slots (default 0; 2 with --sim: the growing city may edit)",
    )
    ap.add_argument(
        "--wasm-mods",
        action="store_true",
        help="WASM mod overhead A/B: a vanilla run, then one with every .citymod of --wasm-mods-dir on (isolated "
        "mods and settings folders); fails at >= --max-mod-overhead-ms per frame",
    )
    ap.add_argument("--wasm-mods-dir", type=Path, help="With --wasm-mods: the folder of .citymod packages to load")
    ap.add_argument(
        "--max-mod-overhead-ms",
        type=float,
        default=WASM_MODS_MAX_OVERHEAD_MS,
        help="With --wasm-mods: the per-frame limit of the mods' p50 and of the tick p50 delta (default %(default)s)",
    )
    ap.add_argument(
        "--ab-root",
        type=Path,
        default=None,
        help=f"With --wasm-mods: where the isolated mods/settings folders go (default {default_ab_root()})",
    )
    ap.add_argument("--vanilla-log", type=Path, help="With --wasm-mods --analyze-log: the vanilla run's saved log")
    args = ap.parse_args()
    limits = {
        "settled_frame_spike_ms": args.max_settled_frame_spike_ms,
        "swap_draw3d_spikes": args.max_swap_draw3d_spikes,
        "swap_partial_updates": args.max_swap_partial_updates,
        "swap_dirty_rects": args.max_swap_dirty_rects,
        "major_recaptures": args.max_major_recaptures
        if args.max_major_recaptures is not None
        else (2 if args.sim or args.mode == "sim" else LIMITS["major_recaptures"]),
    }

    if args.wasm_mods:
        others = [f"--{n.replace('_', '-')}" for n in ("megacity", "giant", "free3d", "honest_fullscreen", "sim",
                                                       "vanilla", "fps120") if getattr(args, n)]
        if others:
            ap.error(f"--wasm-mods is its own A/B scenario; drop {', '.join(others)}")
        if not args.max_mod_overhead_ms > 0:
            ap.error("--max-mod-overhead-ms must be positive")
        if args.analyze_log:
            if not args.vanilla_log:
                ap.error("--wasm-mods --analyze-log <modded log> needs --vanilla-log <vanilla log>")
            ok, failures, metrics = evaluate_wasm_mods_ab(
                args.vanilla_log.read_text(encoding="utf-8", errors="replace"),
                args.analyze_log.read_text(encoding="utf-8", errors="replace"),
                args.max_mod_overhead_ms,
            )
        else:
            if not args.wasm_mods_dir:
                ap.error("--wasm-mods needs --wasm-mods-dir <folder of .citymod packages>")
            ok, failures, metrics = run_wasm_mods_ab(
                args.wasm_mods_dir.expanduser(),
                seconds=args.timeout if args.timeout is not None else WASM_MODS_SECONDS,
                max_overhead_ms=args.max_mod_overhead_ms,
                ab_root=args.ab_root,
                live=args.live,
                keep_log=args.keep_log,
            )
        print_wasm_mods_ab(ok, failures, metrics)
        return 0 if ok else 1
    if args.wasm_mods_dir or args.vanilla_log or args.ab_root:
        ap.error("--wasm-mods-dir, --vanilla-log and --ab-root only apply to --wasm-mods")
    if args.raw_csv and not (args.honest_fullscreen and args.analyze_log):
        ap.error("--raw-csv only applies to --honest-fullscreen --analyze-log")
    if args.honest_fullscreen:
        if args.megacity or args.giant or args.free3d or args.sim or args.live:
            ap.error("--honest-fullscreen is its own scenario; drop --megacity/--giant/--free3d/--sim/--live")
        if args.analyze_log:
            ok, failures, metrics = analyze_honest(
                args.analyze_log.read_text(encoding="utf-8", errors="replace"), args.raw_csv,
                warmup_s=args.warmup, refresh_hz=args.refresh_hz, enforce=args.fps120,
            )
        else:
            ok, failures, metrics = run_honest(
                seconds=args.timeout if args.timeout is not None else HONEST_SECONDS,
                enforce=args.fps120,
                vanilla=args.vanilla,
                vsync=args.vsync,
                exclusive_fullscreen=args.exclusive_fullscreen,
                city_index=args.city_index if args.city_index is not None else 21,
                warmup_s=args.warmup,
                refresh_hz=args.refresh_hz,
                keep_log=args.keep_log,
                keep_csv=args.keep_csv,
            )
        print_honest(ok, failures, metrics)
        return _exit_code(ok, enforced=args.fps120)

    scenarios = [n for n in ("megacity", "giant", "free3d") if getattr(args, n)]
    if len(scenarios) > 1:
        ap.error("--megacity, --giant and --free3d are separate scenarios; pick one")
    if args.with_horizon and not args.free3d:
        ap.error("--with-horizon only applies to --free3d")
    if args.live and not (args.fps120 or scenarios):
        ap.error("--live only applies to --fps120, --megacity, --giant and --free3d")
    if args.free3d:
        if args.sim:
            ap.error("--free3d has its own phases; drop --sim")
        if args.analyze_log:
            ok, failures, metrics = analyze_free3d(
                args.analyze_log.read_text(encoding="utf-8", errors="replace"), enforce=args.fps120
            )
        else:
            ok, failures, metrics = run_free3d(
                seconds=args.timeout if args.timeout is not None else 300,
                with_horizon=args.with_horizon,
                enforce=args.fps120,
                vanilla=args.vanilla,
                live=args.live,
                city_index=args.city_index if args.city_index is not None else 21,
                keep_log=args.keep_log,
            )
        print_free3d(ok, failures, metrics)
        return _exit_code(ok, enforced=args.fps120)
    if args.megacity or args.giant:
        if args.sim:
            ap.error("--megacity and --giant have their own simulation phase; drop --sim")
        giant = args.giant
        home_dir = Path.home() / "SC4Test" / "avenue-mods"
        limits_for_run = GIANT_LIMITS if giant else MEGACITY_LIMITS
        label = "Giant City" if giant else "Megacity"
        city_name = args.city_name or ("Giant City" if giant else "Swan's Pool")
        if args.analyze_log:
            ok, failures, metrics = analyze_megacity(
                args.analyze_log.read_text(encoding="utf-8", errors="replace"),
                live=args.live, enforce=args.fps120, limits=limits_for_run,
            )
            metrics.update(label=label, vanilla=args.vanilla)
        else:
            ok, failures, metrics = run_megacity(
                region_dir=(
                    args.region_dir or home_dir / "Regions" / ("Giant City" if giant else "Serpent Empire")
                ).expanduser(),
                plugins_dir=args.plugins_dir.expanduser(),
                city_name=city_name,
                city_index=args.city_index,
                seconds=args.timeout if args.timeout is not None else 900,
                live=args.live,
                enforce=args.fps120,
                keep_log=args.keep_log,
                mods=("giant_city",) if giant else (),
                vanilla=args.vanilla,
                limits=limits_for_run,
                label=label,
            )
        print_megacity(ok, failures, metrics)
        return _exit_code(ok, enforced=args.fps120)
    if args.fps120:
        if args.analyze_log:
            ok, failures, metrics = analyze_fps120(args.analyze_log.read_text(errors="replace"), live=args.live)
        else:
            ok, failures, metrics = run_fps120(
                seconds=args.timeout if args.timeout is not None else 40, live=args.live, vanilla=args.vanilla
            )
        print_fps120(ok, failures, metrics)
        return 0 if ok else 1

    if args.analyze_log:
        text = args.analyze_log.read_text(errors="replace")
        ok, failures, metrics = analyze_log(text, mode=args.mode, limits=limits)
        print_report(f"Log Analysis ({args.analyze_log.name})", ok, failures, metrics)
        return 0 if ok else 1

    timeout = args.timeout if args.timeout is not None else (70 if args.sim else 35)
    ok, failures, metrics = run_classic_e2e(timeout_s=timeout, sim=args.sim, limits=limits, vanilla=args.vanilla)
    title = "Sustained-Play" if args.sim else "Classic Multi-Zoom VRAM"
    if args.vanilla:
        title += " [VANILLA]"
    print_report(f"{title} E2E (Big City Tutorial)", ok, failures, metrics)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
