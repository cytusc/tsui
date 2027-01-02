# 变更记录

## 未发布

- 纳入 Linux 外置 TsuLab 网关监督器源码，显式设置 tun2proxy 并发会话上限为 1024，避免沿用 TCP/UDP 共用的默认 200 上限导致新连接被丢弃、TLS 重置和国内页面重试。
- 增加无网络启动回归，核对会话容量、原有接口及 MTU 保留；补充已有桥接部署的维护与恢复说明。默认安装、打包及内核二进制保持不变。

## [0.2.15]

- 增加 Lab 状态、订阅、默认直连及分流组选点的回环控制契约回归，保留原生代理和 Linux 外置 TUN 的实际模式、身份及未知状态字段。
- 说明 Linux 外置桥接、Windows 受管探测与只读配置的边界。Lab 传输调优沿用现有控制 API，不扩大 Linux 内核管理或配置写入能力。

## [0.2.14]

- 将本地节点列表与后台延迟检测分开，扩展 TsuLab 受管节点投影。
- Windows 候选包可选内置经过 SHA-256 校验的 TsuLab 0.1.4 和对应许可证。

## [0.2.13]

- Windows 托盘新增实验性 TsuLab 本地侧载，可在三个内核之间切换。
- 修复 Windows 本地管理套接字返回正确 PID 但字节计数为零时的启动误判。

## 0.2.12

- Windows 托盘支持新版 Yamabiko 本地管理套接字，并保留旧版 TCP 管理。

## [0.2.11](https://github.com/cytusc/tsui/releases/tag/v0.2.11)

- Linux 新增 [Bash 一键安装](https://github.com/cytusc/tsui/blob/v0.2.11/README.md#linux-一键安装)，支持 ARM64 网关及 AMD64、ARM64 独立客户端和服务端。直接下载、校验正式包，无需 Python。
- 新增 `tsubasa`、`yamabikoctl` 和 `tsuictl` 管理命令。已有服务可用 `--manage` 补装命令。独立服务支持升级、启动失败恢复及离线回退，网关沿用面板签名更新。
- 保留兼容安装器 `tsui-install.pyz`，增加独立服务升级、回退和网关版本选择。整理[使用指南](https://github.com/cytusc/tsui/blob/v0.2.11/docs/usage.md)、上游署名与许可说明。
- 维护者可用三仓发布工具检查候选版本、提交绑定、归档摘要和更新清单签名。

## [0.2.10](https://github.com/cytusc/tsui/releases/tag/v0.2.10)

- Windows x64 完整解压 ZIP 即可运行。支持 Yamabiko v313.05，TSUI 延用当前用户的托盘开机启动，不会自动安装 Yamabiko 系统服务。
- Linux 新增一键安装器 `tsui-install.pyz`，可按角色安装 ARM64 网关、Yamabiko 客户端或 Tsubasa 服务端。详见[安装命令](https://github.com/cytusc/tsui/blob/v0.2.10/README.md#linux-一键安装)。
- 修复取消管理员授权时可能提前改写 TUN 配置的问题。托盘会提示配置读取异常或后台任务创建失败，避免操作一直停在忙碌状态。
- 应用内升级保留现有内核与配置。需要切换到自编译版 `v313.05-perf.1` 时，请在设置页选择对应渠道并检查更新。

## [0.2.9](https://github.com/cytusc/tsui/releases/tag/v0.2.9)

- Windows 新安装包默认内置打包时最新的 Yamabiko 官方稳定版，打包时校验 GitHub 发布的 SHA256。
- 应用内升级保留现有内核、节点和分流规则。需要更新内核时，请在设置页选择对应渠道并点击“检查更新”。

## [0.2.8](https://github.com/cytusc/tsui/releases/tag/v0.2.8)

- 官方稳定版和自编译性能版分别保存在本地。取消确认或重启后仍可直接切换，首次切换会保留原来的内核。
- 设置页显示已安装版本，切换时校验本地文件。仅首次安装和主动检查更新需要访问 GitHub。
- 修复 Windows 管理员托盘退出时连带关闭更新执行器的问题。此修复从新版托盘启动后生效。旧版升级时如遇托盘退出后无法重连，请从原安装目录启动 `tsubasa-tui.exe` 并核对版本。

## [0.2.7](https://github.com/cytusc/tsui/releases/tag/v0.2.7)

- 修复上次更新成功后，再次点击“查看更新”仍显示旧版完成提示、无法点击“下载并更新”的问题。
- 打开面板时不再因历史更新记录自动刷新页面。
- 包含 v0.2.6 的内核预下载、校验和卡片确认功能。旧版若无法显示安装按钮，可使用发布包手动更新面板程序和 Web 文件，保留现有内核和配置。

## [0.2.6](https://github.com/cytusc/tsui/releases/tag/v0.2.6)

- 设置页将官方稳定版标为默认，显示当前运行的内核，另一渠道可直接点击“下载安装”。
- 先下载并校验内核，再通过卡片对比当前版本和目标版本。只有点击“开始切换内核”才会重启代理，取消不影响当前连接。

## [0.2.5](https://github.com/cytusc/tsui/releases/tag/v0.2.5)

- 在设置页统一管理官方和自编译内核，支持切换来源、检查更新和安装。切换后自动检查运行状态，失败时回退。
- 修复 Windows 更新执行器意外退出后托盘和代理可能无法恢复的问题。新增独立监护进程，重启时也会检查中断的更新。
- 面板断连 90 秒后暂停自动重试，显示恢复步骤并保留“立即重连”入口。
- 修复规则页直连入口和分组顺序显示，支持在弹窗中调整分组顺序并保存应用。

## [0.2.4](https://github.com/cytusc/tsui/releases/tag/v0.2.4)

- 更新 Windows 更新器及发布工具的 ZIP 处理库，修复归档处理相关安全漏洞。
- 更新 DNS 协议库和终端界面依赖，修复已知安全问题。

## [0.2.3](https://github.com/cytusc/tsui/releases/tag/v0.2.3)

- 发布流程改为从 CHANGELOG.md 当前版本条目生成 GitHub Release 更新说明，保证面板展示的更新说明与发布内容一致。
- 提升节点延迟读数中 `ms` 单位的文字对比度。

## [0.2.2](https://github.com/cytusc/tsui/releases/tag/v0.2.2)

- 新增面板在线升级：定时检测 GitHub 稳定版，顶栏更新胶囊与版本弹窗展示下载进度，支持取消下载、断线重连与多标签页互斥；安装包通过签名清单 Ed25519 验签与 SHA-256 校验。
- Windows / Linux 升级执行器在进程退出后替换程序与 Web 资源并重启验证，失败自动回滚；支持中断恢复与重复恢复幂等，保留用户配置、订阅、节点与内核。Linux 运行中的网关继续使用旧进程，配套组件在下次重启网关后生效。
- 发布流程新增签名清单 `update.json`、`update.json.sig` 与 Linux 命名校验文件 `tsui-v{version}-linux-arm64.tar.gz.sha256`（保留 `SHA256SUMS` 兼容旧安装说明）。
- 修复规则页分流组拖动排序：自建组与「国内直连」均可拖动；拖动会把所有目标规则（含自建组的 suffix/keyword/cidr 规则）按分组顺序重写进 `route.rules`，并把含国内直连位置的分组顺序保存在 `yamabiko.labels.json` 侧车元数据中，刷新后保持稳定。
- 新建分流组支持中文名称：中文展示名保存在 `yamabiko.labels.json`，配置中自动生成稳定的 ASCII lane id；自建分流组支持重命名（仅修改显示名，组内规则、出口与策略不变），兼容规则也可用中文组名作为目标。
- Windows 托盘版改为启动时一次性通过 UAC 以管理员身份运行：首次授权后 Web 重启、保存设置自动重启、托盘重启与内核更新都由同一提权进程直接管理 yamabiko，不再创建或重启独立提权辅助进程，也不会再次弹出 UAC；已提权时面板不再显示「重新加载需管理员授权」类提示；退出托盘时通过进程组同步清理内核。
- 修复 Windows 版保存设置后自动重启失败：Linux 专用的 `[gateway]` 局域网网关设置不再在 Windows 面板展示，保存时不再写入 `gateway.enabled`；旧配置或误写入的 `[gateway]` 会在启动内核及保存配置时自动清理。
- 规则输入新增 Mihomo / Sing-box 兼容层：支持 `DOMAIN`、`DOMAIN-SUFFIX`、`DOMAIN-KEYWORD`、`IP-CIDR`（含 `no-resolve`）、`GEOSITE`、`GEOIP`、`RULE-SET`、多行规则及 Sing-box JSON 规则对象/数组；Geo 规则与规则集保存为 MetaCubeX HTTPS 列表，不再本地展开成逐条域名。
- AI 分组拆分为「国内AI」`cn-ai` 与「国外AI」`ai`：国内 AI 默认走 `category-ai-cn` 列表，并对 `kimi.ai`、`moonshot.ai`、`qwen.ai`、`qwenlm.ai`、`minimax.io`、`qoder.com` 等国内 AI 国际域名增加显式后缀覆盖；Windows 默认规则同步加入 `category-ai-cn` 列表与覆盖规则。
- 内置中国区 Google Play 下载 CDN 直连规则 `suffix,xn--ngstr-lra8j.com,direct`，避免下载流量绕行代理出口后访问国内 GGC 节点超时。
- 补齐审计发现的同类误分流：Google 中国站点与 CDN、DeepSeek、LinkedIn 中国站、Steam/游戏中国 CDN 以及 `pool.ntp.org`、Microsoft UWP、腾讯 IM 国内节点等直连规则；DeepSeek 从 AI 分组中移出并改为直连。
- Windows 版改为解压即用的独立目录：ZIP 内置 Yamabiko v310.30 内核、`wintun.dll` 与上游/Wintun 许可；双击 `tsubasa-tui.exe`（或不带参数运行）直接进入系统托盘，自动生成缺少的 `yamabiko.toml`（不含占位出口或订阅地址；已有配置缺少顶层 `control` 时自动补上，旧版占位出口配置会自动迁移），配置中已有节点或订阅时启动同目录内核。
- 内核离线时也可在 Web 面板「订阅」页本地读写 `yamabiko.toml`：支持添加 `tsubasa://` 节点链接、添加/替换/更新订阅并直接启动或重启内核，离线时显示本地配置节点而不是反复报错。
- 左键单击托盘图标在默认浏览器打开 Web 控制面板，右键菜单提供打开面板、编辑内核配置、TUN 模式开关（需管理员权限时弹出 UAC 申请）、重启内核、检查内核更新、开机启动与退出（一并停止由托盘启动的内核）。重复双击 exe 会打开已在运行的面板。
- 新增「检查内核更新」：查询 AFK-in-RL/yamabiko 最新 release，确认后下载 Windows x64 归档、停止内核、替换程序目录中的 `yamabiko.exe`、记录 `yamabiko.version`，并在原先在线时自动重启内核。
- 保留 `tray`、`web` 与 `status` 等原有入口，新增 `tui` 子命令显式进入终端界面；Linux 版行为保持不变。
- 打包脚本 `archive.py windows` 固定并校验 Yamabiko v310.30 与 Wintun 0.14.1 归档（校验 SHA-256，缓存于 `build/cache`，支持环境变量覆盖来源）。

## [0.2.1](https://github.com/cytusc/tsui/releases/tag/v0.2.1)

- 修复 Yamabiko v310.29 国内直连开关和规则模式的状态读取与保存。
- 过滤 DNS 采用与内核一致的国内直连配置。

## [0.2.0](https://github.com/cytusc/tsui/releases/tag/v0.2.0)

- 接入 Web 控制面板，支持真实状态读取、节点探测、订阅与配置管理。
- 适配 Yamabiko v310.29，提供 Linux ARM64 和 Windows x64 发布包。
- Linux 网关提供本机回环 Web 入口，可通过 SSH 端口转发访问。

## [0.1.0](https://github.com/cytusc/tsui/releases/tag/v0.1.0) — 初始基线

- 提供 Rust 终端客户端、原生订阅、连接与 DNS 决策查看、日志和配置管理。
- 提供十个分类、自定义分流组、GeoSite / GeoIP 按需导入、国内 IPv4 直连和默认出口。
- 支持 Linux 网关的单设备或全网段接管、第三方过滤 DNS、健康检查、故障回退和设备地址跟踪。
- 支持独立出口的手动、自动和故障转移策略。
- 发布 Linux ARM64 客户端及配套脚本。代理内核、Geo 数据库、网络配置和节点由部署者提供。

### 限制

网关要求 eth0、RFC 1918 的 /24 网段与 systemd。健康检查要求节点主机为实际出口 IPv4。IPv6 不接管，故障时会直连。默认不启用开机启动或自动选点。
