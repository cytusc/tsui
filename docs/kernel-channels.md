# 内核与发行渠道

TSUI、Yamabiko、Tsubasa 和独立实验项目 tsu-lab 均以 `main` 作为稳定分支和 GitHub 默认首页，日常开发、测试及性能优化在 `dev` 进行。正式版本和回退使用对应标签。两个 Go Fork 的 `origin` 指向上游，仅向 `personal` 推送。

| v313.05-perf.4 | 发布提交 |
| --- | --- |
| Yamabiko | `cce0a6b123a26ff694881beece055f714dafd7ec` |
| Tsubasa | `b8c6a203575eb6b65ea6c653f062c14095f0443e` |

`perf.4` 增加严格触发的服务端自适应 FEC。同步分支时保留了两个仓库原有首页的提交历史，合并后的源码与各自发布标签一致。

| v313.05-perf.3 | 提交 |
| --- | --- |
| Yamabiko | `bea80e5add48412296c046a1b918d5d4aeb1f375` |
| Tsubasa | `6b1b3acc7e55c21f630ffe2a5fc7682566240b46` |

`perf.3` 沿用 `perf.2` 的传输实现，更新双端版本绑定、安装指南和上游署名。Linux 管理命令由 [TSUI 的 Bash 安装脚本](../install.sh) 提供，已有服务可用 `--manage` 补装。

| v313.05-perf.2 | 提交 |
| --- | --- |
| Yamabiko | `4eebff006b1213b80e9218b4d82f22a7ee595bc2` |
| Tsubasa | `fd00fd6dd29552ff05751251ac08d54397c6e60b` |

上游重新发布了 `v313.05`。`perf.2` 合并了 Yamabiko `ae31ce7` 和 Tsubasa `14fe23b`，包含 Linux 单核环境下 UDP 接收缓冲区较小时的下载修复。下面的 `perf.1` 基于同名标签的初版，可用作回退。

| v313.05-perf.1 | 提交 |
| --- | --- |
| Yamabiko | `a5b7d034c2f8d9b92d14ba367e95544d2b72dd70` |
| Tsubasa | `23ab6c9dab7b9b1faaba12b00b19c4921a449abb` |

| v310.34-perf.9 基线 | 提交 |
| --- | --- |
| Yamabiko | 83e961de3513010d0f48c75ac30cb0859c9796f0 |
| Tsubasa | 9ea7dadce88eadc5d618788c4ec3e76ba0f0e18c |

Yamabiko 的 transport.lock 固定传输库完整提交。同步上游后检查 go.mod 与工作区替换版本，重新构建和测试两个端。仅在交叉互联、吞吐和长尾回归验收通过后发布新标签。上游许可与 NOTICE 随产物保留。

## 安装与更新

在设置页的内核管理中查看当前渠道。Windows 托盘和 Linux 网关可切换两个受管 Yamabiko 渠道。外部 Web 面板只读。Windows 使用 `yamabiko.exe`，Linux 使用 `/opt/tsu/yamabiko`。网关一键安装会自动下载并校验内核，手动部署时由 `YAMABIKO` 指定内核路径。

Windows 托盘还可从原内核管理入口选择 [随候选包提供或本地侧载的 TsuLab](tsu-lab-pilot.md)。它有独立的 EXE、配置和进程，当前候选验收范围为回环代理。Lab 传输调优沿用现有控制 API；Linux 外置 TUN 网关的身份、配置边界与现场验收见 [Lab 控制兼容说明](tsu-lab-control-compatibility.md)。

官方来源为 AFK-in-RL/yamabiko，自编译来源为 cytusc/yamabiko。下载安装和检查更新时只选 GitHub 最新正式 Release，匹配当前操作系统、架构和发行版本。必须有 GitHub 提供的 SHA256，预发布、草稿和跨渠道标签均不参与自动选择。此校验不替代独立的发行者签名。

面板将两种内核分别保存在运行文件旁的 `kernels/official/` 和 `kernels/custom/`。每个目录的 `current.json` 记录版本及内核文件的 SHA-256，文件以摘要命名。首次切换渠道前会保存原有内核。取消确认、关闭面板或重启后仍可直接选择“切换内核”。确认时只校验和读取本地文件，无需访问 GitHub。已下载的同渠道新版可通过“应用更新”启用。

切换使用同目录 .next 与 .previous 暂存。版本和活跃路径检查失败会尝试恢复原文件，成功后清除旧文件。Linux 由独立 systemd 定时任务执行，Web 会随网关重启。可通过 journalctl -u tsu-kernel-switch 诊断。遇到断电或主机重启导致的遗留文件时，先核实运行进程、文件摘要和服务状态，再决定恢复哪个文件。不要直接清除尚未验证的 .previous。

Windows 打包默认获取官方最新稳定版归档并校验 GitHub 发布的 SHA256。定制时同时设置 YAMABIKO_ZIP、YAMABIKO_VERSION 和 YAMABIKO_SHA256。内核精简包不含 Flutter 和 Wintun，TSUI 打包时单独提供 Wintun。已安装的旧 TSUI 仍使用旧更新逻辑。

2026-12-28 的独立 Windows x64 Release 试点在 Chrome 确认三个入口，并完成 TsuLab 的受管冷启动与停止。当日 GitHub 正式发行接口报告官方 `v313.42` 和自编译 `v313.05-perf.4`，两者均有 `windows-amd64.zip` 和摘要元数据。发行附件本体的 SHA-256 验证在该环境受限，两种 Yamabiko 的运行身份、真实六向切换和缓存隔离待验收。试点 ZIP 只提供 TSUI、TsuLab 和 Web 资源，Yamabiko 走本节所述的正式来源及校验流程。

## 传输开关

进程启动前可用 `TSU_DISABLE` 指定要关闭的优化，多个名称用逗号分隔。`guard` 关闭发送预算，`interactive` 关闭短流优先，`yield` 禁止预测性修复让位，`credit` 恢复原信用反馈时机，`history` 关闭初始化时的历史绑定。从 `v313.05-perf.4` 起，`adaptive-fec` 可单独关闭自适应分组，基础纠错仍生效。`all` 关闭当前版本支持的全部六项优化，不影响取消流和诊断代码。旧版不识别 `adaptive-fec`，回退前须移除该选项，否则无法启动。性能对照仍须保留原版程序。`TSU_PERF6=1` 配合详细日志开启诊断。

## 开发与发布

1. 两个 Fork 的 dev 推送触发候选构建与上游合并预检。GitHub 定时与手动入口要求相应工作流已进入默认分支。自动预检只读，冲突保留在任务摘要。
2. 在两个仓库的 `dev` 核对 `upstream.version`、`go.mod`、`go.work.perf9` 与候选版本。先确定 Tsubasa 发布提交，再把完整提交号写入 Yamabiko 的 `transport.lock`。
3. 完成交叉互联和性能验收后，为两个仓库使用相同的 `vX.Y-perf.N` 标签。核对本轮工作流的校验清单和 `commits.txt`，发布顺序和复核步骤见[部署与发布指南](deployment.md)。TSUI 独立签名发行。
4. 服务端按 `cytusc/tsubasa` 包内的 `deploy/systemd/README.md` 安装和回退。`deploy/isolated` 只记录历史试验。

## 历史候选与测试记录

客户端构建提交 551660d24253010b254ba56a0a84f73e5a808e15，传输库 0b35eea358dcfb576faf83e66d2c272cc40468fe。后续两仓各有一次仅涉及 CI 的提交。官方 v312.25 预检发现 internal/stream/conn.go、relay/batch_linux.go、relay/streams.go 和 internal/socks/socks.go 内容冲突，继续使用 v310.34 基线。

Windows 经新加坡独立端口进行官方 v310.34 与自编译 perf.10 四种交叉互联，24 次 HTTPS 首响应符合预期。perf.9 与 perf.10 采用正反序各两轮 30 秒混合负载，各 82 个短请求。平均吞吐 58.81 与 59.70 Mbps，首字节 P95 为 484 与 512 ms，P99 为 714 与 709 ms。尾部延迟尚未通过验收，不能据此替换现有稳定版。
