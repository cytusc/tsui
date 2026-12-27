# Linux 主机 安装与回退

以单臂 IPv4 旁路由为例。下文使用虚构网段 `192.168.50.0/24`，主路由为 `.1`，Linux 网关为 `.2`。在安装目录将 `network.toml.example` 复制为 `network.toml`，修改 address 和 router。脚本要求 eth0 已配置静态地址、IPv4 转发、直连 NAT 和可用的本地过滤 DNS。仅支持 RFC 1918 的 /24 网段。脚本不会修改 DHCP、主机默认路由或外部过滤器。

## 从 Sub-Store 更新 Yamabiko 订阅

Sub-Store 的编辑接口返回 JSON。若通用下载接口无法导出 `tsubasa://` 节点，可在 Linux 网关安装可选的转换服务。它仅在 `tsu-gw` 网络命名空间的回环地址监听，每次更新重新读取 Sub-Store。

```sh
install -m 644 deploy/tsu-substore-feed.service /etc/systemd/system/
install -m 600 /dev/null /etc/tsu/substore-source
# 用本机编辑器将私有的 Sub-Store /api/sub/<名称>?raw=true 完整 HTTPS 地址写入此文件
systemctl daemon-reload
systemctl enable --now tsu-substore-feed.service
```

在面板的订阅页导入 `http://127.0.0.1:19350/tsu`，后续可直接点「更新订阅」。首次导入前备份 `/etc/tsu/yamabiko.toml`。如果订阅包含与手动节点同名的条目，先确认地址、凭据和传输参数一致，再将对应的原始节点链接记录在 `[subscription]` 的 `nodes` 列表里，使内核在导入时替换这些已有条目。

Yamabiko v310.34 会保存新增节点，但运行中的分流出口表仍需重启网关后加载。新增节点出现在订阅页后，执行 `tsu restart`，再到面板切换出口。重启期间连接会短暂重连。

## 首次安装

需要 root、systemd、iproute2、iptables、nftables、curl 和 TUN。保留 `tsu-gw`、`tsu-wan`、`tsu-lan`、`198.18.98.0/29`、策略优先级和表号 `19349`、标记 `0x19349001`、nft 表 `ip tsu_gateway` 供本服务独占。`172.29.239.2/32` 仅用于专用测试终端。单独的 network namespace 不提供文件系统隔离。

在 ARM64 主机的 root 终端执行。脚本需要 Bash、wget、tar、sha256sum 和 flock，自动校验正式包并读取 eth0 的静态 IPv4 /24 和默认网关。

```bash
bash <(wget -qO- https://raw.githubusercontent.com/cytusc/tsui/main/install.sh) tsui
```

安装成功后跳到下方 Web 控制面板步骤。`tsu status` 查看状态，`tsuictl upgrade` 向面板提交签名更新任务。已安装网关可在上面命令末尾加 `--manage` 补装 `tsuictl`。若要手动提供网络配置，可按下面的步骤安装。

源码部署按根目录 README 构建 Rust 程序和 DNS 中继。目标机需要 setpriv、timeout、nobody 和 nogroup。

使用发布包时直接在解压目录安装，先按实际环境编辑 `network.toml`。从源码手动部署时，复制 deploy 下的 gateway、tsu、install.sh、systemd unit，以及 configs/network.toml.example 和构建好的 tsu-linux-arm64、tsu-dns 到同一目录。解压同架构的 Yamabiko Linux ARM64 归档，将下方路径替换为解压出的 `yamabiko` 可执行文件。`install.sh` 仅用于首次安装，已有网关请参照下文的升级步骤。

```sh
YAMABIKO=/absolute/path/to/yamabiko bash install.sh
```

安装会生成基础配置并启动本机 Web 面板入口。打开面板的「订阅」页，添加 `tsubasa://` 节点或订阅后，面板将写入节点和十个默认分流组并请求启动网关。

安装位置为 `/opt/tsu/`、`/etc/tsu/yamabiko.toml`、`/usr/local/bin/tsu` 和 `/etc/systemd/system/tsu-gateway.service`。首次启动不选取任何终端，也不开机自启。控制接口仅监听 `tsu-gw` 内的 `127.0.0.1:19349`。在宿主机使用 `tsu` 进入，不需要把接口暴露给局域网。`tsu logs` 来自 systemd 原始日志，分享前检查地址和节点信息。

## Web 控制面板

面板从安装完成起就可访问。要让回环入口在重启后自动可用，可启用 socket。

```sh
sudo systemctl enable --now tsu-web.socket
curl -fsS http://127.0.0.1:8787/api/status
```

在 SSH 客户端设置本地端口转发，将本机 `127.0.0.1:8787` 转发到旁路由的 `127.0.0.1:8787`。然后在本机浏览器打开 <http://127.0.0.1:8787>。过滤 DNS、网关事件和选点策略使用旁路由上的现有配置。

升级已有网关时，将 `/opt/tsu/tsubasa-tui`、`/opt/tsu/gateway`、`/opt/tsu/tsu-dns`、`/opt/tsu/web/` 和 `/usr/local/bin/tsu` 一起替换，更新 `tsu-gateway.service` 及三个 `tsu-web` 单元，再执行 `systemctl daemon-reload` 和 `tsu restart`。停止 `tsu-web-proxy.service` 后，回环入口的下一次请求会启动新版转发服务。

从支持在线升级的版本起，可在面板顶栏的更新入口或左上角 TSUI 标识中检查并安装更新。Linux 在线升级由独立瞬态 systemd 单元 `tsu-update` 执行：停止 `tsu-web.service` 后替换 `/opt/tsu/tsubasa-tui`、`/opt/tsu/tsu-dns` 和 `/opt/tsu/web/`，保留 `/etc/tsu/`、网关配置与现有服务启用状态；运行中的网关继续使用旧进程，配套组件在下次重启网关后生效。状态与恢复记录在 `/var/lib/tsu/update/`（`record.json`、`update-error.log`），最近一份可用备份保留在 `/opt/tsu/.tsui-update/backup/`。首次获得在线更新能力前，仍需按上一段手动替换一次，并应用新版 `deploy/tsu-web.service` 中的 `ExecStartPre` 恢复入口。

## Geo 分类导入

初装仅使用内置后缀。可分别从 [V2Fly domain-list-community](https://github.com/v2fly/domain-list-community/releases/latest) 下载 `dlc.dat`，从 [Loyalsoldier v2ray-rules-dat](https://github.com/Loyalsoldier/v2ray-rules-dat/releases/latest) 下载 `geoip.dat`，与各自同版本的 .sha256sum 校验。不同库的分类有差异，例如 V2Fly GeoIP 国家库没有 Telegram 列表。

```sh
sha256sum -c dlc.dat.sha256sum && install -m 600 dlc.dat /etc/tsu/GeoSite.dat
sha256sum -c geoip.dat.sha256sum && install -m 600 geoip.dat /etc/tsu/GeoIP.dat
cd /etc/tsu
/opt/tsu/tsubasa-tui init-groups yamabiko.toml groups.new \
  geosite,steam,games geosite,anthropic,ai geosite,spotify,media \
  geosite,discord,social geoip,telegram,telegram
```

以上只生成新文件。在确认内容并备份旧配置后可用新文件替换并重启。TUI 规则页也可逐个导入。程序只在导入时读取本地数据，保留直接可用的完整域名、后缀和 IPv4 CIDR，跳过正则、关键词、IPv6 和已有条目。仅追加，更新数据文件不会自动替换已导入的规则。配置上限 1 MiB。大范围网段可能影响默认出口探测，优先按服务分类导入。

隔离复测可把 `tests/rules_tui.py` 与 `tests/lanes.sh` 放在同一临时目录，给脚本传入上面相同的五个分类参数。脚本使用临时网关测试域名、CIDR、未匹配出口和 TUI 操作。切勿用 `tests/service-pilot.sh` 在真实手机接管中演练中断。

## 第三方 DNS 过滤

Linux 主机 执行 `tsu`，按 `6` → `D` 打开过滤 DNS。按 `e` 输入上游 IPv4 和可选端口，`d` 恢复默认，均需再次确认。保存只写入过滤 DNS 配置，手动执行 `tsu restart` 后生效。按 `r` 重读配置，Esc 返回。

按 `t` 测试已保存上游对 www.baidu.com 的 UDP/TCP 查询、doubleclick.net 的广告拦截应答和 www.example.org 的解析。按 `c` 可替换对比域名。上游列使用已保存地址，中继列取当前运行中继的结果，待重启时两者可能使用不同配置。查询结果不同不一定代表污染，CDN 也会按地区调度。广告检测只针对一个样本，NXDOMAIN 或空应答也可能来自其他原因。测试需要宿主机的 dig 和 nsenter，由 tsu 启动器提供入口。未启动试点中继时中继列显示「—」。


`tsu dns` 显示已保存和运行中的过滤上游。默认使用 network.toml 中的主机地址和 53 端口，可对接 AdGuard Home（示例 192.168.50.2:53）。可改为宿主机回环地址或从 Linux 主机 可达的其他标准 IPv4 DNS 服务。服务应同时提供 UDP 和 TCP，端口默认为 53。此处不接受 DoH URL、DoT 或管理 API 地址。

```sh
tsu dns                       # 查看配置
tsu dns 127.0.0.1:5353        # 示例，仅在该地址已有过滤服务时使用
tsu restart                   # 重启网关加载变更
tsu doctor                    # 核对运行中地址
tsu dns default               # 恢复 Linux 主机 默认值
tsu restart
```

配置保存在 `/etc/tsu/dns-upstream`，仅影响受管设备 DNS 中继。终端继续使用 192.168.50.2，路由器、AdGuard Home 自身的上游、TUI 中的内核 DNS 均无需修改。不要把过滤器的上游指回中继。保存命令检查地址格式，不检测服务可用性。上游不可用时中继会返回失败，避免绕过过滤。使用返回 0.0.0.0、回环地址、空应答或 NXDOMAIN 的拦截模式，指向公网拦截页的 A 记录可能被隧道解析覆盖。上游可看到查询域名，请选择可信服务。

## 内层地址自动避让

同一落地节点以 `-multi` 服务多台终端时，各客户端的内层地址必须不同。后连上的客户端使用相同地址会抢走另一台的回程流量，表现为会话仍在线但部分分流组 DNS 超时。首次生成配置时，Linux 从 `10.9.0.100`–`10.9.0.254`、Windows 从 `10.9.0.10`–`10.9.0.99` 随机取址，降低不同平台之间的冲突。

网关每约 30 秒巡检一次。默认出口健康时，同一出口至少两个经内核确认命中的分流组连续两轮全部 DNS 超时，Rust 会再次复测。仍全部超时才试换地址并重启。标准网段只选 `10.9.0.100`–`10.9.0.254`，排除当前地址和最近 12 个旧地址。候选耗尽则停止。默认出口自身故障只触发原有重建流程，隔离测试环境跳过巡检。

试换状态保存在 `/run/tsu/tunaddr.json`。巡检启动 45 秒后，默认出口须健康，故障组和试换前有回包的组须在原出口全部有回包。验证失败或验证完成前进程退出，下次服务启动时恢复旧地址并冷却 10 分钟。10 分钟内最多试换 3 次。只有能用域名探测的分流组参与验证。升级时需同步更新 Rust 程序和 `gateway`。

`tsu tun-addr` 查看当前地址，`tsu tun-addr rotate IPv4` 可手动指定地址并重启网关；落地端启用 `-peers` 限制地址时，自动随机地址可能未获授权，应使用手动方式或调整 peers 列表。升级保留已有地址，同平台新设备仍可能随机选到同一个地址。

## 网关恢复和智能选点

`tsu lan all` 选择全屋模式并刷新正在运行的网关。只匹配 eth0 的配置网段，排除网络地址、主路由、本机和广播地址。终端用 Linux 主机 作 IPv4 网关和 DNS 即可。换 IP、换 MAC 或新设备加入时无需更新名单。主路由、Linux 主机、其他网络接口以及静态指定其他网关的设备不走这条路径。单设备模式仍按严格 IP/MAC 匹配。

`tsu devices` 显示邻居表。STALE 表示近期未确认，不能据此认定设备离线。全屋模式不依赖此表。网关按 MAC 比较最近使用的 IPv4 地址并记录变化，`tsu events` 或日志页按 `w` 查看 /run 中最近 128 条事件。开机清空，完整服务日志见 journalctl。网关监听 eth0 的链路和默认路由，恢复时立即重测。主路由只换公网地址时由 HTTPS 健康检查发现异常。连续失败至少 4 次且持续 40 秒以上，网关已启动至少 65 秒，直连可用且 Gateway 开启时，交给 systemd 重建。健康租约最长 35 秒。

选中漏网之鱼或分流组按 `s`，Enter 保存策略。策略写入 /etc/tsu/strategies.json。默认手动，不轮询节点。自动策略每约 60 秒采样，连续两轮同一候选更快且至少改善 20% 和 30 ms 才切换。故障转移以启用时的出口为首选，恢复后连续两次探测通过再切回。切换后 5 分钟内不因延迟或回切而换点，故障仍可切换。默认出口依据健康探测，分组依据内核 closed 状态，连续两次异常尝试备用节点。分组单独切换，无每组独立 HTTPS 验证。默认出口切换后验证 HTTPS 和出口地址，失败尝试回退。控制接口将切换结果写回内核配置。设回手动后保留当时的出口。

```sh
tsu strategy                     # 查看非手动策略，空字符串键表示默认出口
tsu strategy auto github         # 仅 GitHub 组
tsu strategy failover            # 漏网之鱼主备
tsu strategy manual github       # GitHub 恢复手动
tsu strategy manual              # 默认出口恢复手动
```

将 gateway、tsu-linux-arm64、tsu-dns、tests/lan-recovery.sh 和 tests/strategy_check.py 放入同一临时目录，执行 `bash lan-recovery.sh`。脚本在私有挂载、网络和 PID 空间测试双终端、换址、断线与主备切换，需要已安装的服务、GeoSite.dat 和空闲的 198.18.97.0/30。附加 `--rebuild` 可模拟持续故障后清理重启。

## 选取设备

确认设备使用 Linux 主机作网关并关闭蜂窝网络。可在手机 Wi-Fi 详情查看当前 IP 和使用中的随机 MAC。`ip -4 neigh show dev eth0` 可以校对。只有指定的 IP 和 MAC 同时匹配才会接管。设备换地址后需重新选择。选择会保存到 `/etc/tsu/pilot`。选取和取消都会重启正在运行的服务。

```sh
tsu pilot 192.168.50.123 02:00:00:00:00:7b  # 示例，替换为目标设备的 IP 和 MAC
tsu doctor
tsu pilot off
```

在设备上分别验证国内网站、海外出口 IP、AdGuard Home 查询和局域网访问。通过 `tsu stop` 验证新连接能恢复直连，`tsu start` 恢复服务。若需要重启系统后自动启动，再执行 `tsu enable`。清除选择用 `tsu pilot off`，单纯停止服务不会清除选择。

## 流量和故障行为

- 宿主机只标记匹配当前接管范围且来自指定接口的 IPv4 包。局域网、保留地址、本机地址和普通 DNS 的 TCP/UDP 53 端口跳过标记。AdGuard Home 保持在宿主机。IPv6 不进入此策略，双栈设备可能通过 IPv6 直连。
- 独立的 nft NAT 链只将符合接管策略、发往 192.168.50.2:53 的 TCP/UDP DNS 转到本机 198.18.98.5:1053。转发器以 nobody 运行。公网 A 查询先经过 AdGuard Home，保留本地地址、拦截、空应答和错误。AdGuard 上游仍会收到查询，客户端日志显示本机来源。DNS 超时或上游返回 NXDOMAIN 时，不能区分过滤与异常，因此不绕过过滤重查。
- 局域网名称由配置的过滤上游解析。切换到外部 DNS 后，本地名称和广告过滤取决于该上游。中继在启动时读取显式 `domain`、`full`、`suffix`、`domain-suffix`，按完整域名和最长后缀判断是否需要第二次解析。`list`、关键词和正则由对应的内核规则处理，中继不会展开。非中国域名的直连列表若也需要改变中继选路，须添加显式 `direct` 域名规则。GeoSite CN 导出仅包含后缀和完整域名。缺少 GeoSite.dat 时仅识别 .cn。
- 其他公网 A 查询（含漏网之鱼）用隧道内 1.1.1.1 的结果。UDP 超时后重试一次，隧道失败或应答截断返回 SERVFAIL。隧道使用 UDP，以保留 Yamabiko 的域名判定。海外域名 AAAA、HTTPS、SVCB、ANY 返回 NOERROR 空应答。国内及局域网名称继续使用过滤上游的答案，包括 AAAA。设备自设外部 DNS、DoH、DoT 和直接 IPv6 连接不经过此中继。
- 升级旧网关时，先准备 `/etc/tsu/network.toml`，填入旁路由的 LAN 地址及前缀和主路由地址。一起替换 `gateway`、`tsu-dns` 和 `tsubasa-tui`，再用 `tsu restart` 加载。从受管设备验证国内和海外解析、广告拦截及分流，确保查询经过中继。
- `tests/lanes.sh` 从包含 tsu-linux-arm64 和 tsu-dns 的工作目录运行。脚本使用临时网络空间和配置副本，将出口检测域名临时加入 GitHub 组，验证该组与默认出口分离。需要 Linux 主机的 AdGuard Home、至少两个不同 IPv4 出口及空闲的 198.18.99.0/30。
- `m` 的直连模式关闭 Gateway 转发，规则模式开启国内直连，全局模式关闭国内直连但保留显式例外。只影响被选中的终端。设置保存后执行 `tsu restart`。关闭 Gateway 时健康检查可提前释放接管。
- 健康检查核对内核状态、LAN NAT 规则、测试 IP 的 TUN 路由和 Cloudflare HTTPS 出口，依次尝试 www.cloudflare.com 与 one.one.one.one。当前要求节点 URI 使用与实际公网出口相同的 IPv4 地址和唯一节点名。中转或域名节点可能无法通过。两个测试目标都不可用时回退直连。正常时每轮检查后等待约 10 秒，失败时约 3 秒重试，长时间断网时降低频率。
- 回退允许选定设备的新连接直接从家庭公网访问。已有 TCP 连接可能需要重建。需要禁止直连的场景不适用。核心异常退出由 systemd 尝试重启，连续失败会触发频率限制。`tsu stop` 后检查 `ip rule`、`ip netns` 和 `nft list tables` 确认清理。
- `tests/service-pilot.sh` 仅用于没有选取设备、服务已运行的维护窗口。它创建虚拟终端，模拟探测失败，强制终止测试内核，再验证自动拉起和主动停止。退出时恢复服务并取消测试终端。不要在家庭设备正在使用代理时运行。
