"""Exercise the packaged development host and its store using Exact's control socket."""

import json
import os
from pathlib import Path
import plistlib
import socket
import subprocess
import tempfile
import time


def request(path, op, **args):
    with socket.socket(socket.AF_UNIX) as client:
        client.settimeout(5)
        client.connect(path)
        client.sendall(json.dumps(dict(op=op, **args)).encode() + b"\n")
        with client.makefile() as stream:
            result = json.loads(stream.readline())
    if not result["ok"]:
        raise RuntimeError(f"{op} failed {result.get('error', args)}")
    return result


def wait_for(process, description, ready):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"Earshot exited with {process.returncode} waiting for {description}")
        if ready():
            return
        time.sleep(0.1)
    raise TimeoutError(f"Waiting for {description}")


def background_app(directory):
    # Exact hides its NSStatusItem in background mode. AppKit persists that
    # choice across launches, so the smoke test needs its own defaults domain.
    source = Path(__file__).resolve().parents[1] / "dist/NN Earshot Dev.app"
    subprocess.run(["codesign", "--verify", "--deep", "--strict", source], check=True)
    contents = source / "Contents"
    metadata = plistlib.loads((contents / "Info.plist").read_bytes())
    resources = contents / "Resources"
    if not metadata.get("CFBundleIconName") or not (resources / "Assets.car").is_file():
        raise RuntimeError("Missing the macOS app icon catalog")
    if not (resources / metadata["CFBundleIconFile"]).with_suffix(".icns").is_file():
        raise RuntimeError("Missing the fallback app icon")
    app = Path(directory) / "Earshot Smoke.app"
    subprocess.run(["ditto", source, app], check=True)
    info = app / "Contents/Info.plist"
    for key, value in {
        "CFBundleIdentifier": "studio.noisyneighbor.earshot.dev.smoke",
        "CFBundleDisplayName": "Earshot Smoke",
        "CFBundleName": "Earshot Smoke",
    }.items():
        subprocess.run(["plutil", "-replace", key, "-string", value, info], check=True)
    subprocess.run(["codesign", "--force", "--sign", "-", app], check=True)
    return app / "Contents/MacOS/NNEarshot"


def smoke_test(directory):
    binary = background_app(directory)
    path = directory + "/control"
    env = dict(os.environ, EXACT_AGENT="1", EARSHOT_DATA_DIR=directory + "/data")
    # EXACT_AGENT suppresses the store's process exit, so we can check native
    # shortcut dispatch on the initial window and continue in the same session.
    report = Path(directory) / "shortcuts.json"
    command = [
        binary, "--exact-background", "--exact-control-socket", path,
        "--exact-probe", report, "--exact-script", "shortcut:Meta+Q",
    ]
    with subprocess.Popen(command, env=env) as app:
        try:
            wait_for(app, "shortcut probe", report.is_file)
            script = json.loads(report.read_text())["script"]
            if script["missed"] or script["steps"] != 1:
                raise RuntimeError(f"Main window did not handle Command-Q: {script}")
            wait_for(app, "control socket", lambda: Path(path).is_socket())
            request(path, "open", url="/?scenario=populated")
            wait_for(app, "seeded meeting", lambda: "Kestrel Release Go-Ahead" in request(path, "show")["texts"])
            # Exercise the custom tray. A projected NSMenu loses these card controls.
            request(path, "press", testId="status-item")
            wait_for(app, "tray status and hotkey", lambda: {
                "Earshot", "Ready", "Your thoughts, summarized", "to dictate", "RECENT DICTATIONS",
            }.issubset(request(path, "show")["texts"]))
            request(path, "press", testId="tray-open-meetings")
            wait_for(app, "meeting list", lambda: request(path, "show")["url"] == "/meetings")
            meeting = "F7982D60-2011-4EB4-B8F4-79B5077B4385"
            request(path, "press", testId="meeting-row-" + meeting)
            wait_for(app, "meeting notes", lambda: "1 of 4 done" in request(path, "show")["texts"])
            # Mixed emphasis must reach AppKit as separate inline runs. A
            # flattened paragraph loses the bold weight even without markers.
            rendered = request(path, "show")["texts"]
            if not {"Rollout plan", "Canary:", "1.4 seconds", "Friday"}.issubset(rendered):
                raise RuntimeError("Meeting Markdown lost its inline formatting")
            request(path, "toggle", testId="notes-task-check-12")
            wait_for(app, "saved task", lambda: "2 of 4 done" in request(path, "show")["texts"])
            request(path, "scroll", testId="notes-scroll", y=550)
            request(path, "press", testId="notes-task-owner-12")
            wait_for(app, "owner choices", lambda: "Unassigned" in request(path, "show")["texts"])
            request(path, "press", testId="owner-pick-Jonas")
            saved = Path(directory) / "data" / "Meetings" / f"{meeting}.json"
            wait_for(app, "saved owner", lambda: "[x] Jonas: Finalize changelog" in saved.read_text())
            request(path, "close")
            app.wait(timeout=5)
        finally:
            if app.poll() is None:
                app.kill()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/private/tmp") as directory:
        smoke_test(directory)
    print("Earshot macOS smoke test passed")
