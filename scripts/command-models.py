"""Opt-in installer for the development Mac. Never called from a command or at login."""

import argparse
import fcntl
import hashlib
import json
from pathlib import Path
import platform
import shutil
import subprocess
import sys

MODELS = json.loads((Path(__file__).resolve().parents[1] / "data/src/command_models.json").read_text())
ROOT = Path.home() / "Library/Application Support/Earshot/CommandModels"


def valid(path, size, sha):
    if path.is_symlink() or not path.is_file() or path.stat().st_size != size:
        return False
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest() == sha


def fetch(url, partial, size):
    subprocess.run([
        "/usr/bin/curl", "-q", "--fail", "--location", "--proto", "=https",
        "--proto-redir", "=https", "--max-redirs", "5", "--connect-timeout", "20",
        "--max-filesize", str(size), "--continue-at", "-", "--output", partial, url,
    ], check=True)


def manage(directory, model, op, download=fetch):
    for name, size, sha in model["files"]:
        final = directory / name
        partial = directory / (name + ".part")
        if op == "remove":
            final.unlink(missing_ok=True)
            partial.unlink(missing_ok=True)
            continue
        if valid(final, size, sha):
            print(name, "verified")
            continue
        if op == "status":
            print(name, "missing or invalid")
            continue
        if partial.is_symlink() or final.is_symlink():
            raise ValueError("Unexpected symlink in model directory.")
        if partial.exists() and partial.stat().st_size >= size and not valid(partial, size, sha):
            partial.unlink()
        if not partial.exists() or partial.stat().st_size < size:
            url = "https://huggingface.co/{}/resolve/{}/{}".format(model["repository"], model["revision"], name)
            download(url, partial, size)
        if not valid(partial, size, sha):
            partial.unlink(missing_ok=True)
            raise ValueError("Checksum or size mismatch. Download discarded.")
        partial.replace(final)
        print(name, "verified and installed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=["install", "status", "remove"])
    parser.add_argument("model", choices=MODELS)
    options = parser.parse_args()
    model = MODELS[options.model]
    print(model["repository"], model["license"], flush=True)
    if ROOT.is_symlink():
        raise ValueError("Unexpected model directory.")
    ROOT.mkdir(mode=0o700, parents=True, exist_ok=True)
    with (ROOT / ".lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if options.operation == "install":
            if platform.system() != "Darwin" or platform.machine() != "arm64":
                raise ValueError("This pilot requires Apple silicon.")
            memory = int(subprocess.check_output(["/usr/sbin/sysctl", "-n", "hw.memsize"]))
            if memory < 8 * 1024**3:
                raise ValueError("This pilot needs at least 8 GiB of memory.")
            power = subprocess.check_output(["/usr/bin/pmset", "-g", "batt"], text=True)
            if "AC Power" not in power:
                raise ValueError("Connect power before downloading the pilot model.")
            if shutil.disk_usage(ROOT).free < sum(f[1] for f in model["files"]) + 512 * 1024**2:
                raise ValueError("Insufficient free disk space.")
        manage(ROOT, model, options.operation)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit("Download interrupted. Repeat the install command to resume.")
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
