# TSUI

[Linux 安装](deploy/README.md) · [Windows x64 安装](deploy/README.windows.md) · [发布版本](https://github.com/cytusc/tsui/releases) · [变更记录](CHANGELOG.md) · [安全说明](SECURITY.md)

TSUI 是面向 [yamabiko](https://github.com/AFK-in-RL/yamabiko) 的独立终端客户端，使用 Rust 和 Ratatui 构建。可单独运行，也可配合 Linux IPv4 网关、DNS 中继和网络监控脚本部署。退出界面后代理内核继续运行。

TSUI 独立发布，交互参考 [Bowel](https://github.com/21stware/bowel)。Windows x64 发布包内置打包时的 [Yamabiko 官方稳定版](https://github.com/AFK-in-RL/yamabiko/releases/latest)与 Wintun 驱动，是一个解压即用的独立目录；Linux 发布包与源码不包含代理内核。所有发布包均不包含 Geo 数据、订阅或节点。

> 网关健康检查失败后，新连接会尝试直连，IPv6 也可能绕过代理。请先阅读部署文档，再决定接管范围。

## 快速开始

### Windows x64

1. 打开 [TSUI 最新正式版](https://github.com/cytusc/tsui/releases/latest)，下载附件 `tsui-v版本号-windows-x64.zip` 并完整解压。
2. 双击 `tsubasa-tui.exe`，单击托盘图标打开面板。
3. 在「订阅」页添加节点或订阅地址并启动内核。详见 [Windows 安装指南](deploy/README.windows.md)。

### Linux 一键安装

按设备角色选择一条命令。无需克隆仓库或编译源码。需要 systemd、TUN、curl 和支持安全解包的 Python 3。以 root 登录时可去掉 `sudo`。请在可写的空目录执行，使用包含 `tsui-install.pyz` 的 TSUI 正式版。

**TSUI 网关 · ARM64**　单臂网关需在 `eth0` 上配置唯一静态私网 IPv4 地址、`/24` 掩码和默认路由。安装器自动获取官方 Yamabiko，读取地址并生成配置。

```sh
curl -fsSLO https://github.com/cytusc/tsui/releases/latest/download/tsui-install.pyz && sudo python3 -I tsui-install.pyz tsui
```

在网关本机打开 <http://127.0.0.1:8787> 添加节点。默认不接管局域网终端。其他网络环境和依赖说明见 [Linux 网关安装指南](deploy/README.md)。

**Tsubasa 服务端 · AMD64 / ARM64**　为 Yamabiko 提供服务。按提示输入客户端能访问的域名或 IP，安装器生成随机密钥，启动 `tsubasa-tun` 并设为开机启动。默认使用 UDP 15300，服务会启用转发和 NAT。请自行确认端口及防火墙策略。

```sh
curl -fsSLO https://github.com/cytusc/tsui/releases/latest/download/tsui-install.pyz && sudo python3 -I tsui-install.pyz tsubasa
```

管理员可用 `sudo cat /etc/tsubasa/node.txt` 查看节点链接。链接含密钥，请勿粘贴到公开日志。

**独立 Yamabiko 客户端 · AMD64 / ARM64**　不需要 TSUI 网关时使用。按提示粘贴节点或订阅，输入不回显。安装器启动网卡模式并设置开机启动，可能改变当前网络路由。

```sh
curl -fsSLO https://github.com/cytusc/tsui/releases/latest/download/tsui-install.pyz && sudo python3 -I tsui-install.pyz yamabiko
```

独立客户端和服务端默认使用自编译正式版。三条命令均只用于首次安装，已有文件不会覆盖。添加 `--check` 可仅查看将要下载的版本。固定版本、离线准备和升级回退见[部署与发布指南](docs/deployment.md)。

## 目录

| 路径 | 内容 |
| --- | --- |
| `src/` | Rust TUI、控制接口与 Geo 数据读取 |
| `deploy/` | Linux 服务、网络策略及安装工具 |
| `src/bin/tsu-dns.rs` | Rust DNS 中继 |
| `configs/` | 脱敏示例，真实配置放在仓库之外 |
| `tests/` | 策略、DNS 和隔离网络集成测试 |
| `scripts/` | 验证与发布工具 |

## Linux 常驻服务

安装后在 Linux 主机的 root 终端运行 `tsu` 打开界面。`tsu status` 查看出口与接管状态，`tsu doctor` 检查路由、健康租约和基础服务。`tsu start`、`tsu stop`、`tsu restart` 管理当前运行状态，`tsu enable` 和 `tsu disable` 单独控制开机启动。`tsu logs` 跟踪日志。

运行 `tsu lan all` 接管经 Linux 主机 转发的家庭 IPv4 流量。范围为 eth0 的配置网段（示例为 192.168.50.0/24），排除主路由、Linux 主机、网络及广播地址。也可用 `tsu pilot IPv4 MAC` 切回单设备，`tsu pilot off` 取消接管。健康异常时新连接回退到家庭宽带直连。双栈终端的 IPv6 仍可绕行。

`tsu devices` 查看邻居状态，`tsu events` 或日志页 `w` 查看最近的地址、链路与故障恢复记录。首页在独立组或漏网之鱼上按 `s` 选择手动、自动、故障转移。详见 [网关恢复和智能选点](deploy/README.md#网关恢复和智能选点)。

## 独立客户端启动

先让 yamabiko 使用可写的配置文件启动，并在 TOML 顶层启用本机控制地址。

```toml
control = "127.0.0.1:9301"
```

在运行 yamabiko 的机器上执行以下命令。也可以通过 SSH 登录该机器后操作。客户端只接受回环地址，控制接口不应暴露给局域网或公网。

```sh
./tsubasa-tui status
./tsubasa-tui --control 127.0.0.1:9301
```

`-control` 也可用。默认端口为 9301。建议使用 UTF-8 终端，尺寸至少为 80×24，宽度低于 60 列时部分标签会缩短。离线时检查 yamabiko 进程及控制端口，按 `r` 刷新。

## Web 控制面板

在本机启动 Yamabiko 官方稳定版，使用上面的 `control` 设置，然后在 TSUI 仓库根目录运行。

```sh
npm --prefix web ci
npm --prefix web run build
cargo run --locked -- --control 127.0.0.1:9301 web web/dist 8787
```

打开 <http://127.0.0.1:8787>。面板和 API 由同一个进程提供，监听 IPv4 回环。运行已编译的程序时，可用 `tsubasa-tui --control 127.0.0.1:9301 web web/dist 8787`。Windows 版双击 `tsubasa-tui.exe` 默认进入托盘模式并启动内置内核；左键打开面板，右键菜单可切换 TUN、重启内核、检查上游内核更新与设置开机启动，详见 [Windows 安装指南](deploy/README.windows.md#首次启动)。Linux 版运行 `web` 子命令不显示托盘。

面板可以查看流量、连接、日志和订阅，探测和切换出口，以及编辑配置。分流组需要 Yamabiko 的 TUN 模式和 `nodes` 配置。顶部的「重载域名规则」仅刷新域名分流，其他待生效项在重启 Yamabiko 后应用。Windows 版可在托盘右键菜单「检查内核更新」自动下载并替换上游 `yamabiko.exe`；其他平台可通过自身进程管理方式重启内核，并从「内核发布页」手动获取更新。

## 键盘操作

| 页面 | 操作 |
| --- | --- |
| `1` 概览 | `Enter` 切换开关、为默认代理或已有组选择节点、查看直连规则。`p` 预览地址分流，`t` 探测节点，`a` 输入订阅，`m` 选择模式。延迟优先显示会话 RTT，标有「测」的是最近一次节点探测值 |
| 节点选择 | `j/k` 移动，`t` 重新探测，`Enter` 切换，`Esc`、`h`、左键或 `q` 返回 |
| `2` 连接 | `D` 在内核连接与最近 DNS 决策间切换，`/` 过滤，`Esc` 清除，`Enter` 跳到唯一对应的规则 |
| `3` 日志 | `v` 循环切换文本过滤级别，向上回看，`G` 跟随最新日志 |
| `4` 规则 | 首行 `Enter` 切换国内直连，`p` 预览地址分流，`n` 新建组，`s` 添加域名或导入 Geo 分类，`a` 添加直连网段，`A` 添加直连应用，`d` 删除选中条目 |
| `5` Provider | `a` 添加或替换单个原生订阅，`u` 或 `U` 更新已保存的来源 |
| `6` 设置 | `D` 打开过滤 DNS，`e` 修改上游，`d` 恢复默认，`t` 测试连通性和广告拦截，`c` 对比任意域名。主列表 `Enter` 调整刷新间隔、MTU、FEC、网关、内核 DNS 或应用分流 |

- `Tab` / `Shift+Tab`、左右方向键、`h/l` 循环换页。`1` 至 `6` 直接跳页。
- `↑/↓` 或 `k/j` 移动，`PgUp/PgDn` 翻页，`g/G` 或 `Home/End` 跳到首尾。
- `?` 打开帮助，任意键返回。`r` 刷新。主页按 `q` 退出客户端，`Ctrl+C` 全局退出。
- 延迟来自 `/nodes` 的握手探测。已加密和 RTT 指标不能证明 HTTPS 访问成功。

## 订阅与配置

在概览或 Provider 按 `a`，粘贴完整 HTTP(S) 订阅地址，按 `Enter` 后再按 `y` 或 `Enter` 确认。`Esc` 可取消。客户端用请求体向本机 `/subscription` 提交地址，yamabiko 负责获取 `tsubasa://` 节点和保存配置。成功后按提示重启内核。更新前建议保存原始配置，避免替换已有来源后无法找回。

配置写入通过 `/config` 读取现有 TOML，用 `toml_edit` 修改指定项，提交前再次检查原文件内容，并由官方 API 校验保存。请避免并发编辑。刷新间隔只在本次会话生效，其他配置按提示执行 `tsu restart`。内核 DNS 以逗号分隔 IPv4 地址，`-` 清空。应用分流只对内核网络空间中可识别的本地进程有意义，不能识别手机里的应用。

客户端隐藏输入的订阅地址，只展示白名单中的配置字段。日志按关键词过滤敏感行，分享日志前仍应检查内容。当前只支持一个订阅源，选点策略可以按分组单独设置。

## 首页分类路由

路由表底部保留「国内直连」和「漏网之鱼」。按 `G` 选中漏网之鱼，再按 Enter 切换未匹配流量使用的默认节点。已有分组的出口保持独立。按 `G` 后按 ↑ 选中国内直连，Enter 确认修改中国大陆 IPv4 网段直连开关，保存后执行 `tsu restart` 加载。关闭此项不会删除手动指定的直连规则。

受管设备 DNS 中继在 AdGuard Home 过滤后，对海外分类和漏网之鱼的公网 A 记录使用隧道内解析。国内直连启用时使用 GeoSite CN 识别国内域名。请安装 [GeoSite.dat](deploy/README.md) 后重启，否则国内域名库仅含 .cn。此策略仅覆盖受管设备向 Linux 主机 发起的普通 DNS。

可用 `tsu dns` 查看过滤上游，`tsu dns IPv4:端口` 对接其他标准 DNS 服务，`tsu dns default` 恢复本机 AdGuard Home。保存后执行 `tsu restart` 加载。见 [第三方 DNS 过滤](deploy/README.md#第三方-dns-过滤)。

默认 [内置域名](deploy/groups.txt) 覆盖 Google、YouTube、Telegram、国内AI、国外AI、Netflix、GitHub、流媒体、社交、游戏。国内 AI 以 MetaCubeX `category-ai-cn` 列表为主，其余 AI 走 `category-ai-!cn` 与各服务列表；少量被上游归到海外的国内 AI 国际域名（如 `kimi.ai`、`qwen.ai`、`minimax.io`）用显式后缀规则覆盖回国内AI。选中分类按 Enter 可切换独立出口。新组沿用创建时的默认节点。出口连接数为共享此出口的合计值，RTT 缺失时显示「—」。已建立连接可继续使用原出口。「我的规则」包含分类列表、导入的 Geo 条目和手动添加的规则。

离线生成配置副本可用 `tsubasa-tui init-groups 原配置.toml 新配置.toml`。需要已设置 active。已有同名分组的节点和已有同后缀规则优先，目标文件必须不存在。

在规则页按 `n` 创建组，例如 `work`。按 `s` 输入 `example.org,work` 匹配该域名和子域，或 `domain,www.example.org,work` 仅匹配完整域名。也可输入 `keyword,google,google`、`cidr,1.2.3.0/24,work`，或直接粘贴 Mihomo 规则（`DOMAIN-SUFFIX`、`DOMAIN-KEYWORD`、`IP-CIDR`、`GEOSITE`、`GEOIP`、`RULE-SET` 等）、多行规则和 Sing-box JSON 规则；Geo 规则与规则集保存为 HTTPS 列表，不再展开成大量逐条域名。按回车并确认保存。新增组与规则需 `tsu restart`，切换已运行分组的节点可直接生效。新组的目标使用英文 ID，内置组 ID 在上方清单每行第一列。

在概览或规则页按 `p`，输入域名或 IPv4 后按 `Enter` 预览分流。再次按 `Enter` 定位可跳转的规则，按 `e` 改查其他地址。预览根据已保存配置匹配规则，单独显示内核报告的运行中节点。网关 DNS 一栏估算 A 查询使用过滤上游还是隧道解析。国内域名的最终 IPv4 路由由内核判断，实际连接可到连接页结合近期 DNS 决策检查。

连接页只显示内核所在网络空间可见的连接。DNS 关联来自最近的解析记录，CIDR 匹配来自当前配置，均不能证明某条连接实际走了哪个出口。多条线索并存时显示候选项。网关转发流量可能没有进程记录，按 `D` 可查看内核 DNS 决策。加密 DNS、地址缓存、IPv6、共享 CDN 和未覆盖的固定 IP 会影响归类。数据源和部署步骤见 [部署说明](deploy/README.md)。

## 隔离网关验收

`configs/home-router.toml.example` 使用模拟 LAN 网段和占位节点。只在隔离网络空间使用。官方 Gateway 会给 LAN 流量设置 NAT，并重定向 TCP 和 UDP 53。`dns = []` 仍会使用默认的网关 DNS。要保留 AdGuard Home，测试脚本在 Gateway 规则前单独放行发往它的 DNS，并为其建立直连路由。

在 Linux 主机上把 `tests/n1-gateway.sh` 和 `tests/provider_check.py` 放在同一目录，按 `tests/n1-gateway.sh` 开头的说明准备测试参数。此验收适用于已开启 IPv4 转发、上联为 `192.168.50.0/24`、AdGuard Home 在本机的测试环境，需要 root、Python 3.11+、dhclient、dig、curl、iproute2、iptables、nftables、nsenter 和 unshare。脚本默认检查 ssh，可通过 `TSU_CHECK_UNITS` 指定服务名列表。

输入 TOML 须含三个带名称和不同 IPv4 出口的真实节点，出口地址与节点地址一致。脚本只读取输入文件，在临时目录生成测试副本。第一个节点手工保留，其余两个由网关空间内的回环 HTTP 服务分两次提供，随后模拟 HTTP 500。客户端通过伪终端执行添加、更新和切换。该流程无法验证外部订阅站的鉴权、响应格式或可用性。

测试创建独立网关和终端网络空间，临时使用 `198.18.99.0/30` 和 `172.29.239.0/30`。仅为 DNS 测试申请一个 DHCP 租约，添加对应的宿主机 `/32` 回程路由和临时 NAT 表。正常退出时释放租约、移除临时链路和 NAT 表，不改宿主机默认路由。脚本验证国内 HTTPS、两个海外出口、宿主机出口和网关关闭后的清理。它不接管真实家庭设备，也不覆盖 IPv6 或断电恢复。

## 构建与验证

使用稳定版 Rust 和 Cargo。主入口为 `src/main.rs`，DNS 中继入口为 `src/bin/tsu-dns.rs`，Linux 网关逻辑位于 `src/host/`。

```sh
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo build --release --locked
```

构建 Linux ARM64 静态程序，以下命令使用 Bash。

```sh
rustup target add aarch64-unknown-linux-musl
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
  cargo build --locked --release --target aarch64-unknown-linux-musl
mkdir -p build
cp target/aarch64-unknown-linux-musl/release/tsubasa-tui build/tsu-linux-arm64
```

运行 `bash scripts/package.sh` 可生成独立的 ARM64 发布包与 SHA-256 校验文件。构建环境需安装 Rust ARM64 musl 目标、Node.js、npm 和 Bash。
