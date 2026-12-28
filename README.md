# TSUI

[下载正式版](https://github.com/cytusc/tsui/releases/latest) · [Windows 安装](#windows-x64) · [Linux 一键安装](#linux-一键安装) · [使用指南](docs/usage.md) · [更新记录](CHANGELOG.md)

TSUI 是 [Yamabiko](https://github.com/AFK-in-RL/yamabiko) 的独立管理界面，提供 Windows 托盘、Web 面板和终端界面。你可以导入节点与订阅、切换出口、配置分流、查看连接和日志，也可以在 Linux ARM64 主机上部署 IPv4 网关。

TSUI 负责管理，Yamabiko 负责客户端网络连接，[Tsubasa](https://github.com/AFK-in-RL/tsubasa) 提供底层传输和服务端。**发布包不提供节点或订阅**。已有节点的用户只需安装客户端，自建节点时再部署服务端。

## 界面预览

Web 面板包含概览、导流、连接、日志、规则、订阅和设置七个页面。截图中使用的节点、地址与日志均为示例数据。

| 概览 | 导流 |
| :---: | :---: |
| ![概览：出口、分流组与实时流量](docs/images/web-overview.png) | ![导流：规则命中与分流去向](docs/images/web-flow.png) |
| **规则** | **订阅** |
| ![规则：分流组、域名规则与选点策略](docs/images/web-rules.png) | ![订阅：订阅源与节点握手延迟](docs/images/web-subscription.png) |
| **连接** | **设置** |
| ![连接：内核连接与 DNS 决策](docs/images/web-connections.png) | ![设置：内核管理与基础配置](docs/images/web-settings.png) |

## 选择安装方式

| 你的需求 | 安装内容 | 默认内核 |
| --- | --- | --- |
| 在 Windows x64 上使用托盘和面板 | [TSUI Windows ZIP](#windows-x64) | 打包时的 Yamabiko 官方稳定版 |
| 为局域网设备提供 IPv4 网关 | Linux ARM64，选择 `tsui` | 安装时下载官方稳定版 |
| 只让一台 Linux 主机使用节点 | Linux AMD64 / ARM64，选择 `yamabiko` | [Yamabiko 自编译版](https://github.com/cytusc/yamabiko/releases/latest) |
| 在自己的服务器上提供节点 | Linux AMD64 / ARM64，选择 `tsubasa` | [Tsubasa 自编译版](https://github.com/cytusc/tsubasa/releases/latest) |

已有 Yamabiko 在运行时，可以[连接现有内核](docs/usage.md#连接已有的-yamabiko-内核)。同一台主机上应避免多个实例同时管理 TUN 和路由。

## Windows x64

1. 打开 [Releases](https://github.com/cytusc/tsui/releases/latest)，下载 `tsui-v版本号-windows-x64.zip`，完整解压到当前用户可写的目录，例如 `D:\Apps\TSUI`。
2. 双击 `tsubasa-tui.exe`，确认管理员授权。左键单击托盘图标，打开 [本机面板](http://127.0.0.1:8787)。
3. 在「订阅」页添加 `tsubasa://` 节点或订阅地址。首次保存后，TSUI 会尝试启动内核。在面板中选择出口并验证实际连接。

请保留同目录下的 `yamabiko.exe`、`wintun.dll` 和 Web 文件。偏好命令行时使用 `tsubasa-cli.exe`。托盘自启动、规则源和故障排查见 [Windows 指南](deploy/README.windows.md)。

## Linux 一键安装

进入目标主机的 root 终端，执行以下命令，按提示选择角色。脚本会识别架构、下载正式包并校验 SHA256，无需安装 Python 或编译源码。

```bash
bash <(wget -qO- https://raw.githubusercontent.com/cytusc/tsui/main/install.sh)
```

若要直接指定角色，在命令末尾加 `tsui`、`yamabiko` 或 `tsubasa`。加 `--check` 仅查询目标版本和摘要。也可先查看 [安装脚本](install.sh)，下载到本地后执行 `bash install.sh`。

主机需要 systemd、TUN、Bash、curl、tar、sha256sum、flock 和 iproute2。上面的命令使用 wget 获取脚本。[部署指南](docs/deployment.md) 还提供 curl 用法、固定版本和已有服务接入步骤。

- **服务端**需要 iptables。输入客户端可达的域名或 IP 后，脚本生成密钥并配置转发和 NAT。默认监听 UDP 15300，请检查防火墙和安全组。在管理员终端运行 `tsubasa node` 查看节点链接，链接含密钥。
- **独立客户端**按提示粘贴节点或订阅，输入不回显。启动 TUN 可能改变远程管理连接的路由，请先确保有备用访问方式。
- **网关**要求 `eth0` 有唯一静态私网 IPv4 `/24` 地址和同网段默认路由。首装仅开启本机面板，添加节点后再按[网关指南](deploy/README.md)选择接管设备。网关异常时新连接可能直连，IPv6 流量也可能绕过网关。

### 日常管理

| 操作 | 服务端 | 独立客户端 | TSUI 网关 |
| --- | --- | --- | --- |
| 查看状态 | `tsubasa status` | `yamabikoctl status` | `tsu status` |
| 跟踪日志 | `tsubasa logs` | `yamabikoctl logs` | `tsu logs` |
| 重启 | `tsubasa restart` | `yamabikoctl restart` | `tsu restart` |
| 升级 | `tsubasa update` | `yamabikoctl update` | `tsuictl update` |
| 回退 | `tsubasa rollback` | `yamabikoctl rollback` | [网关恢复指南](deploy/README.md) |

已有服务可在安装命令后加 `--manage`，只补装管理命令。网关上运行 `tsu` 打开终端界面，按 `?` 查看快捷键。`tsuictl update` 向本机面板提交签名更新任务，请在面板确认结果。

## 版本与更新

TSUI 和内核分别发布。应用内更新会验证签名清单，保留现有内核和用户配置。Windows 用户可在设置中单独选择官方版或自编译版。手动更换程序前，请备份 `yamabiko.toml`、`yamabiko.labels.json` 和 `fetched/`。

自编译版使用 `vX.Y-perf.N` 标签，`X.Y` 对应上游基线，`N` 为该基线下的构建序号。双端自建时建议选择同一标签。实际表现取决于设备和线路，详见[渠道与提交对应关系](docs/kernel-channels.md)。

## 上游、致谢与许可

TSUI 由本仓库独立维护和发布。以下项目由各自作者维护，其中自编译版的修改和支持由对应 Fork [cytusc/Yamabiko](https://github.com/cytusc/yamabiko) 与 [cytusc/Tsubasa](https://github.com/cytusc/tsubasa) 负责。

- [AFK-in-RL/Yamabiko](https://github.com/AFK-in-RL/yamabiko) 提供客户端、配置和控制接口，[AFK-in-RL/Tsubasa](https://github.com/AFK-in-RL/tsubasa) 提供传输协议、传输库和服务端。感谢上游作者及贡献者。
- 终端界面使用 [Ratatui](https://github.com/ratatui/ratatui)，交互设计参考 [Bowel](https://github.com/21stware/bowel)；Windows TUN 使用 [Wintun](https://www.wintun.net/)。
- Web 面板使用 [React](https://react.dev/)、[Radix UI](https://www.radix-ui.com/)、[Tailwind CSS](https://tailwindcss.com/)、[Lucide](https://lucide.dev/) 与 [Sonner](https://sonner.emilkowal.ski/)，以及 `clsx`、`class-variance-authority`、`tailwind-merge` 等组件与工具库。
- 部分内置规则整理自 [V2Fly/domain-list-community](https://github.com/v2fly/domain-list-community)（[MIT 许可](deploy/licenses/v2fly-domain-list-community.txt)）；Windows 默认远程规则源来自 [MetaCubeX/meta-rules-dat](https://github.com/MetaCubeX/meta-rules-dat/tree/meta/geo/geosite)。

**TSUI 自身目前未声明独立的软件许可证，默认保留所有权利。** 上游和第三方依赖的许可仅适用于各自的内容：Yamabiko、Tsubasa 及其 Fork 采用 [PolyForm Noncommercial 1.0.0](https://polyformproject.org/licenses/noncommercial/1.0.0)，源码可见，使用、修改和分发受非商业用途等条款限制，商业使用请联系上游权利人另行取得授权。Web 面板使用的第三方组件分别采用 MIT、ISC、Apache-2.0 等许可证，版权归各自作者所有。

再分发本软件或包含上述上游、第三方组件的副本时，请随附相应许可条款或其网址，并保留以下原始声明及适用的第三方声明。Windows 包中的相关许可文件位于 `licenses/` 和 `THIRD_PARTY_NOTICES.txt`。

```text
Required Notice: Copyright 2026 AFK-in-RL (https://github.com/AFK-in-RL)
```

## 文档与反馈

- [终端操作、订阅与分类路由](docs/usage.md) · [构建与验证](docs/usage.md#构建与验证) · [离线部署及三仓发布](docs/deployment.md)
- [参与贡献](CONTRIBUTING.md) · [反馈问题](https://github.com/cytusc/tsui/issues) · [安全与隐私](SECURITY.md)

反馈时请附系统架构、TSUI 和内核版本、复现步骤及脱敏错误信息。请勿公开节点链接、订阅地址、密钥、原始配置或完整日志。
