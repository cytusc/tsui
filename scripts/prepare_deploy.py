"""Prepare verified release archives without touching a running installation."""
import argparse
import hashlib
import tempfile
import urllib.request
from pathlib import Path

from scripts.yamabiko_release import REPO, STABLE, release_asset

PERF = STABLE + r"-perf\.[0-9]+"


def plan(target, tsui=None, kernel=None):
    server = target.startswith("server-")
    standalone = server or target.startswith("client-")
    if standalone and tsui:
        raise ValueError("独立部署不包含 TSUI，请去掉 --tsui")
    if target == "windows-x64" and kernel:
        raise ValueError("Windows 包已内置官方内核，其他渠道请在设置页切换")
    assets = []
    if not standalone:
        platform = "windows-x64.zip" if target == "windows-x64" else "linux-arm64.tar.gz"
        repo = "cytusc/tsui"
        assets.append((repo, *release_asset(repo, tsui, "tsui-{tag}-" + platform)))
        if target == "windows-x64":
            return assets
    channel = kernel or ("custom" if standalone else "official")
    assets.append(linux_kernel(target.split("-")[1], channel, server))
    return assets


def linux_kernel(arch, kernel, server):
    custom = kernel == "custom" or "-perf." in kernel
    if server and not custom:
        raise ValueError("自编译服务端需要 custom 或 v版本-perf.序号")
    version = None if kernel in ("official", "custom") else kernel
    repo = "cytusc/tsubasa" if server else ("cytusc/yamabiko" if custom else REPO)
    name = repo.split("/")[1] + "-{version}-linux-" + arch + ".tar.gz"
    return repo, *release_asset(repo, version, name, PERF if custom else STABLE)


def download_asset(repo, tag, name, expected, stage):
    url = f"https://github.com/{repo}/releases/download/{tag}/{name}"
    digest = hashlib.sha256()
    with urllib.request.urlopen(url, timeout=120) as response, (stage / name).open("xb") as out:
        while chunk := response.read(1024 * 1024):
            digest.update(chunk)
            out.write(chunk)
    if digest.hexdigest() != expected:
        raise ValueError(f"{name} SHA256 校验失败")


def prepare(assets, dest):
    if dest.exists():
        raise FileExistsError(f"目录已存在，请使用新的输出目录：{dest}")
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as temp:
        stage = Path(temp) / "packages"
        stage.mkdir()
        sums = []
        for repo, tag, name, expected in assets:
            download_asset(repo, tag, name, expected, stage)
            sums.append(f"{expected}  {name}\n")
        (stage / "SHA256SUMS").write_bytes("".join(sums).encode("ascii"))
        stage.rename(dest)


def main():
    parser = argparse.ArgumentParser(description="按部署目标下载并校验正式发布包，不安装或启动服务")
    parser.add_argument("target", choices=("windows-x64", "gateway-arm64", "client-amd64", "client-arm64",
                                           "server-amd64", "server-arm64"))
    parser.add_argument("--tsui", help="固定 TSUI 标签，例如 v0.2.11")
    parser.add_argument("--kernel", help="official、custom 或具体标签，例如 v313.05-perf.3")
    parser.add_argument("--output", type=Path, help="输出到尚不存在的目录")
    parser.add_argument("--check", action="store_true", help="只检查线上版本、文件名和摘要，不下载归档")
    args = parser.parse_args()
    try:
        assets = plan(args.target, args.tsui, args.kernel)
        for repo, tag, name, digest in assets:
            print(repo, tag, name, digest, flush=True)
        if not args.check:
            dest = args.output or Path("dist/deploy") / args.target
            prepare(assets, dest)
            print(f"已校验 {len(assets)} 个发布包，保存在 {dest}")
    except (OSError, ValueError) as exc:
        parser.exit(1, f"准备部署包失败：{exc}\n")


if __name__ == "__main__":
    main()
