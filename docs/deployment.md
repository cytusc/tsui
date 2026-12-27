# TSUI、Yamabiko 和 Tsubasa 部署与发布

## Linux 在线首装

复制 [README 的对应命令](../README.md#linux-一键安装)。三个角色共用 TSUI Release 附件 `tsui-install.pyz`。需要 Python 3.9 或更新版本并包含 `tarfile.data_filter` 补丁。升级系统 Python 可获得该补丁。安装器与 `tsui-install.pyz.sha256` 可在发布页单独下载核对。

- `tsui` 仅用于 Linux ARM64，按网关现有 `eth0` 网络配置安装。默认官方渠道，追加 `--kernel custom` 可选择自编译版。
- `yamabiko` 和 `tsubasa` 支持 Linux AMD64、ARM64。两端可追加同一个 `--kernel v313.05-perf.1` 固定版本。两端均会启动服务并设为开机启动。
- 安装后分别用 `systemctl status tsu-web.socket`、`systemctl status yamabiko`、`systemctl status tsubasa-tun` 核对。使用 `--check` 时只检查发布元数据，不安装。
- 维护者运行 `bash scripts/package-installer.sh` 可生成与 CI 相同结构的安装器和校验文件。发布前可在测试机使用 `sudo python3 -I tsui-install.pyz <角色>`。

## 离线部署前准备安装包

在 TSUI 源码根目录用 Python 3 运行。命令从 GitHub 正式 Release 选包，不读取本地 `dist` 旧产物、节点或服务端配置。加 `--check` 只查询版本、文件名和 GitHub 摘要，去掉后下载并逐包核验 SHA256。

| 目标 | 准备命令 | 内容 |
| --- | --- | --- |
| Windows x64 | `python -m scripts.prepare_deploy windows-x64` | TSUI ZIP，包含打包时的官方内核和 Wintun |
| Linux ARM64 网关 | `python -m scripts.prepare_deploy gateway-arm64` | TSUI 和 Yamabiko 官方稳定版两个压缩包 |
| Linux 独立客户端 | `python -m scripts.prepare_deploy client-amd64` 或 `client-arm64` | Yamabiko 自编译版 |
| Linux AMD64 服务端 | `python -m scripts.prepare_deploy server-amd64` | Tsubasa 自编译版 |
| Linux ARM64 服务端 | `python -m scripts.prepare_deploy server-arm64` | Tsubasa 自编译版 |

默认目录为 `dist/deploy/<目标>`。仅当所有包都通过校验后才生成最终目录及 `SHA256SUMS`。若已存在，请用 `--output` 指向新目录。该命令不会解压、安装、启动服务或修改已有部署。

### 固定同一轮版本

TSUI 独立发版。自编译网关和服务端应使用同一轮验收的内核标签，避免分别查询最新版本时跨过发行时间。下面以已有正式版为例。

```sh
python -m scripts.prepare_deploy gateway-arm64 --tsui v0.2.10 --kernel v313.05-perf.1 --output dist/deploy/gateway-313.05-perf.1
python -m scripts.prepare_deploy server-amd64 --kernel v313.05-perf.1 --output dist/deploy/server-313.05-perf.1
```

网关使用 `--kernel custom` 获取最新自编译版，使用 `--kernel v313.05` 固定官方版。Windows ZIP 的内核版本由 TSUI 发布包决定，可在安装后的设置页选择其他渠道。下载的摘要来自 GitHub，应用内更新另有签名清单验证。

## 安装、升级和回退

1. 将目标目录连同 `SHA256SUMS` 交付到对应设备。Linux 在目录中执行 `sha256sum -c SHA256SUMS`。Windows 用 `Get-FileHash -Algorithm SHA256` 核对 ZIP。校验失败时停止安装。
2. Windows 新装按 [Windows 指南](../deploy/README.windows.md) 解压到用户可写目录。升级优先使用应用内更新，保留现有内核、节点和规则。手动更换前备份 `yamabiko.toml`、`yamabiko.labels.json` 和 `fetched/`。保留上一版可用目录以便切回。
3. Linux 网关分别解压两个包。按 [网关指南](../deploy/README.md) 配置 `network.toml`，把 `YAMABIKO` 指向解压出的 ARM64 可执行文件。`install.sh` 只用于首装。升级后运行 `tsu status` 和 `tsu doctor`，确认网关与面板正常后再扩大接管范围。
4. Tsubasa 服务端按包内 `deploy/systemd/README.md` 选择实际角色。先备份当前程序、服务单元与配置。升级保留 `/etc/tsubasa/`，验收服务状态和实际客户端连接。失败时将程序和单元一并恢复，重新加载 systemd 并重启原服务。用于历史实验的 `deploy/isolated` 不随新包分发。

备份和诊断日志只在受限目录保管。不要上传真实 `.env`、密钥、订阅、节点链接、规则缓存或运行日志。

## 发版前核对

1. 从两个 Go 仓库的 `dev` 准备候选，先确定 Tsubasa 提交，再将该完整提交号写入 Yamabiko 的 `transport.lock`。两个 `upstream.version`、`go.work.perf9` 的替换版本和两个 `custom-build.yml` 的候选版本应对齐。新版本使用未发布的标签，避免把候选文件当成已有正式版。
2. 两个仓库分别推送到 `personal/dev` 后下载对应 Actions 产物。对各自目录执行 `sha256sum -c SHA256SUMS-<版本>`，核实两份 `commits.txt` 中的 `transport` 都等于选定的 Tsubasa 提交。Yamabiko 应有 Linux AMD64、ARM64 和 Windows AMD64 包，Tsubasa 应有两个 Linux 包。不要整体上传本机 `dist`。
3. 在测试环境完成互联、吞吐、长尾和回退验收。两个仓库分别用已验收提交建立同名 `vX.Y-perf.N` 标签，发布本轮包、校验清单和提交记录。公开后用前面的固定版本命令复核下载。
4. TSUI 的 `Cargo.toml`、`Cargo.lock` 和 `CHANGELOG.md` 使用同一版本。确认 `main` CI 通过后，在已验收的提交上创建对应 `vX.Y.Z` 标签。发布任务核对版本、生成签名更新清单并上传指定附件。复核 Release 内的 Windows、Linux 归档、`tsui-install.pyz`、校验文件、`update.json`、`update.json.sig` 以及 Windows 内置版本说明。
