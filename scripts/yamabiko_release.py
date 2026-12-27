"""Resolve the Windows kernel archive for the TSUI release packager."""
import json
import os
import re
import urllib.request

REPO = "AFK-in-RL/yamabiko"
STABLE = r"v[0-9]+\.[0-9]+(?:\.[0-9]+)?"
SHA256 = r"[0-9a-f]{64}"


def resolve(release, requested=None):
    tag = release["tag_name"]
    if (release["draft"] or release["prerelease"] or not re.fullmatch(STABLE, tag)
            or (requested and requested != tag)):
        raise ValueError(f"not the requested stable Yamabiko release: {tag}")
    name = f"yamabiko-{tag[1:]}-windows-amd64.zip"
    assets = [a for a in release["assets"] if a["name"] == name]
    if len(assets) != 1:
        raise ValueError(f"expected one {name} in {tag}")
    digest = assets[0].get("digest") or ""
    if not re.fullmatch(f"sha256:{SHA256}", digest):
        raise ValueError(f"missing or invalid GitHub SHA256 for {name}")
    return tag, digest[7:]


def kernel(env):
    version = env.get("YAMABIKO_VERSION")
    expected = env.get("YAMABIKO_SHA256", "").lower()
    if "YAMABIKO_ZIP" in env:
        if not (re.fullmatch(STABLE + r"(?:-perf\.[0-9]+)?", version or "")
                and re.fullmatch(SHA256, expected)):
            raise ValueError("YAMABIKO_ZIP requires YAMABIKO_VERSION and YAMABIKO_SHA256")
        return version, expected
    if version is not None and not re.fullmatch(STABLE, version):
        raise ValueError("expected a stable YAMABIKO_VERSION such as v312.25")
    endpoint = f"tags/{version}" if version else "latest"
    url = f"https://api.github.com/repos/{REPO}/releases/{endpoint}"
    try:
        with urllib.request.urlopen(url, timeout=30) as response:
            tag, digest = resolve(json.load(response), version)
    except (OSError, ValueError, KeyError, TypeError) as exc:
        raise SystemExit(f"Cannot resolve Yamabiko release at {url}: {exc}") from exc
    if expected and expected != digest:
        raise ValueError(f"YAMABIKO_SHA256 disagrees with GitHub for {tag}")
    return tag, digest


if __name__ == "__main__":
    print(*kernel(os.environ))
