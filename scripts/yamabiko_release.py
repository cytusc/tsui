"""Resolve GitHub release archives for packaging and deployment."""
import json
import os
import re
import urllib.request

REPO = "AFK-in-RL/yamabiko"
STABLE = r"v[0-9]+\.[0-9]+(?:\.[0-9]+)?"
SHA256 = r"[0-9a-f]{64}"
WINDOWS_ARCHIVE = "yamabiko-{version}-windows-amd64.zip"


def resolve(release, requested=None, *, pattern=STABLE, filename=WINDOWS_ARCHIVE):
    tag = release["tag_name"]
    if (release["draft"] is not False or release["prerelease"] is not False
            or not re.fullmatch(pattern, tag) or (requested and requested != tag)):
        raise ValueError(f"not the requested release: {tag}")
    name = filename.format(tag=tag, version=tag[1:])
    assets = [a for a in release["assets"] if a["name"] == name]
    if len(assets) != 1:
        raise ValueError(f"expected one {name} in {tag}")
    digest = assets[0].get("digest") or ""
    if not re.fullmatch(f"sha256:{SHA256}", digest):
        raise ValueError(f"missing or invalid GitHub SHA256 for {name}")
    return tag, digest[7:]


def release_asset(repo, version, filename, pattern=STABLE):
    if version is not None and not re.fullmatch(pattern, version):
        raise ValueError(f"invalid version for {repo}: {version}")
    endpoint = f"tags/{version}" if version else "latest"
    url = f"https://api.github.com/repos/{repo}/releases/{endpoint}"
    try:
        with urllib.request.urlopen(url, timeout=30) as response:
            release = json.load(response)
        tag, digest = resolve(release, version, pattern=pattern, filename=filename)
    except (OSError, ValueError, KeyError, TypeError) as exc:
        raise ValueError(f"Cannot resolve release at {url}: {exc}") from exc
    return tag, filename.format(tag=tag, version=tag[1:]), digest


def kernel(env):
    version = env.get("YAMABIKO_VERSION")
    expected = env.get("YAMABIKO_SHA256", "").lower()
    if "YAMABIKO_ZIP" in env:
        if not (re.fullmatch(STABLE + r"(?:-perf\.[0-9]+)?", version or "")
                and re.fullmatch(SHA256, expected)):
            raise ValueError("YAMABIKO_ZIP requires YAMABIKO_VERSION and YAMABIKO_SHA256")
        return version, expected
    tag, _, digest = release_asset(REPO, version, WINDOWS_ARCHIVE)
    if expected and expected != digest:
        raise ValueError(f"YAMABIKO_SHA256 disagrees with GitHub for {tag}")
    return tag, digest


if __name__ == "__main__":
    try:
        print(*kernel(os.environ))
    except ValueError as exc:
        raise SystemExit(str(exc)) from exc
