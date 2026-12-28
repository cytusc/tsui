# TSUI、Yamabiko 和 Tsubasa 部署与发布

## Linux 在线首装

在 root 终端执行以下命令，按提示选择角色。也可在命令末尾加 `tsubasa`、`yamabiko` 或 `tsui`。脚本保留标准输入供交互使用，下载安装包后按对应正式版本的校验文件核对 SHA256。

```bash
bash <(wget -qO- https://raw.githubusercontent.com/cytusc/tsui/main/install.sh)
```

若系统已有 curl，可以用 `bash <(curl -fsSL https://raw.githubusercontent.com/cytusc/tsui/main/install.sh)`。也可先下载并查看 [install.sh](../install.sh)，再用 `bash install.sh` 执行。需要 Linux、Bash、curl、tar、sha256sum、flock、iproute2、systemd 和 `/dev/net/tun`。无需安装 Python。

| 角色 | 架构 | 默认内核 | 安装后命令 |
| --- | --- | --- | --- |
| `tsubasa` | AMD64、ARM64 | 自编译服务端 | `tsubasa` |
| `yamabiko` | AMD64、ARM64 | 自编译客户端 | `yamabikoctl` |
| `tsui` | ARM64 | 官方客户端 | `tsu` 和 `tsuictl` |

服务端需要 iptables，默认启用转发、NAT 和 UDP 15300。用 `tsubasa node` 在管理员终端查看节点，链接包含密钥。独立客户端使用隐藏输入，启动 TUN 可能改变远程访问路由。网关需要 eth0 上唯一的静态私网 IPv4 /24 及同网段默认路由，详见[网关要求](../deploy/README.md)。

首装参数 `--kernel custom` 或 `--kernel official` 选择渠道，也可指定标签。服务端只支持自编译版。`--tsui v0.2.11` 可固定网关版本。`--check` 只查询版本和 SHA256，不安装。

### 已有主机补装管理命令

根据已安装的角色选一条。`--manage` 检查服务单元，在 `/usr/local/bin` 写入管理命令，不重装、不重启服务。已有官方独立客户端请追加 `--kernel official`，让后续升级继续使用官方版。需要更新管理脚本时，可重新执行同一条命令。

```bash
bash <(wget -qO- https://raw.githubusercontent.com/cytusc/tsui/main/install.sh) tsubasa --manage
bash <(wget -qO- https://raw.githubusercontent.com/cytusc/tsui/main/install.sh) yamabiko --manage
bash <(wget -qO- https://raw.githubusercontent.com/cytusc/tsui/main/install.sh) tsui --manage
```

## 独立服务升级和离线回退

在对应主机直接执行。`help` 列出命令，`status` 查看服务，`logs` 跟踪日志，`start`、`stop`、`restart` 控制运行状态，`enable`、`disable` 管理开机启动。`version` 查看运行版本，`check` 查询可用版本，`upgrade` 或 `update` 升级。

```bash
# 服务端
tsubasa status
tsubasa check
tsubasa upgrade

# 独立客户端
yamabikoctl status
yamabikoctl check
yamabikoctl upgrade
```

指定版本可用 `tsubasa upgrade v313.05-perf.3` 或 `yamabikoctl upgrade v313.05-perf.3`。升级会重启服务，请先确认有备用连接。脚本通过 systemd 主进程找到实际程序路径，要求由 root 拥有，名称为标准程序名或带连字符后缀。保留服务单元和配置，摘要一致时跳过重启。切换失败时尝试恢复原程序。启动后检查 5 秒内进程是否稳定、运行路径及摘要是否正确，还需复核真实连接。

回退使用 `/var/backups/tsui/<程序名>/previous` 和本地摘要，要求当前服务正在运行。无需联网或安装目录。每次升级替换程序前会刷新这份备份，手工维护的其他备份不会自动导入。按角色执行一条。

```bash
tsubasa rollback
yamabikoctl rollback
```

网关保留 `tsu` 原有管理功能。`tsuictl upgrade` 向本机面板提交 TSUI 签名更新任务，完成状态请在面板确认。Windows 继续使用应用内更新。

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
python -m scripts.prepare_deploy gateway-arm64 --tsui v0.2.11 --kernel v313.05-perf.3 --output dist/deploy/gateway-313.05-perf.3
python -m scripts.prepare_deploy server-amd64 --kernel v313.05-perf.3 --output dist/deploy/server-313.05-perf.3
```

网关使用 `--kernel custom` 获取最新自编译版，使用 `--kernel v313.05` 固定官方版。Windows ZIP 的内核版本由 TSUI 发布包决定，可在安装后的设置页选择其他渠道。下载的摘要来自 GitHub，应用内更新另有签名清单验证。

## 安装、升级和回退

1. 将目标目录连同 `SHA256SUMS` 交付到对应设备。Linux 在目录中执行 `sha256sum -c SHA256SUMS`。Windows 用 `Get-FileHash -Algorithm SHA256` 核对 ZIP。校验失败时停止安装。
2. Windows 新装按 [Windows 指南](../deploy/README.windows.md) 解压到用户可写目录。升级优先使用应用内更新，保留现有内核、节点和规则。手动更换前备份 `yamabiko.toml`、`yamabiko.labels.json` 和 `fetched/`。保留上一版可用目录以便切回。
3. Linux 网关分别解压两个包。按 [网关指南](../deploy/README.md) 配置 `network.toml`，把 `YAMABIKO` 指向解压出的 ARM64 可执行文件。`install.sh` 只用于首装。升级后运行 `tsu status` 和 `tsu doctor`，确认网关与面板正常后再扩大接管范围。
4. Tsubasa 服务端按包内 `deploy/systemd/README.md` 选择实际角色。先备份当前程序、服务单元与配置。升级保留 `/etc/tsubasa/`，验收服务状态和实际客户端连接。失败时将程序和单元一并恢复，重新加载 systemd 并重启原服务。用于历史实验的 `deploy/isolated` 不随新包分发。

备份和诊断日志只在受限目录保管。不要上传真实 `.env`、密钥、订阅、节点链接、规则缓存或运行日志。

## 三仓发布

在 TSUI 根目录运行 `python -m scripts.release`，需要 Git 和 Python 3.11+。TSUI 验签使用 Node.js 内置 Ed25519。两个 Go 仓库默认位于 `../tsu-perf-310.34/dev/`，可用 `--kernels` 指定包含 `yamabiko/`、`tsubasa/` 的父目录。只发一组时，仅提供 `--perf` 或 `--tsui`。

1. 从两个 Go 仓库的 `dev` 准备候选，先确定 Tsubasa 提交，再将该完整提交号写入 Yamabiko 的 `transport.lock`。两个 `upstream.version`、`go.work.perf9` 的替换版本和两个 `custom-build.yml` 的候选版本应对齐。新版本使用未发布的标签，避免把候选文件当成已有正式版。
2. 两个仓库分别推送到 `personal/dev` 后下载对应 Actions 产物。对各自目录执行 `sha256sum -c SHA256SUMS-<版本>`，核实两份 `commits.txt` 中的 `transport` 都等于选定的 Tsubasa 提交。Yamabiko 应有 Linux AMD64、ARM64 和 Windows AMD64 包，Tsubasa 应有两个 Linux 包。不要整体上传本机 `dist`。
3. 完成双端互联、吞吐、长尾和回退验收。TSUI 的 `Cargo.toml`、`Cargo.lock` 和 `CHANGELOG.md` 使用同一版本，将候选提交推送至 `origin/dev` 并等待 CI 成功。
4. 将实际待发标签填入下面的变量。默认只检查，确认候选后再执行带 `--publish` 的命令。脚本不提交工作区，不覆盖已有标签。

```sh
# 替换为本次尚未发布的标签
perf=v313.05-perf.5
ui=v0.2.12
python -m scripts.release --perf "$perf" --tsui "$ui"
python -m scripts.release --perf "$perf" --tsui "$ui" --publish
```

脚本先检查全部候选的工作区、远端分支、候选构建和版本绑定，再依次推送 Tsubasa、Yamabiko、TSUI 标签。Go 仓库只向 `personal` 的 `cytusc` 项目推送。每仓等待正式附件最长 30 分钟，下载核验通过后才继续。任何一步失败即停止，已发布的标签保留。修复网络或构建后可以用相同命令继续，指向同一提交的标签会跳过推送。提交已变更时使用新的版本号。

全部所选附件验收通过后，`--publish` 再次核对远端 `dev` 和标签，逐仓将远端和本地 `main` 快进到验收提交。若 `main` 有独有提交，先将它合入 `dev` 并重新验收。跨仓库更新无法原子完成，部分成功时可在候选未变的前提下重跑。`--verify` 始终只读。独立实验仓库 tsu-lab 采用相同分支约定，单独验收和同步，不参与三仓发版。

复核已有版本只需下面一条命令。它从远端标签取提交，不依赖本地候选状态。会检查各仓附件清单、GitHub SHA256、包内核版本标记、两端 `commits.txt`、校验文件和 TSUI 签名更新清单。安装器的 SHA256 来自同一发布渠道，更新清单签名覆盖两个平台归档。

```sh
python -m scripts.release --verify --perf v313.05-perf.4 --tsui v0.2.11
```
