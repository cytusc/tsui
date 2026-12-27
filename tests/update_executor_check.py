#!/usr/bin/env python3
"""Windows 更新执行器本地验证：不触碰真实安装目录与 RunOnce。

用法：
  python tests/update_executor_check.py [target/debug/tsubasa-tui.exe]

覆盖：
  1. 正常替换成功（使用本地 stub 新面板）；
  2. 替换中途失败回滚并拉起旧面板；
  3. 新版可执行文件无法启动时回滚；
  4. 替换中断后 update-recover 恢复，再次恢复保持幂等；
  5. 回滚已完成但记录标志未落盘时 update-recover 不误报缺少备份。
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
STUB_SOURCE = r"""
#include <winsock2.h>
#include <ws2tcpip.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    int port = atoi(argv[1]);
    const char *ver = argv[2];
    WSADATA w;
    if (WSAStartup(MAKEWORD(2, 2), &w) != 0) return 3;
    SOCKET s = socket(AF_INET, SOCK_STREAM, 0);
    int opt = 1;
    setsockopt(s, SOL_SOCKET, SO_REUSEADDR, (char *)&opt, sizeof(opt));
    struct sockaddr_in a;
    memset(&a, 0, sizeof(a));
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    a.sin_port = htons((u_short)port);
    if (bind(s, (struct sockaddr *)&a, sizeof(a)) != 0) return 4;
    listen(s, 16);
    for (;;) {
        SOCKET c = accept(s, 0, 0);
        if (c == INVALID_SOCKET) continue;
        char buf[4096];
        int n = recv(c, buf, sizeof(buf) - 1, 0);
        if (n <= 0) { closesocket(c); continue; }
        buf[n] = 0;
        char path[256] = "";
        sscanf(buf, "GET %255s", path);
        char body[256];
        const char *type = "application/json";
        if (strncmp(path, "/api/update", 11) == 0) {
            snprintf(body, sizeof(body), "{\"current\":\"%s\"}", ver);
        } else if (strcmp(path, "/") == 0) {
            type = "text/html";
            snprintf(body, sizeof(body), "<!doctype html><html><body>stub</body></html>");
        } else {
            type = "text/plain";
            snprintf(body, sizeof(body), "ok");
        }
        char resp[1024];
        int len = snprintf(resp, sizeof(resp),
            "HTTP/1.1 200 OK\r\nContent-Type: %s\r\nContent-Length: %zu\r\nConnection: close\r\n\r\n%s",
            type, strlen(body), body);
        send(c, resp, len, 0);
        closesocket(c);
    }
}
"""


def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def write_json(path: Path, data) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")


def read_json(path: Path):
    return json.loads(path.read_text(encoding="utf-8"))


def get_version(port: int) -> str | None:
    try:
        with urllib.request.urlopen(
            f"http://127.0.0.1:{port}/api/update", timeout=1
        ) as response:
            return json.loads(response.read().decode("utf-8")).get("current")
    except Exception:
        return None


def kill_port(port: int) -> None:
    out = subprocess.run(
        ["netstat", "-ano", "-p", "tcp"], capture_output=True, text=True, errors="replace", check=False
    ).stdout
    marker = f"127.0.0.1:{port}"
    for line in out.splitlines():
        if marker in line.split() and "LISTENING" in line:
            pid = line.split()[-1]
            if pid.isdigit() and pid != "0":
                subprocess.run(
                    ["taskkill", "/PID", pid, "/F"],
                    capture_output=True,
                    check=False,
                )


def wait_listening(port: int, timeout: float = 20.0) -> bool:
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.5):
                return True
        except OSError:
            time.sleep(0.2)
    return False


class Sandbox:
    def __init__(self, base: Path, exe: Path, stub: Path, name: str, from_ver: str, to_ver: str, port: int):
        self.root = base / name
        self.install = self.root / "install"
        self.web = self.install / "web"
        self.state = self.root / "state"
        self.staging = self.install / ".tsui-update" / "task-1"
        self.unpacked = self.staging / "unpacked"
        self.backup = self.install / ".tsui-update" / "backup" / "task-1"
        self.record_path = self.state / "record.json"
        self.exe = exe
        self.stub = stub
        self.from_ver = from_ver
        self.to_ver = to_ver
        self.port = port
        self.task_id = "task-1"
        for directory in [
            self.install,
            self.web,
            self.state,
            self.unpacked,
            self.backup,
        ]:
            directory.mkdir(parents=True, exist_ok=True)
        shutil.copy2(exe, self.install / "tsubasa-tui.exe")
        (self.install / "tsubasa-cli.exe").write_text("old-cli", encoding="utf-8")
        (self.web / "index.html").write_text(
            "<!doctype html><html><body>old-web</body></html>", encoding="utf-8"
        )
        # 非升级目标：内核、配置、已有数据必须保持原样。
        self.untouched = {
            self.install / "yamabiko.exe": b"old-kernel-binary",
            self.install / "yamabiko.toml": b"control = \"127.0.0.1:9301\"\n",
            self.install / "fetched" / "subscription.yaml": b"proxies: []\n",
            self.install / "config.json": b"{\"theme\":\"dark\"}\n",
        }
        for path, content in self.untouched.items():
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(content)
        self.old_hashes = {
            "exe": sha(self.install / "tsubasa-tui.exe"),
            "cli": sha(self.install / "tsubasa-cli.exe"),
            "web": sha(self.web / "index.html"),
        }

    def stage_new(self, *, bad_exe: bool = False, include_web: bool = True) -> None:
        target_exe = self.unpacked / "tsubasa-tui.exe"
        if bad_exe:
            target_exe.write_text("this is not a PE executable", encoding="utf-8")
        else:
            shutil.copy2(self.stub, target_exe)
        (self.unpacked / "tsubasa-cli.exe").write_text("new-cli", encoding="utf-8")
        if include_web:
            (self.unpacked / "web").mkdir(parents=True, exist_ok=True)
            (self.unpacked / "web" / "index.html").write_text(
                "<!doctype html><html><body>new-web</body></html>", encoding="utf-8"
            )

    def base_record(self, phase: str, args: list[str], ops: list[dict]) -> dict:
        now = int(time.time())
        return {
            "task_id": self.task_id,
            "from": self.from_ver,
            "to": self.to_ver,
            "platform": "windows-x64",
            "install_root": str(self.install),
            "web_dir": str(self.web),
            "staging": str(self.staging),
            "backup_dir": str(self.backup),
            "state_dir": str(self.state),
            "pid": 0,
            "port": self.port,
            "base": "http://127.0.0.1:1",
            "args": args,
            "cwd": str(self.root),
            "elevated": False,
            "tray": False,
            "kernel_online": False,
            "verify_kernel": False,
            "phase": phase,
            "ops": ops,
            "rollback": None,
            "error": None,
            "created_at": now,
            "updated_at": now,
        }

    def ops(self) -> list[dict]:
        return [
            {
                "target": str(self.install / "tsubasa-tui.exe"),
                "backup": str(self.backup / "tsubasa-tui.exe"),
                "staged": str(self.unpacked / "tsubasa-tui.exe"),
                "kind": "file",
                "moved_old": False,
                "placed_new": False,
            },
            {
                "target": str(self.install / "tsubasa-cli.exe"),
                "backup": str(self.backup / "tsubasa-cli.exe"),
                "staged": str(self.unpacked / "tsubasa-cli.exe"),
                "kind": "file",
                "moved_old": False,
                "placed_new": False,
            },
            {
                "target": str(self.web),
                "backup": str(self.backup / "web"),
                "staged": str(self.unpacked / "web"),
                "kind": "dir",
                "moved_old": False,
                "placed_new": False,
            },
        ]

    def run(self, mode: str, record: dict, timeout: int = 120) -> subprocess.CompletedProcess:
        write_json(self.record_path, record)
        env = os.environ.copy()
        env["TSU_UPDATE_STATE"] = str(self.state)
        return subprocess.run(
            [str(self.exe), mode, str(self.record_path)],
            cwd=str(self.root),
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=timeout,
        )

    def assert_old_files(self) -> None:
        assert sha(self.install / "tsubasa-tui.exe") == self.old_hashes["exe"], "旧 exe 未还原"
        assert sha(self.install / "tsubasa-cli.exe") == self.old_hashes["cli"], "旧 cli 未还原"
        assert sha(self.web / "index.html") == self.old_hashes["web"], "旧 web 未还原"

    def assert_new_files(self) -> None:
        assert sha(self.install / "tsubasa-tui.exe") == sha(self.stub), "新 exe 未就位"
        assert (self.install / "tsubasa-cli.exe").read_text(encoding="utf-8") == "new-cli"
        assert "new-web" in (self.web / "index.html").read_text(encoding="utf-8")


def check(condition: bool, message: str) -> None:
    if not condition:
        raise AssertionError(message)


def scenario_success(base: Path, exe: Path, stub: Path, from_ver: str, to_ver: str) -> None:
    port = free_port()
    sb = Sandbox(base, exe, stub, "success", from_ver, to_ver, port)
    sb.stage_new()
    record = sb.base_record("prepared", [str(port), to_ver], sb.ops())
    result = sb.run("update-executor", record)
    try:
        check(result.returncode == 0, f"执行器退出码 {result.returncode}")
        final = read_json(sb.record_path)
        check(final["phase"] == "done", f"期望 done，实际 {final['phase']}，错误 {final.get('error')}")
        check(final.get("rollback") in (None, ""), f"成功时不应有 rollback: {final.get('rollback')}")
        sb.assert_new_files()
        for path, content in sb.untouched.items():
            check(path.read_bytes() == content, f"非升级目标被改动：{path}")
        check(wait_listening(port), "新版 stub 面板未启动")
        check(get_version(port) == to_ver, f"新版面板版本不符: {get_version(port)}")
        task = read_json(sb.state / "task.json")
        check(task["phase"] == "done", f"task 记录阶段异常: {task}")
        check(not (sb.staging / "unpacked").exists(), "成功后暂存目录未清理")
    finally:
        kill_port(port)
    print("PASS 1 正常替换成功：文件、版本、任务状态与暂存清理")


def scenario_swap_failure(base: Path, exe: Path, stub: Path, from_ver: str, to_ver: str) -> None:
    port = free_port()
    sb = Sandbox(base, exe, stub, "swap-failure", from_ver, to_ver, port)
    sb.stage_new(include_web=False)
    record = sb.base_record("prepared", ["web", str(sb.web), str(port)], sb.ops())
    result = sb.run("update-executor", record)
    try:
        check(result.returncode == 0, f"执行器退出码 {result.returncode}")
        final = read_json(sb.record_path)
        check(final["phase"] == "failed", f"期望 failed，实际 {final['phase']}")
        check(final.get("rollback") == "ok", f"回滚结果异常: {final.get('rollback')}")
        check("暂存区缺少待安装内容" in (final.get("error") or ""), f"错误信息异常: {final.get('error')}")
        sb.assert_old_files()
        check(wait_listening(port), "回滚后旧面板未启动")
        check(get_version(port) == from_ver, f"旧面板版本不符: {get_version(port)}")
        task = read_json(sb.state / "task.json")
        check(task["phase"] == "failed", f"task 记录阶段异常: {task}")
        # 重复恢复入口应保持幂等：不报缺少备份、不改写原始错误、不重复拉起面板。
        again = sb.run("update-recover", final)
        check(again.returncode == 0, "重复 update-recover 退出码异常")
        final2 = read_json(sb.record_path)
        check(final2["phase"] == "failed" and final2.get("rollback") == "ok", f"重复恢复状态异常: {final2}")
        check(final2.get("error") == final.get("error"), "重复恢复不应覆盖原始错误")
        sb.assert_old_files()
    finally:
        kill_port(port)
    print("PASS 2 替换中途失败回滚：旧文件还原、旧面板恢复、重复恢复幂等")


def scenario_bad_new_exe(base: Path, exe: Path, stub: Path, from_ver: str, to_ver: str) -> None:
    port = free_port()
    sb = Sandbox(base, exe, stub, "bad-exe", from_ver, to_ver, port)
    sb.stage_new(bad_exe=True)
    record = sb.base_record("prepared", ["web", str(sb.web), str(port)], sb.ops())
    result = sb.run("update-executor", record)
    try:
        check(result.returncode == 0, f"执行器退出码 {result.returncode}")
        final = read_json(sb.record_path)
        check(final["phase"] == "failed", f"期望 failed，实际 {final['phase']}")
        check(final.get("rollback") == "ok", f"回滚结果异常: {final.get('rollback')}")
        sb.assert_old_files()
        check(wait_listening(port), "回滚后旧面板未启动")
        check(get_version(port) == from_ver, f"旧面板版本不符: {get_version(port)}")
    finally:
        kill_port(port)
    print("PASS 3 新版可执行文件无法启动：自动回滚并恢复旧面板")


def scenario_interrupted_recovery(base: Path, exe: Path, stub: Path, from_ver: str, to_ver: str) -> None:
    port = free_port()
    sb = Sandbox(base, exe, stub, "interrupted", from_ver, to_ver, port)
    sb.stage_new()
    ops = sb.ops()
    # 模拟：exe 与 cli 已完成旧文件备份并放入新文件，web 尚未处理，随后进程消失。
    for index in (0, 1):
        target = Path(ops[index]["target"])
        backup = Path(ops[index]["backup"])
        staged = Path(ops[index]["staged"])
        backup.parent.mkdir(parents=True, exist_ok=True)
        target.rename(backup)
        shutil.copy2(staged, target)
        ops[index]["moved_old"] = True
        ops[index]["placed_new"] = True
    record = sb.base_record("swapping", ["web", str(sb.web), str(port)], ops)
    first = sb.run("update-recover", record)
    try:
        check(first.returncode == 0, "update-recover 退出码异常")
        final = read_json(sb.record_path)
        check(final["phase"] == "failed", f"期望 failed，实际 {final['phase']}")
        check(final.get("rollback") == "ok", f"回滚结果异常: {final.get('rollback')}")
        check(all(not op["moved_old"] and not op["placed_new"] for op in final["ops"]), "回滚后操作标志未清理")
        sb.assert_old_files()
        check(wait_listening(port), "恢复后旧面板未启动")
        check(get_version(port) == from_ver, f"旧面板版本不符: {get_version(port)}")
        # 再次执行恢复入口：模拟 RunOnce 未清理导致重复执行。
        second = sb.run("update-recover", final)
        check(second.returncode == 0, "二次 update-recover 退出码异常")
        final2 = read_json(sb.record_path)
        check(final2["phase"] == "failed" and final2.get("rollback") == "ok", f"二次恢复状态异常: {final2}")
        check(final2.get("error") == final.get("error"), "二次恢复不应覆盖错误")
        sb.assert_old_files()
        check(get_version(port) == from_ver, "二次恢复不应重复拉起第二个面板")
    finally:
        kill_port(port)
    print("PASS 4 替换中断后 update-recover 恢复，且重复恢复幂等")


def scenario_stale_flags(base: Path, exe: Path, stub: Path, from_ver: str, to_ver: str) -> None:
    port = free_port()
    sb = Sandbox(base, exe, stub, "stale-flags", from_ver, to_ver, port)
    ops = sb.ops()
    # 模拟：备份已被 rename 回目标，但记录里的 moved_old/placed_new 没来得及落盘。
    for op in ops:
        op["moved_old"] = True
        op["placed_new"] = True
    record = sb.base_record("failed", ["web", str(sb.web), str(port)], ops)
    result = sb.run("update-recover", record)
    try:
        check(result.returncode == 0, "update-recover 退出码异常")
        final = read_json(sb.record_path)
        check(final["phase"] == "failed" and final.get("rollback") == "ok", f"期望回滚成功: {final}")
        check(all(not op["moved_old"] and not op["placed_new"] for op in final["ops"]), "残留标志未清理")
        sb.assert_old_files()
    finally:
        kill_port(port)
    print("PASS 5 备份已还原但记录标志残留：恢复入口不误报缺少备份")


def scenario_executor_exit(base: Path, exe: Path, stub: Path, from_ver: str, to_ver: str) -> None:
    port = free_port()
    sb = Sandbox(base, exe, stub, "executor-exit", from_ver, to_ver, port)
    sb.stage_new()
    record = sb.base_record("prepared", ["web", str(sb.web), str(port)], sb.ops())
    env = dict(os.environ, TSU_UPDATE_STATE=str(sb.state))
    # Hold the executor between ready and swap until the simulated panel exits.
    with subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"]) as old:
        record["pid"] = old.pid
        write_json(sb.record_path, record)
        try:
            with subprocess.Popen(
                [str(exe), "update-executor", str(sb.record_path)],
                cwd=sb.root, env=env, stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            ) as worker:
                try:
                    deadline = time.monotonic() + 12
                    while not (sb.staging / "executor.ready").exists():
                        check(worker.poll() is None and time.monotonic() < deadline, "执行器未就绪")
                        time.sleep(0.05)
                finally:
                    worker.kill()
                worker.wait(timeout=5)
        finally:
            old.kill()
    try:
        check(wait_listening(port, 12), "执行器退出后旧面板未恢复")
        check(get_version(port) == from_ver, "恢复版本错误")
        sb.assert_old_files()
        task = read_json(sb.state / "task.json")
        check(task["phase"] == "failed" and task["rollback"] == "ok", "中断任务未收尾")
        for path, content in sb.untouched.items():
            check(path.read_bytes() == content, f"非升级目标被改动：{path}")
    finally:
        kill_port(port)
    print("PASS 6 已就绪的执行器异常退出：自动恢复旧面板并结束任务")



def scenario_live_recovery(base: Path, exe: Path, stub: Path, from_ver: str, to_ver: str) -> None:
    port = free_port()
    sb = Sandbox(base, exe, stub, "live-recovery", from_ver, to_ver, port)
    sb.stage_new()
    ops = sb.ops()
    for op in ops:
        target = Path(op["target"])
        target.rename(op["backup"])
        Path(op["staged"]).rename(target)
        op["moved_old"] = op["placed_new"] = True
    record = sb.base_record("verifying", [str(port), to_ver], ops)
    with subprocess.Popen([str(sb.install / "tsubasa-tui.exe"), str(port), to_ver]) as panel:
        try:
            check(wait_listening(port), "新版面板未启动")
            sb.run("update-recover", record)
            check(read_json(sb.record_path)["phase"] == "done", "健康的新版未完成验证")
            check(panel.poll() is None, "恢复错误地停止了新版")
            sb.assert_new_files()
        finally:
            panel.kill()
    print("PASS 9 验证中断但新版健康：保留新版并完成任务")



def scenario_interrupted_rename(base: Path, exe: Path, stub: Path, from_ver: str, to_ver: str) -> None:
    port = free_port()
    sb = Sandbox(base, exe, stub, "rename-gap", from_ver, to_ver, port)
    sb.stage_new()
    ops = sb.ops()
    # Simulate termination inside apply_swap before moved_old was persisted.
    Path(ops[0]["target"]).rename(ops[0]["backup"])
    record = sb.base_record("swapping", ["web", str(sb.web), str(port)], ops)
    try:
        sb.run("update-recover", record)
        sb.assert_old_files()
        check(get_version(port) == from_ver, "备份改名后未恢复原面板")
    finally:
        kill_port(port)
    print("PASS 8 备份刚改名即中断：日志标志缺失时仍可还原")



def scenario_manual_restart(base: Path, exe: Path, stub: Path, from_ver: str, to_ver: str) -> None:
    port = free_port()
    sb = Sandbox(base, exe, stub, "manual-restart", from_ver, to_ver, port)
    record = sb.base_record("prepared", [], sb.ops())
    write_json(sb.record_path, record)
    write_json(sb.state / "task.json", {
        "id": sb.task_id, "from": from_ver, "to": to_ver, "phase": "installing",
        "downloaded": 1, "total": 1, "started_at": 1, "updated_at": 1,
    })
    with subprocess.Popen(
        [str(sb.install / "tsubasa-tui.exe"), "web", str(sb.web), str(port)],
        cwd=sb.root, env=dict(os.environ, TSU_UPDATE_STATE=str(sb.state)),
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    ) as panel:
        try:
            check(wait_listening(port), "手动启动面板失败")
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/api/update", timeout=5) as response:
                task = json.load(response)["task"]
            check(task["phase"] == "failed" and task["rollback"] == "ok", "面板仍停留在安装阶段")
            check(read_json(sb.record_path)["phase"] == "failed", "中断状态未持久化")
            sb.assert_old_files()
        finally:
            panel.kill()
    print("PASS 7 手动重启：关闭遗留的准备切换任务")



def main() -> int:
    if os.name != "nt":
        print("此脚本仅用于 Windows 本地验证")
        return 2
    exe = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "target" / "debug" / "tsubasa-tui.exe"
    exe = exe.resolve()
    if not exe.is_file():
        print(f"找不到可执行文件：{exe}")
        return 2
    gcc = shutil.which("gcc") or r"C:\mingw64\bin\gcc.exe"
    if not Path(gcc).is_file():
        print("找不到 gcc（需要 C:\\mingw64\\bin\\gcc.exe）")
        return 2
    cargo = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    from_ver = next(
        line.split('"')[1]
        for line in cargo.splitlines()
        if line.strip().startswith("version")
    )
    to_ver = f"{from_ver}.1"
    base = Path(tempfile.mkdtemp(prefix="tsu-update-check-"))
    try:
        source = base / "stub.c"
        stub = base / "stub.exe"
        source.write_text(STUB_SOURCE, encoding="utf-8")
        subprocess.run(
            [gcc, "-O2", "-o", str(stub), str(source), "-lws2_32"],
            check=True,
            capture_output=True,
        )
        scenario_success(base, exe, stub, from_ver, to_ver)
        scenario_swap_failure(base, exe, stub, from_ver, to_ver)
        scenario_bad_new_exe(base, exe, stub, from_ver, to_ver)
        scenario_interrupted_recovery(base, exe, stub, from_ver, to_ver)
        scenario_stale_flags(base, exe, stub, from_ver, to_ver)
        scenario_executor_exit(base, exe, stub, from_ver, to_ver)
        scenario_manual_restart(base, exe, stub, from_ver, to_ver)
        scenario_interrupted_rename(base, exe, stub, from_ver, to_ver)
        scenario_live_recovery(base, exe, stub, from_ver, to_ver)
        print("全部 Windows 执行器本地验证通过")
        return 0
    finally:
        shutil.rmtree(base, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())