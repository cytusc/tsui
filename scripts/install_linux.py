"""Linux installation and standalone service maintenance for the TSUI release zipapp."""
import argparse
import getpass
import ipaddress
import os
import platform
import secrets
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

from scripts.prepare_deploy import plan, prepare
from scripts.upgrade_linux import maintain

BIN = Path("/usr/local/bin")
UNITS = Path("/etc/systemd/system")
CONFIG = Path("/etc/tsubasa")
ROLES = {"tsui": "gateway", "yamabiko": "client", "tsubasa": "server"}


def target(role, machine):
    arch = {"aarch64": "arm64", "arm64": "arm64", "x86_64": "amd64", "amd64": "amd64"}.get(machine.lower())
    if not arch or (role == "tsui" and arch != "arm64"):
        raise ValueError(f"{role} 暂无 Linux {machine} 安装包，TSUI 网关仅支持 ARM64")
    return f"{ROLES[role]}-{arch}"


def run(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def preflight(role):
    if sys.platform != "linux" or os.geteuid() != 0:
        raise ValueError("请在 Linux 上以 root 或 sudo 执行")
    if not Path("/run/systemd/system").is_dir() or not Path("/dev/net/tun").exists():
        raise ValueError("需要已启动的 systemd 和 /dev/net/tun")
    tools = ["systemctl", "ip"]
    if role == "tsui":
        tools += ["bash", "curl", "iptables", "nft", "setpriv", "systemd-analyze", "sysctl", "timeout"]
    elif role == "tsubasa":
        tools.append("iptables")
    missing = [tool for tool in tools if not shutil.which(tool)]
    if missing:
        raise ValueError("缺少命令：" + ", ".join(missing))
    if not hasattr(tarfile, "data_filter"):
        raise ValueError("请更新系统 Python 3 至包含 tarfile 安全解包补丁的版本")


def require_new(paths):
    for path in paths:
        if path.exists() or path.is_symlink():
            raise FileExistsError(f"已有 {path}，本命令只用于首次安装，未覆盖现有文件")


def network():
    addresses = run("ip", "-4", "-o", "addr", "show", "dev", "eth0", "scope", "global",
                    capture_output=True, text=True).stdout.splitlines()
    routes = run("ip", "-4", "route", "show", "default", "dev", "eth0",
                 capture_output=True, text=True).stdout.splitlines()
    address = addresses[0].split() if len(addresses) == 1 else []
    route = routes[0].split() if len(routes) == 1 else []
    if (len(address) < 4 or address[2] != "inet" or "dynamic" in address
            or len(route) < 3 or route[:2] != ["default", "via"]):
        raise ValueError("无法唯一确定 eth0 静态地址和默认网关，请按 Linux 手动安装指南配置 network.toml")
    host = ipaddress.IPv4Interface(address[3])
    router = ipaddress.IPv4Address(route[2])
    private = any(host.ip in ipaddress.IPv4Network(cidr) for cidr in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"))
    if not private or host.network.prefixlen != 24 or router not in host.network or router == host.ip:
        raise ValueError("TSUI 需要 eth0 上的静态私网 /24 地址和同网段路由器")
    return f'address = "{host}"\nrouter = "{router}"\n'


def unpack(archive, work):
    directory = work / archive.name.removesuffix(".tar.gz")
    with tarfile.open(archive, "r:gz") as tar:
        for member in tar:
            path = Path(member.name)
            if (not (member.isfile() or member.isdir()) or ".." in path.parts
                    or not path.parts or path.parts[0] != directory.name):
                raise ValueError(f"{archive.name} 目录结构异常")
            tar.extract(member, work, filter="data")
    return directory


def gateway(ui, core, settings):
    (ui / "network.toml").write_text(settings, encoding="ascii")
    run("bash", "install.sh", cwd=ui, env={**os.environ, "YAMABIKO": str(core / "yamabiko")})
    run("systemctl", "is-active", "--quiet", "tsu-web.socket")
    print("已安装 TSUI。请在网关本机打开 http://127.0.0.1:8787 添加节点，尚未接管终端。")


def server_config(package, binary):
    host = input("客户端可达的服务端域名或 IP（可含端口）：").strip()
    if not host or any(c.isspace() for c in host) or "://" in host or "@" in host:
        raise ValueError("请填写服务端地址，不要填写节点链接")
    template = (package / "deploy/systemd/tun.env.example").read_text(encoding="utf-8")
    flags, = [s.split("=", 1)[1] for s in template.splitlines() if s.startswith("TSUBASA_FLAGS=")]
    password = secrets.token_hex(32)
    link = run(binary, *flags.split(), "-link", host, capture_output=True,
               env={**os.environ, "TSUBASA_PASSWORD": password}).stdout
    if not link.startswith(b"tsubasa://"):
        raise ValueError("生成节点链接失败")
    config = f"TSUBASA_PASSWORD={password}\nTSUBASA_FLAGS={flags}\n"
    return {CONFIG / "tun.env": config.encode(), CONFIG / "node.txt": link}


def client_config(binary, work):
    if not sys.stdin.isatty():
        raise ValueError("请使用交互终端输入节点或订阅")
    link = getpass.getpass("粘贴节点链接或订阅地址（输入不回显）：").strip()
    if not link:
        raise ValueError("未提供节点或订阅地址")
    config = work / "yamabiko.toml"
    run(binary, "-config", config, "-init", input=(link + "\n").encode(), capture_output=True)
    return {CONFIG / "yamabiko.toml": config.read_bytes()}


def service(package, name, configs):
    unit = name + ".service"
    files = [(BIN / name, (package / name).read_bytes(), 0o755),
             (UNITS / unit, (package / "deploy/systemd" / unit).read_bytes(), 0o644)]
    files.extend((path, data, 0o600) for path, data in configs.items())
    CONFIG.mkdir(mode=0o700, exist_ok=True)
    BIN.mkdir(mode=0o755, parents=True, exist_ok=True)
    created = []
    try:
        for path, data, mode in files:
            with path.open("xb") as out:
                created.append(path)
                out.write(data)
            path.chmod(mode)
        run("systemctl", "daemon-reload")
        run("systemctl", "enable", "--now", unit)
        run("systemctl", "is-active", "--quiet", unit)
    except (OSError, subprocess.CalledProcessError, KeyboardInterrupt) as exc:
        if UNITS / unit in created:
            stopped = subprocess.run(["systemctl", "disable", "--now", unit], check=False)
            if stopped.returncode:
                raise RuntimeError(f"无法确认 {unit} 已停止，已保留安装文件，请检查服务状态") from exc
        for path in reversed(created):
            path.unlink(missing_ok=True)
        subprocess.run(["systemctl", "daemon-reload"], check=False)
        raise
    print(f"{unit} 已启动并设为开机启动。查看状态：systemctl status {unit}")
    if name == "tsubasa-tun":
        print("节点链接保存在 /etc/tsubasa/node.txt，仅供管理员读取。请勿公开分享。")


def download(assets, work):
    prepare(assets, work / "downloads")
    return [unpack(work / "downloads" / item[2], work) for item in assets]


def install(role, assets):
    preflight(role)
    with tempfile.TemporaryDirectory(prefix="tsui-install-") as tmp:
        work = Path(tmp)
        if role == "tsui":
            units = ("tsu-gateway.service", "tsu-web.service", "tsu-web.socket", "tsu-web-proxy.service")
            require_new([Path("/etc/tsu"), Path("/opt/tsu"), BIN / "tsu", *(UNITS / n for n in units)])
            settings = network()
            ui, core = download(assets, work)
            gateway(ui, core, settings)
            return
        name = "tsubasa-tun" if role == "tsubasa" else "yamabiko"
        configs = ["tun.env", "node.txt"] if role == "tsubasa" else ["yamabiko.toml", "yamabiko.env"]
        require_new([BIN / name, UNITS / (name + ".service"), *(CONFIG / n for n in configs)])
        package, = download(assets, work)
        binary = package / name
        config = server_config(package, binary) if role == "tsubasa" else client_config(binary, work)
        service(package, name, config)


def main():
    parser = argparse.ArgumentParser(description="安装 TSUI 网关，或安装、升级和回退独立客户端与服务端")
    parser.add_argument("role", choices=ROLES)
    parser.add_argument("--kernel", help="指定内核渠道或发行标签")
    parser.add_argument("--check", action="store_true", help="只查询发布包，不下载或安装")
    parser.add_argument("--tsui", help="固定网关应用版本，例如 v0.2.11")
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--upgrade", action="store_true", help="备份并升级运行中的独立服务")
    action.add_argument("--rollback", action="store_true", help="离线恢复上次升级前的独立程序")
    args = parser.parse_args()
    try:
        if (args.upgrade or args.rollback) and args.role == "tsui":
            parser.error("TSUI 网关请使用面板的签名更新功能")
        name = "tsubasa-tun" if args.role == "tsubasa" else "yamabiko"
        if args.rollback:
            if args.kernel or args.tsui or args.check:
                parser.error("--rollback 不接受版本参数或 --check")
            os.umask(0o077)
            preflight(args.role)
            maintain(name, None)
            return
        assets = plan(target(args.role, platform.machine()), tsui=args.tsui, kernel=args.kernel)
        for repo, tag, archive_name, _ in assets:
            print(repo, tag, archive_name, flush=True)
        if not args.check:
            os.umask(0o077)
            if args.upgrade:
                preflight(args.role)
                with tempfile.TemporaryDirectory(prefix="tsui-upgrade-") as tmp:
                    package, = download(assets, Path(tmp))
                    maintain(name, package / name)
            else:
                install(args.role, assets)
    except subprocess.CalledProcessError as exc:
        parser.exit(1, f"部署失败：{Path(exc.cmd[0]).name} 返回 {exc.returncode}，请检查系统依赖和配置。\n")
    except (OSError, ValueError, EOFError, RuntimeError, tarfile.TarError) as exc:
        parser.exit(1, f"部署失败：{exc}\n")
