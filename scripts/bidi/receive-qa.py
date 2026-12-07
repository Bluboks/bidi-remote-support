#!/usr/bin/env python3
"""Receive the one approved Windows QA build, prove its provenance, then delete its Actions artifact."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import struct
import subprocess
from datetime import datetime, timezone

REPO = "Bluboks/bidi-remote-support"
NAME = "bidi-remote-support-1.5.4-windows-x64-unsigned.exe"
FILES = {NAME, "SHA256SUMS.txt", "release-manifest.json"}


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def gh(*args):
    return subprocess.check_output(["gh", *args], text=True)


def api(path):
    return json.loads(gh("api", f"repos/{REPO}/{path}"))


def require_unsigned_pe(path):
    with path.open("rb") as file:
        dos = file.read(64)
        require(dos[:2] == b"MZ", "Not an MZ executable")
        file.seek(struct.unpack_from("<I", dos, 60)[0])
        header = file.read(24 + 160)
        require(header[:6] == b"PE\0\0\x64\x86", "Not a Windows x64 PE")
        require(struct.unpack_from("<H", header, 24)[0] == 0x20B, "Not PE32+")
        cert_offset, cert_size = struct.unpack_from("<II", header, 24 + 112 + 4 * 8)
        require((cert_offset, cert_size) == (0, 0), "QA PE has an Authenticode certificate table")


def verify(directory, expected):
    require({p.name for p in directory.iterdir()} == FILES, "Unexpected artifact file set")
    require(all(p.is_file() and not p.is_symlink() for p in directory.iterdir()), "Non-regular QA file")
    exe = directory / NAME
    require_unsigned_pe(exe)
    with exe.open("rb") as file:
        sha = hashlib.file_digest(file, "sha256").hexdigest()
    expected |= {"bytes": exe.stat().st_size, "sha256": sha}
    manifest = json.loads((directory / "release-manifest.json").read_text(encoding="utf-8-sig"))
    require(manifest == expected and manifest["signed"] is False, "Manifest fields or SHA-256 differ")
    digest = (directory / "SHA256SUMS.txt").read_text(encoding="ascii")
    require(digest == f"{sha}  {NAME}\n", "SHA256SUMS.txt differs from the EXE")
    return sha


def receive(run_id, commit, root):
    require(re.fullmatch(r"[a-f0-9]{40}", commit), "Require a full source commit SHA")
    tag = f"bidi-qa-{commit}"
    run_path = f"actions/runs/{run_id}"
    run = api(run_path)
    require(run["conclusion"] == "success" and run["head_sha"] == commit
            and run["head_branch"] == "bidi-main"
            and run["path"] == ".github/workflows/build-windows-portable.yml", "Unexpected GitHub Actions run")
    require(api(f"git/ref/tags/{tag}")["object"]["sha"] == commit, "Source tag does not match")
    artifacts = api(f"{run_path}/artifacts")["artifacts"]
    artifact_name = f"bidi-windows-x64-{commit}"
    matches = [a for a in artifacts if a["name"] == artifact_name and not a["expired"]]
    require(len(matches) == 1, "Expected exactly one unexpired EXE artifact")
    artifact = matches[0]
    duration = datetime.fromisoformat(artifact["expires_at"]) - datetime.fromisoformat(artifact["created_at"])
    require(0 < duration.total_seconds() <= 86400, f"Expected one-day retention, got {duration}")
    key = base64.b64decode((Path(__file__).parent / "qa-public-key.txt").read_text().strip(), validate=True)
    expected = {
        "version": "1.5.4", "platform": "windows-x64", "file": NAME, "signed": False,
        "publisher": None, "sourceCommit": commit, "sourceTag": tag, "rendezvous": "remote.bidi.co.kr",
        "publicKeySha256": hashlib.sha256(key).hexdigest(),
    }
    root.mkdir(parents=True, exist_ok=True, mode=0o700)
    require(not root.is_symlink() and root.stat().st_mode & 0o777 == 0o700, "QA root must be a real 0700 directory")
    directory = root / str(run_id)
    directory.mkdir(mode=0o700)
    gh("run", "download", str(run_id), "-R", REPO, "--name", artifact_name, "--dir", str(directory))
    sha = verify(directory, expected)
    artifact_id = artifact["id"]
    endpoint = f"repos/{REPO}/actions/artifacts/{artifact_id}"
    # Next external operation after verifying the received bytes is deletion.
    gh("api", "--method", "DELETE", endpoint)
    lookup = subprocess.run(["gh", "api", "--include", endpoint], text=True, capture_output=True)
    require(lookup.returncode != 0 and re.search(r"\bHTTP/\S+ 404\b", lookup.stdout),
            f"Expected HTTP 404 after artifact deletion: {lookup.stdout}\n{lookup.stderr}")
    remaining = api(f"{run_path}/artifacts")["artifacts"]
    require(not any(a["name"] == artifact_name for a in remaining), "EXE artifact is still listed")
    require(not api("releases"), "Unexpected public GitHub Release")
    receipt = {
        "run": run["html_url"], "artifactId": artifact_id, "sha256": sha,
        "bytes": expected["bytes"], "commit": commit, "sourceTag": tag,
        "deletedHttpStatus": 404, "matchingArtifacts": 0,
        "verifiedAt": datetime.now(timezone.utc).isoformat(),
    }
    (directory / "qa-receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps(receipt, indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=int)
    parser.add_argument("commit")
    parser.add_argument("--directory", type=Path, default=Path.home() / ".local/state/bidi-remote-support-qa")
    args = parser.parse_args()
    os.umask(0o077)
    receive(args.run, args.commit, args.directory)
