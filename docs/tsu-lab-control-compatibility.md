# TsuLab 控制接口与 Linux 外置网关兼容

本轮 Lab 的 TSU 窗口、发送节奏及 ACK 调优沿用现有控制 API。TSUI 0.2.15 增加回环控制契约回归和部署边界说明；状态中的版本、显式内核身份及附加模式字段均保持原值，不新增控制接口或配置写入能力。

原生 Lab 用 `version = "tsu-lab-<版本>"` 表明身份。Windows 托盘包装层另提供 `kernel = "tsu-lab"`，该字段还会让面板启用受管节点目录、`supported` / `id` 元数据及逐节点探测流程。Linux 外置桥的内核管理身份由前置层提供，节点列表仍采用现有批量探测。仅凭版本补入 Windows 标识会误启用该受管流程，因此原生或 Linux 状态缺少 `kernel` 时不合成该字段。未来若要统一两者，应分别协商内核身份与探测能力，并同时实现对应节点契约。

## 控制契约

| 请求 | TSUI 使用的契约 |
| --- | --- |
| `GET /status` | 保留 Lab 的 `version = "tsu-lab-<版本>"`、`active`、`exits`、`lanes`、流量及连接计数；未知附加状态字段继续保留。 |
| `GET /config/fields` | 沿用字段白名单；只有适配器模式、有效 TUN 地址和节点集合齐备时才标记 `supports_lanes`。节点 URI 与订阅正文不透传。 |
| `GET /subscription` | 向面板投影 `configured`、`nodes`、`updated`，隐藏 URL。 |
| `POST /switch?exit=...` | 默认出口热切，允许虚拟出口 `direct` 不出现在真实节点集合中；HTTP 200 表示无需重启。 |
| `POST /switch?exit=...&lane=...` | 出口及分流组分别编码，保留中文、空格和保留字符；HTTP 202 继续表示需要原有重启流程。 |
| `POST /subscription` | URL 放正文，成功响应沿用 `<数量> nodes from the subscription`；失败保留脱敏错误，不伪造导入成功。 |

默认出口选择和分流组选择有独立语义。默认 `direct` 不覆盖显式分流组；Lab 订阅刷新失败保留旧快照，合法新列表失去原连接身份时回退到 `direct`。这些内核行为由 Lab 的回归测试负责，TSUI 的控制契约测试验证请求与面板投影。

## Linux 外置 TUN 桥接

现有网关组合为 LAN / DNS → 外部 tun2proxy → Lab SOCKS → 节点协议及规则。Lab 核心仍运行 `mode = "proxy"`；网关桥接状态可报告 `tun = true`，同时保留 `core_tun = false`、`core_mode = "proxy"` 与 `adapter = "external-tun2proxy"`。这些字段描述不同层次，面板读取时不得把外部入口当作核心原生 TUN。

Linux 部署的控制桥可将 `/config/fields` 投影为网关 `mode = "adapter"`，使现有分流组和规则预览读取流程继续工作。任意高级配置写入仍由该桥返回 HTTP 501，本轮没有扩展此功能。桥前置层继续负责订阅事务、选点持久化、重启及 `/api/kernel` 身份；单独替换 TSUI 程序不取代这些运行组件。TSUI 的内核下载器继续维护 Yamabiko 官方和自编译渠道，Linux Lab 不从这两个渠道下载。

本仓没有宣称 Lab 的 Linux 原生 TUN 或原生直连出口完成验收。Windows 托盘的受管 Lab 配置投影与进程恢复仍使用[原试点入口](tsu-lab-pilot.md)。

已有外置桥接部署的[监督器源码与维护说明](../deploy/tsu-lab/README.md)显式将 tun2proxy 会话上限设为 1024。其默认 200 个会话由 TCP、UDP 共用，满额丢弃新会话时可表现为 TLS 重置和页面重试。该参数属于外置入口，不修改 Lab SOCKS 或路由协议；仅更新 Lab 或 TSUI 二进制不会更新独立部署的监督器。

## 验证与部署口径

`src/api/tests.rs` 使用系统分配的回环 HTTP 端口，固定原生 Lab 和外置网关的状态、配置白名单、订阅摘要、默认直连、分流组选点及失败响应。测试不启动真实内核、下载订阅、创建 TUN 或调用 systemd。

部署在双方 dev CI 通过后单独验收。保留程序、配置、订阅和分流快照，依次核对：

1. 实际运行程序的摘要和 `version` 与本轮 CI 一致；主面板报告 Lab 身份，外部入口与核心模式各自正确。
2. 原默认出口、分流组引用及节点集合保留，切换后实时选择与持久选择一致；重启后复核。
3. 从客户端原 DNS 中继入口取得 FakeIP，再经 LAN → 外部 TUN → Lab 完成 TLS 请求；仅测核心 SOCKS 或内部 DNS 不代表 LAN 链路通过。
4. 核对 DNS 中继对专用 FakeIP 地址池的兼容、健康租约、开机单元及管理连接。服务重启验收与整机重启验收分别记录。
5. 配置写入限制、真实网络性能和自动回退结果如实记录；回环测试和 CI 不替代现场网关验收。
