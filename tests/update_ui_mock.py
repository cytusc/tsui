#!/usr/bin/env python3
"""本地模拟更新接口 + 真实 Web 构建产物的浏览器交互验证服务。

只用于 P1 浏览器交互验证，不访问 GitHub，不改动任何真实文件或状态。
页面：http://127.0.0.1:<port>/
控制接口：
  POST /__mock/reset  {"platform": "windows-x64", "mode": "success", "check_mode": "normal"}
  POST /__mock/mode   {"mode": "success|slow|fail|disconnect", "check_mode": "normal|limited"}
  POST /__mock/set    <任意 snapshot 顶层字段>
  GET  /__mock/get    返回当前 snapshot / mode / install_calls
"""

from __future__ import annotations

import argparse
import json
import mimetypes
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlparse

ROOT = Path(__file__).resolve().parent.parent


def candidate(version: str = "0.2.3", platform: str = "windows-x64") -> dict:
    asset = (
        "tsui-v0.2.3-windows-x64.zip"
        if platform == "windows-x64"
        else "tsui-v0.2.3-linux-arm64.tar.gz"
    )
    return {
        "version": version,
        "tag": f"v{version}",
        "published_at": "2026-12-20T10:00:00Z",
        "notes": "## 更新内容\n\n- 修复若干问题\n- 改进面板体验",
        "release_url": f"https://github.com/cytusc/tsui/releases/tag/v{version}",
        "asset_name": asset,
        "size": 8_250_000,
        "unpacked_bytes": 21_000_000,
        "min_version": "0.2.0",
        "layout": 1,
        "restart": ["web", "tray"] if platform == "windows-x64" else ["web"],
        "installable": True,
        "blocked_reason": None,
        "transition": None,
    }


def default_snapshot(platform: str = "windows-x64") -> dict:
    now = int(time.time())
    return {
        "current": "0.2.2",
        "platform": platform,
        "platform_label": "Windows x64" if platform == "windows-x64" else "Linux ARM64",
        "install_supported": True,
        "blocked_reason": None,
        "dev": False,
        "checked_at": now - 300,
        "succeeded_at": now - 600,
        "last_error": None,
        "needs_recheck": False,
        "checking": False,
        "next_check_at": now + 21600,
        "manual_retry_at": None,
        "candidate": candidate(platform=platform),
        "task": None,
    }


class MockState:
    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.reset()

    def reset(self, platform: str = "windows-x64", mode: str = "success", check_mode: str = "normal") -> None:
        self.snapshot = default_snapshot(platform)
        self.mode = mode
        self.check_mode = check_mode
        self.check_polls = 0
        self.install_calls = 0
        self.task_seq = 0
        self.disconnect_polls = 0
        self.events: list[str] = []

    def note(self, text: str) -> None:
        self.events.append(f"{time.strftime('%H:%M:%S')} {text}")
        self.events = self.events[-100:]


STATE = MockState()


def finish_success(snap: dict, task: dict) -> None:
    now = int(time.time())
    task["phase"] = "done"
    task["stage"] = None
    task["error"] = None
    task["updated_at"] = now
    task["downloaded"] = task["total"]
    snap["current"] = task["to"]
    snap["candidate"] = None
    snap["checked_at"] = now
    snap["succeeded_at"] = now
    snap["next_check_at"] = now + 21600
    snap["needs_recheck"] = False
    snap["last_error"] = None


def fail_task(snap: dict, task: dict, error: str) -> None:
    now = int(time.time())
    task["phase"] = "failed"
    task["stage"] = "安装"
    task["error"] = error
    task["rollback"] = "ok"
    task["updated_at"] = now


def advance_task() -> int:
    """推进模拟任务；返回要响应给浏览器的 HTTP 状态码（503 用于模拟断线）。"""
    snap = STATE.snapshot
    task = snap.get("task")
    if not task or task["phase"] not in ("downloading", "verifying", "installing", "restarting"):
        return 200
    phase = task["phase"]
    now = int(time.time())
    mode = STATE.mode
    if mode == "fail":
        if phase == "downloading":
            task["downloaded"] = task["total"]
            task["phase"] = "verifying"
            task["stage"] = "正在核对安装包"
        elif phase == "verifying":
            task["phase"] = "installing"
            task["stage"] = "正在替换程序"
        elif phase == "installing":
            fail_task(snap, task, "模拟：新版未在 60 秒内完成验证：首页返回 HTTP 502")
        task["updated_at"] = now
        return 200
    if phase == "downloading":
        if mode == "slow":
            step = task["total"] // 20
            task["downloaded"] = min(task["downloaded"] + step, task["total"] * 9 // 10)
        else:
            step = task["total"] // 4
            task["downloaded"] = min(task["downloaded"] + step, task["total"])
        task["updated_at"] = now
        if task["downloaded"] >= task["total"]:
            task["phase"] = "verifying"
            task["stage"] = "正在核对安装包"
        return 200
    if phase == "verifying":
        task["phase"] = "installing"
        task["stage"] = "正在替换程序"
        task["updated_at"] = now
        return 200
    if phase == "installing":
        task["phase"] = "restarting"
        task["stage"] = "正在重启并验证新版"
        task["updated_at"] = now
        return 200
    if phase == "restarting":
        if mode == "disconnect" and STATE.disconnect_polls < 2:
            STATE.disconnect_polls += 1
            return 503
        finish_success(snap, task)
        return 200
    return 200


FIELDS = {
    "active": "",
    "supports_lanes": True,
    "lanes": {},
    "names_enabled": False,
    "tun": "",
    "tun_addr": "",
    "mtu": 9000,
    "tun_mtu": 9000,
    "china_direct": False,
    "direct": [],
    "route_rules": [],
    "lane_labels": {},
    "group_order": [],
    "apps_direct": [],
    "apps_proxy": [],
    "fec_enabled": False,
    "route_ipv6": "direct",
    "gateway_enabled": False,
    "gateway_lan": [],
    "dns": [],
    "apps_enabled": False,
    "transport": "udp",
    "tcp_sni": "",
    "tcp_insecure": False,
    "max_rate": "",
    "socks_listen": "",
    "window": "",
    "policy": "auto",
    "calibrate": False,
    "pmtu": False,
    "keepalive": "",
    "hop": "",
    "reorder": False,
    "paths": 1,
    "fec_gen": 1,
    "fec_min": 1,
    "fec_target": 1,
    "fec_harq": False,
    "cc_enabled": False,
    "obfs_enabled": False,
    "obfs_prefix": "none",
    "look": "none",
    "look_name": "",
    "domestic": "",
    "route_refresh": "",
    "names_domestic": [],
    "names_probe": [],
    "names_subnet": "",
    "names_serve_stale": "",
    "apps_smart_dns": "",
    "control": "",
    "metrics": "",
}


class Handler(BaseHTTPRequestHandler):
    server_version = "TsuUpdateMock/1.0"

    def log_message(self, fmt: str, *args) -> None:
        pass

    def send_json(self, status: int, payload) -> None:
        body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def read_body(self) -> dict:
        length = int(self.headers.get("Content-Length") or 0)
        if length <= 0:
            return {}
        try:
            return json.loads(self.rfile.read(length).decode("utf-8"))
        except Exception:
            return {}

    def do_GET(self) -> None:
        path = urlparse(self.path).path
        if path == "/__mock/get":
            with STATE.lock:
                self.send_json(200, {"snapshot": STATE.snapshot, "mode": STATE.mode, "check_mode": STATE.check_mode, "install_calls": STATE.install_calls, "events": STATE.events})
            return
        if path == "/api/update":
            with STATE.lock:
                if STATE.snapshot.get("checking"):
                    STATE.check_polls += 1
                    if STATE.check_polls >= 2:
                        STATE.snapshot["checking"] = False
                        STATE.snapshot["checked_at"] = int(time.time())
                        if STATE.check_mode == "limited":
                            STATE.snapshot["last_error"] = "GitHub API 限流，请稍后重试"
                            STATE.snapshot["needs_recheck"] = bool(STATE.snapshot.get("candidate"))
                if STATE.mode == "disconnect" and (STATE.snapshot.get("task") or {}).get("phase") == "restarting":
                    probe = advance_task()
                    if probe == 503:
                        STATE.note("update GET 503 (模拟面板重启断线)")
                        self.send_json(503, {"error": "面板暂时不可用"})
                        return
                else:
                    advance_task()
                self.send_json(200, STATE.snapshot)
            return
        if path == "/api/status":
            with STATE.lock:
                snap = STATE.snapshot
                self.send_json(200, {
                    "active": "",
                    "version": snap["current"],
                    "runtime": "mock-runtime",
                    "setup_required": False,
                    "stats": {"bytes_down": 1024, "bytes_up": 512, "rtt_ms": 12},
                    "lanes": [],
                })
            return
        if path == "/api/fields":
            with STATE.lock:
                self.send_json(200, FIELDS)
            return
        if path == "/api/host":
            self.send_json(200, {"gateway": False, "gateway_mode": False, "strategies": None, "local": True, "restart_needs_admin": False})
            return
        if path == "/api/provider":
            self.send_json(200, {"configured": False, "nodes": 0, "updated": ""})
            return
        if path == "/api/connections":
            self.send_json(200, [])
            return
        if path == "/api/names":
            self.send_json(200, {"enabled": False, "recent": []})
            return
        if path == "/api/logs":
            self.send_json(200, {"last": 0, "lines": []})
            return
        if path == "/api/events":
            self.send_json(200, [])
            return
        if path == "/api/apply":
            self.send_json(200, None)
            return
        if path == "/api/devices":
            self.send_json(200, {"devices": []})
            return
        if path.startswith("/api/"):
            self.send_json(200, {})
            return
        self.serve_static(path)

    def do_POST(self) -> None:
        path = urlparse(self.path).path
        body = self.read_body()
        if path == "/__mock/reset":
            with STATE.lock:
                STATE.reset(
                    platform=body.get("platform", "windows-x64"),
                    mode=body.get("mode", "success"),
                    check_mode=body.get("check_mode", "normal"),
                )
                if "candidate" in body:
                    STATE.snapshot["candidate"] = body["candidate"]
                if "snapshot" in body:
                    STATE.snapshot.update(body["snapshot"])
                STATE.note("reset")
            self.send_json(200, {"ok": True})
            return
        if path == "/__mock/mode":
            with STATE.lock:
                if "mode" in body:
                    STATE.mode = body["mode"]
                if "check_mode" in body:
                    STATE.check_mode = body["check_mode"]
                STATE.note(f"mode={STATE.mode} check_mode={STATE.check_mode}")
            self.send_json(200, {"ok": True, "mode": STATE.mode, "check_mode": STATE.check_mode})
            return
        if path == "/__mock/set":
            with STATE.lock:
                STATE.snapshot.update(body)
                STATE.note(f"set keys={list(body)}")
            self.send_json(200, {"ok": True})
            return
        if path == "/api/update/check":
            with STATE.lock:
                if STATE.check_mode == "limited":
                    retry = int(time.time()) + 60
                    STATE.snapshot["manual_retry_at"] = retry
                    STATE.note("check limited")
                    self.send_json(200, {"accepted": False, "retry_at": retry})
                    return
                STATE.snapshot["checking"] = True
                STATE.check_polls = 0
                STATE.snapshot["manual_retry_at"] = None
                STATE.note("check accepted")
                self.send_json(200, {"accepted": True})
            return
        if path == "/api/update/install":
            with STATE.lock:
                snap = STATE.snapshot
                task = snap.get("task")
                STATE.install_calls += 1
                if task and task["phase"] in ("downloading", "verifying", "installing", "restarting"):
                    STATE.note("install 409 active task")
                    self.send_json(409, {"error": "已有更新任务进行中"})
                    return
                cand = snap.get("candidate")
                version = body.get("version")
                if not cand or version != cand["version"]:
                    self.send_json(409, {"error": "目标版本已变化，请重新确认"})
                    return
                STATE.task_seq += 1
                task_id = f"mock-task-{int(time.time() * 1000)}-{STATE.task_seq}"
                state = {
                    "id": task_id,
                    "from": snap["current"],
                    "to": version,
                    "phase": "downloading",
                    "downloaded": 0,
                    "total": cand["size"],
                    "started_at": int(time.time()),
                    "updated_at": int(time.time()),
                    "error": None,
                    "stage": "正在下载安装包",
                    "rollback": None,
                }
                snap["task"] = state
                STATE.disconnect_polls = 0
                STATE.mode = "success" if STATE.mode not in ("slow", "fail", "disconnect") else STATE.mode
                STATE.note(f"install {version} mode={STATE.mode}")
                self.send_json(202, {"task_id": state["id"], "phase": "downloading"})
            return
        if path == "/api/update/cancel":
            with STATE.lock:
                snap = STATE.snapshot
                task = snap.get("task")
                if not task or task["id"] != body.get("task_id") or task["phase"] != "downloading":
                    self.send_json(409, {"error": "任务已进入校验或安装，无法取消"})
                    return
                task["phase"] = "cancelled"
                task["stage"] = None
                task["updated_at"] = int(time.time())
                STATE.note("cancelled")
                self.send_json(200, {"ok": True})
            return
        if path == "/api/field" or path == "/api/mode" or path == "/api/fields":
            # 模拟“配置已保存，但内核尚未重新加载”：前端进入待确认状态。
            self.send_json(200, {"ok": True, "restart_from": "mock-runtime", "applying": True})
            return
        if path.startswith("/api/"):
            self.send_json(200, {"ok": True})
            return
        self.send_json(404, {"error": "not found"})

    def serve_static(self, path: str) -> None:
        dist = self.server.dist  # type: ignore[attr-defined]
        rel = path.lstrip("/") or "index.html"
        target = (dist / rel).resolve()
        if dist not in target.parents and target != dist:
            self.send_json(403, {"error": "forbidden"})
            return
        if not target.is_file():
            if "." in Path(rel).name:
                self.send_json(404, {"error": "not found"})
                return
            target = dist / "index.html"
        data = target.read_bytes()
        ctype = mimetypes.guess_type(target.name)[0] or "application/octet-stream"
        self.send_response(200)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        if target.name == "index.html":
            self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=18787)
    parser.add_argument("--dist", default=str(ROOT / "web" / "dist"))
    args = parser.parse_args()
    dist = Path(args.dist).resolve()
    if not (dist / "index.html").is_file():
        raise SystemExit(f"web/dist 未构建：{dist}")
    server = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    server.dist = dist  # type: ignore[attr-defined]
    print(f"TSUI update UI mock: http://127.0.0.1:{args.port}/", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()