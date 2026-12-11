#!/usr/bin/env python3
"""avenue_qa — drive a hidden, muted Avenue (`avenue`) through its QA socket, the way a browser
automation tool drives a page: start it, look at it, click, type, move the camera, stop it.

    tools/avenue_qa.py start [--bin target/release/avenue] [--city 21|NAME] [--mods DIR] [--mods-settings DIR]
                             [--ui-theme modern-l] [--ui-dir THEME_DIR]
    tools/avenue_qa.py status                    # screen (boot/region/city), fps, frame
    tools/avenue_qa.py cities                    # the region's cities (index, name)
    tools/avenue_qa.py enter 21|NAME             # load a city from the region screen
    tools/avenue_qa.py shot /tmp/out.png         # the frame as the window shows it (3D + UI + mods)
    tools/avenue_qa.py ui [--kind button] [--grep TEXT] [--json]   # visible windows with coordinates
    tools/avenue_qa.py city                      # funds, population, date, speed, camera, mods
    tools/avenue_qa.py map /tmp/map.json         # the city's map as JSON: terrain, water, zones, networks, lots, data views
    tools/avenue_qa.py blitz query SELECTOR [--json]  # the HTML HUD's elements matching a CSS selector
    tools/avenue_qa.py blitz click SELECTOR      # a real left click in the middle of the first match
    tools/avenue_qa.py click X Y [--right]
    tools/avenue_qa.py drag X1 Y1 X2 Y2 [--steps 8] [--right]
    tools/avenue_qa.py key Alt+R                 # Shift/Ctrl/Alt/Meta + a..z 0..9 F1..F12 Escape Enter Space Plus Minus arrows ...
    tools/avenue_qa.py zoom 3 | zoom +1 | zoom -1     # a level 1..6, or a signed step
    tools/avenue_qa.py pan DX DY                 # move the view by screen pixels
    tools/avenue_qa.py rotate cw|ccw
    tools/avenue_qa.py wait FRAMES
    tools/avenue_qa.py raw '{"cmd":"ping"}'      # any protocol line (crates/avenue/src/bin/avenue/qa.rs)
    tools/avenue_qa.py stop                      # quit the game and make sure the process is gone

Every command talks to the socket given by --socket (before the subcommand), else $AVENUE_QA_SOCKET,
else /tmp/avenue_qa.sock; `start` writes the game's PID to <socket>.pid and its output to
<socket>.log. Coordinates are the game's logical screen pixels, the same as a screenshot's.
A command prints the game's JSON answer and exits 1 when the answer is not ok.

The game runs as an automated background run (window minimized, no sound, no real input reaches
it, the owner's mods and saves untouched) with the frame cap lifted to --fps (default 60).
"""
import argparse
import json
import os
import signal
import socket
import subprocess
import sys
import time

DEFAULT_SOCKET = "/tmp/avenue_qa.sock"
REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


class QaError(Exception):
    pass


def request(sock_path, command, timeout=120.0):
    """One command, one answer (a dict)."""
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.settimeout(timeout)
        try:
            s.connect(sock_path)
        except OSError as e:
            raise QaError(f"cannot connect to {sock_path}: {e} (is the game started?)") from e
        s.sendall((json.dumps(command) + "\n").encode())
        data = b""
        while not data.endswith(b"\n"):
            try:
                chunk = s.recv(1 << 16)
            except socket.timeout as e:
                raise QaError(f"no answer to {command.get('cmd')} in {timeout:.0f}s") from e
            if not chunk:
                raise QaError("the game closed the connection (it may have exited; see the log)")
            data += chunk
    return json.loads(data)


def pid_file(sock_path):
    return sock_path + ".pid"


def log_file(sock_path):
    return sock_path + ".log"


def read_pid(sock_path):
    try:
        with open(pid_file(sock_path)) as f:
            return int(f.read().strip())
    except (OSError, ValueError):
        return None


def alive(pid):
    if pid is None:
        return False
    try:
        # A child of this process that exited stays a zombie until reaped.
        done, _ = os.waitpid(pid, os.WNOHANG)
        if done == pid:
            return False
    except ChildProcessError:
        pass
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def log_tail(sock_path, lines=15):
    try:
        with open(log_file(sock_path), errors="replace") as f:
            return "".join(f.readlines()[-lines:])
    except OSError:
        return ""


def show(answer):
    print(json.dumps(answer, ensure_ascii=False))
    return 0 if answer.get("ok") else 1


def city_command(city):
    return {"cmd": "enter_city", "index": int(city)} if city.isdigit() else {"cmd": "enter_city", "name": city}


def cmd_start(args):
    sock = args.socket
    old = read_pid(sock)
    if alive(old):
        raise QaError(f"a game is already running on {sock} (pid {old}); run `stop` first")
    binary = args.bin if os.path.isabs(args.bin) else os.path.join(REPO, args.bin)
    if not os.path.exists(binary):
        raise QaError(f"{binary} not found: build it with `cargo build --release --bin avenue`")
    for stale in (sock, pid_file(sock)):
        if os.path.exists(stale):
            os.remove(stale)
    env = dict(os.environ)
    env.update({
        "AVENUE_BACKGROUND": "1",
        "AVENUE_MUTE": "1",
        "AVENUE_QA_SOCKET": sock,
        # An automated run keeps the original 30/20/15 fps cap; QA wants the live frame rate.
        "AVENUE_FPS_DECOUPLE": "1",
        "AVENUE_MAX_FPS": str(args.fps),
    })
    # The HTML HUD (a build with `--features blitz-ui`); without --ui-theme the game keeps its classic UI.
    env.pop("AVENUE_HTML_UI", None)
    env.pop("AVENUE_HTML_UI_DIR", None)
    # Classic is the default; say so explicitly so a stray theme never leaks in.
    env["AVENUE_HTML_UI"] = args.ui_theme or "classic"
    if args.ui_dir:
        env["AVENUE_HTML_UI_DIR"] = os.path.abspath(args.ui_dir)
    if args.mods:
        env["AVENUE_MODS"] = os.path.abspath(args.mods)
    if args.mods_settings:
        env["AVENUE_MODS_SETTINGS"] = os.path.abspath(args.mods_settings)
    with open(log_file(sock), "wb") as log:
        proc = subprocess.Popen([binary] + args.game_args, env=env, stdin=subprocess.DEVNULL, stdout=log,
                                stderr=subprocess.STDOUT, start_new_session=True, cwd=REPO)
    with open(pid_file(sock), "w") as f:
        f.write(str(proc.pid))
    print(f"pid {proc.pid} (log {log_file(sock)})", flush=True)
    deadline = time.time() + args.timeout
    status = None
    while time.time() < deadline:
        if proc.poll() is not None:
            raise QaError(f"the game exited with {proc.returncode} during the boot:\n{log_tail(sock)}")
        if os.path.exists(sock):
            try:
                status = request(sock, {"cmd": "ping"}, timeout=30)
            except QaError:
                status = None
            # The splash is up for a few seconds before the region screen.
            if status and status.get("mode") != "boot":
                break
        time.sleep(0.25)
    else:
        raise QaError(f"the game did not reach the region screen in {args.timeout}s (still running, pid {proc.pid}):\n"
                      f"{log_tail(sock)}")
    if args.city is not None:
        status = request(sock, city_command(args.city), timeout=args.timeout + 600)
        if not status.get("ok"):
            return show(status)
        # A few frames more: the first city frames still fill in terrain and buildings.
        request(sock, {"cmd": "wait_frames", "count": 30})
        status = request(sock, {"cmd": "ping"})
    return show(status)


def cmd_stop(args):
    sock = args.socket
    pid = read_pid(sock)
    answer = None
    try:
        answer = request(sock, {"cmd": "quit"}, timeout=20)
    except QaError as e:
        print(f"quit not delivered: {e}", file=sys.stderr)
    how = "clean exit"
    if pid is not None:
        deadline = time.time() + args.timeout
        while alive(pid) and time.time() < deadline:
            time.sleep(0.2)
        # Only the PID this tool started is ever signalled.
        if alive(pid):
            how = "terminated (SIGTERM)"
            os.kill(pid, signal.SIGTERM)
            time.sleep(3)
        if alive(pid):
            how = "killed (SIGKILL)"
            os.kill(pid, signal.SIGKILL)
    for stale in (sock, pid_file(sock)):
        if os.path.exists(stale):
            os.remove(stale)
    print(json.dumps({"ok": True, "pid": pid, "exit": how if pid is not None else "no pid file",
                      "quit_answered": bool(answer and answer.get("ok"))}))
    return 0


def cmd_ui(args):
    answer = request(args.socket, {"cmd": "inspect_ui"})
    if not answer.get("ok") or args.json:
        return show(answer)
    windows = answer["windows"]
    if args.kind:
        windows = [w for w in windows if w["kind"] == args.kind]
    if args.grep:
        needle = args.grep.lower()
        windows = [w for w in windows if needle in (w["text"] + " " + w["tip"]).lower()]
    print(f"{answer.get('mode')} screen, {len(windows)} visible windows  (id kind [l,t,r,b] center  \"text\" / tip)")
    filtered = bool(args.kind or args.grep)
    for w in windows:
        l, t, r, b = w["rect"]
        label = json.dumps(w["text"], ensure_ascii=False) if w["text"] else ""
        tip = f" / {' '.join(w['tip'].split())}" if w["tip"] else ""
        off = "" if w["enabled"] else " (disabled)"
        indent = "" if filtered else "  " * w["depth"]
        print(f"{indent}0x{w['id']:08x} {w['kind']} [{l},{t},{r},{b}] center {(l + r) // 2},{(t + b) // 2}"
              f"{off} {label}{tip}".rstrip())
    return 0


def cmd_blitz(args):
    command = {"cmd": "hud_query" if args.action == "query" else "hud_click", "selector": args.selector}
    answer = request(args.socket, command)
    if not answer.get("ok") or args.json:
        return show(answer)
    nodes = answer["nodes"]
    print(f"theme {answer['theme']} on {answer['backend']}, layer {answer['size'][0]}x{answer['size'][1]} "
          f"at {answer['scale']}x, {answer['renders']} renders, {answer['paints']} paints in {answer['frames']} frames "
          f"(update {answer['update_us']} us/frame, paint {answer['paint_us']} us), {len(answer['errors'])} errors, "
          f"{len(nodes)} match(es)  (tag#id.class [l,t,r,b] center  \"text\"  actions)")
    for error in answer["errors"]:
        print(f"  error: {error}")
    for n in nodes:
        l, t, r, b = n["rect"]
        name = n["tag"] + (f"#{n['id']}" if n["id"] else "") + "".join(f".{c}" for c in n["class"].split())
        text = json.dumps(" ".join(n["text"].split()), ensure_ascii=False) if n["text"].strip() else ""
        actions = "  " + " ".join(n["actions"]) if n["actions"] else ""
        print(f"{name} [{l},{t},{r},{b}] center {(l + r) // 2},{(t + b) // 2} {text}{actions}".rstrip())
    return 0


def cmd_zoom(args):
    value = args.value
    if value[:1] in "+-":
        return show(request(args.socket, {"cmd": "zoom", "delta": int(value)}))
    return show(request(args.socket, {"cmd": "zoom_to", "level": int(value)}))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--socket", default=os.environ.get("AVENUE_QA_SOCKET", DEFAULT_SOCKET),
                   help=f"the QA socket (default $AVENUE_QA_SOCKET or {DEFAULT_SOCKET})")
    sub = p.add_subparsers(dest="command", required=True)

    s = sub.add_parser("start", help="start a hidden, muted game and wait until it is ready")
    s.add_argument("--bin", default="target/release/avenue")
    s.add_argument("--socket", default=argparse.SUPPRESS)
    s.add_argument("--city", help="enter this city (region index or name) and wait for the city view")
    s.add_argument("--mods", help="the mods folder (AVENUE_MODS)")
    s.add_argument("--mods-settings", help="the mods' settings folder (AVENUE_MODS_SETTINGS)")
    s.add_argument("--ui-theme", help="the HTML HUD's theme (AVENUE_HTML_UI), e.g. modern-l; default: the classic UI")
    s.add_argument("--ui-dir", help="a theme folder to load and hot-reload (AVENUE_HTML_UI_DIR)")
    s.add_argument("--fps", type=int, default=60, help="frame cap of the hidden run (default 60)")
    s.add_argument("--timeout", type=float, default=240.0, help="seconds to wait for the region screen")
    s.add_argument("game_args", nargs="*", help="arguments for the game (after --), e.g. -r1280x800x32")
    s.set_defaults(run=cmd_start)

    s = sub.add_parser("stop", help="quit the game and make sure the process is gone")
    s.add_argument("--timeout", type=float, default=30.0)
    s.set_defaults(run=cmd_stop)

    def simple(name, help_text, build, arguments=()):
        s = sub.add_parser(name, help=help_text)
        for names, kwargs in arguments:
            s.add_argument(*names, **kwargs)
        s.set_defaults(run=lambda a: show(request(a.socket, build(a), timeout=getattr(a, "wait", 120.0))))

    integer = {"type": int}
    simple("status", "screen, fps and frame", lambda a: {"cmd": "ping"})
    simple("cities", "the region's cities", lambda a: {"cmd": "list_cities"})
    simple("enter", "load a city (region index or name)", lambda a: dict(city_command(a.city)),
           [(("city",), {}), (("--wait",), {"type": float, "default": 900.0})])
    simple("shot", "write the current frame as a PNG", lambda a: {"cmd": "screenshot", "path": os.path.abspath(a.path)},
           [(("path",), {})])
    simple("city", "funds, population, date, speed, camera, mods", lambda a: {"cmd": "inspect_city"})
    simple("map", "write the city's map as JSON (terrain, water, zones, networks, lots, data views, view corners)",
           lambda a: {"cmd": "city_map", "path": os.path.abspath(a.path)}, [(("path",), {})])
    simple("click", "click at a screen point",
           lambda a: {"cmd": "click", "x": a.x, "y": a.y, "button": "right" if a.right else "left"},
           [(("x",), integer), (("y",), integer), (("--right",), {"action": "store_true"})])
    simple("drag", "press, move and release",
           lambda a: {"cmd": "drag", "x1": a.x1, "y1": a.y1, "x2": a.x2, "y2": a.y2, "steps": a.steps,
                      "button": "right" if a.right else "left"},
           [(("x1",), integer), (("y1",), integer), (("x2",), integer), (("y2",), integer),
            (("--steps",), {"type": int, "default": 8}), (("--right",), {"action": "store_true"})])
    simple("key", "press a key combination", lambda a: {"cmd": "key", "key": a.combo}, [(("combo",), {})])
    simple("pan", "move the view by screen pixels", lambda a: {"cmd": "pan", "dx": a.dx, "dy": a.dy},
           [(("dx",), integer), (("dy",), integer)])
    simple("rotate", "turn the view a quarter", lambda a: {"cmd": "rotate", "dir": a.dir},
           [(("dir",), {"choices": ["cw", "ccw"]})])
    simple("wait", "wait rendered frames", lambda a: {"cmd": "wait_frames", "count": a.frames},
           [(("frames",), integer)])
    simple("raw", "send one protocol line", lambda a: json.loads(a.line),
           [(("line",), {}), (("--wait",), {"type": float, "default": 900.0})])

    s = sub.add_parser("ui", help="visible windows with their coordinates")
    s.add_argument("--kind", help="only this kind (button, text, text_edit, list_box, window, ...)")
    s.add_argument("--grep", help="only windows whose text or tooltip contains this")
    s.add_argument("--json", action="store_true", help="the raw answer")
    s.set_defaults(run=cmd_ui)

    s = sub.add_parser("blitz", help="the HTML HUD: list or click the elements matching a CSS selector")
    s.add_argument("action", choices=["query", "click"])
    s.add_argument("selector")
    s.add_argument("--json", action="store_true", help="the raw answer")
    s.set_defaults(run=cmd_blitz)

    s = sub.add_parser("zoom", help="a level (1..6) or a signed step (+1, -1)")
    s.add_argument("value")
    s.set_defaults(run=cmd_zoom)

    args = p.parse_args()
    try:
        return args.run(args)
    except QaError as e:
        print(json.dumps({"ok": False, "error": str(e)}))
        return 1


if __name__ == "__main__":
    sys.exit(main())
