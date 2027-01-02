# TsuLab 外置 TUN 网关监督器

`gateway_core.py` 是已有 Linux 外置桥接部署使用的监督器源码，负责启动控制桥、面板前置层、Lab SOCKS 核心、tun2proxy、DNS 前置层与隔离探针。它并非独立安装器，也不替换默认 Yamabiko 安装路径；单独运行此文件不会安装其余组件。

现有部署需要 `/opt/tsu-lab-gateway/` 中配套的 `control_bridge.py`、`panel_front.py`、`dns_front.py`、`tun2proxy-bin`，以及 `/etc/tsu-lab-gateway/state.json`、对应服务与网络命名空间。程序由既有网关启动器在 `tsu-gw` 内调用。完整边界见[控制兼容说明](../../docs/tsu-lab-control-compatibility.md)。

## 会话容量

启动外置适配器时显式传入 `--max-sessions 1024`。tun2proxy 0.8.10 默认仅允许 200 个会话，TCP 与 UDP 共用；达到上限会丢弃新会话。用户态 TCP 栈可能已经回复 SYN-ACK，因此故障会表现为 TCP connect 成功、随后 TLS 被重置，终端不断重试。

该容量是有界值，不改变内核规则、MSS、MTU、DNS 或节点选择。扩大上限前应检查实际内存余量和进程 `Max open files`，不能把 `/proc/<pid>/status` 的 `FDSize` 当作文件句柄上限。关注日志 `Too many sessions ... dropping new session` 和进程实际资源占用；后续持续满额时需重新检查真实会话数量与回收行为，不能仅靠反复重启。

## 维护已有部署

1. 核实使用外置桥接架构，备份旧监督器和当前配置，保存摘要与服务状态。
2. 对比本文件与已安装监督器；已有定制应合并保留，避免整文件覆盖未知变更。只替换已审核的监督器，不覆盖配置、DNS 修复或 CI 内核程序。
3. 在维护窗口重启网关及既有依赖。旧连接会重建。预置有时限的恢复动作，等待实际适配器就绪后验收，失败时恢复旧监督器，保留用户当前配置。
4. 从客户端原 DNS 入口获取国内真实 A 和代理 FakeIP，再经实际 LAN → TUN → Lab 测试国内 HTTPS、代理 HTTPS、管理面板及健康租约。仅测 SOCKS 成功不足以代表入口正常。
5. 核实实际进程包含 `--max-sessions 1024`、节点与选点保留、无新容量告警后，再取消恢复动作。回退至默认 200 会话的旧监督器可能复现容量故障。

标准库回归测试在 mock 子进程与隔离文件目录中覆盖实际启动参数、配置 MTU 保留和无效接口拒绝，不访问真实网络、不修改系统路由：

```sh
python -B -m unittest discover -s tests -p 'test_tsu_lab_gateway.py'
```

本监督器由 Python 3.11+ 运行；默认 Linux 安装器无需 Python 的既有约定不变。此目录未接入正式打包或自动安装流程，现有部署仍需单独维护。
