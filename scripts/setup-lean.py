"""Build the pinned Lean image with the toolchain for the Docker server's architecture."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import urllib.request

VERSION = "4.24.0"
IMAGE = f"welkin-lean:{VERSION}"
RELEASES = {
    "amd64": ("linux", "b14f5e5159219dd1a1956c3b806813319f5e94ccd5bdfd56f54520609a5bb5ec"),
    "arm64": ("linux_aarch64", "237f8ef43fb40d16681871fb04b2c56f023afc02a5a3877831d35dd493823c23"),
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, help="Use an already downloaded official .tar.zst")
    args = parser.parse_args()
    docker = os.environ.get("WELKIN_DOCKER_BIN") or "docker"
    arch = subprocess.check_output([docker, "version", "--format", "{{.Server.Arch}}"], text=True).strip()
    if arch not in RELEASES:
        parser.error(f"Unsupported Docker architecture: {arch}")
    platform, digest = RELEASES[arch]
    name = f"lean-{VERSION}-{platform}"
    url = f"https://github.com/leanprover/lean4/releases/download/v{VERSION}/{name}.tar.zst"
    dockerfile = Path(__file__).resolve().parents[1] / "docker" / "Dockerfile.lean"

    with tempfile.TemporaryDirectory(prefix="welkin-lean-") as tmp:
        context = Path(tmp)
        archive = context / "toolchain.tar.zst"
        if args.archive:
            shutil.copyfile(args.archive, archive)
        else:
            print(f"Downloading {url}", flush=True)
            with urllib.request.urlopen(url, timeout=120) as response, archive.open("wb") as output:
                shutil.copyfileobj(response, output)
        checksum = hashlib.sha256()
        with archive.open("rb") as stream:
            for chunk in iter(lambda: stream.read(1024 * 1024), b""):
                checksum.update(chunk)
        if checksum.hexdigest() != digest:
            raise SystemExit("The toolchain archive failed SHA-256 verification.")
        shutil.copyfile(dockerfile, context / "Dockerfile")
        subprocess.run([docker, "build", "--build-arg", f"LEAN_DIST={name}", "-t", IMAGE, str(context)], check=True)
    args = [docker, "run", "--rm", "-i", "--network", "none", "--read-only",
            "--cap-drop", "ALL", "--security-opt", "no-new-privileges", IMAGE, "--stdin"]
    subprocess.run(args, input=b"import Std\nexample : (1 : Nat) + 1 = 2 := by rfl\n", check=True)
    print(f"{IMAGE} is ready.")


if __name__ == "__main__":
    main()
