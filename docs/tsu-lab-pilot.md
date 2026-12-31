# Windows 第三内核 TsuLab 候选

TSUI 的两个 Yamabiko 渠道继续共用 `yamabiko.exe`、`yamabiko.toml` 和原控制 API。官方稳定版的标识为 `official`，来源为 `AFK-in-RL/yamabiko`。自编译性能版的标识为 `custom`，来源为 `cytusc/yamabiko`。两条渠道有独立的缓存与版本校验，Windows 正式 ZIP 依旧默认提供官方稳定版。已有安装继续使用磁盘上的 Yamabiko 版本。Linux 网关及独立服务沿用各自的安装默认值。

## 获取候选内核

Windows 候选包可在 TSUI 构建目录设置 `TSULAB_ZIP` 指向已验收的 `tsu-lab-0.1.4-windows-x64.zip`，再通过现有 `xtask windows` 打包。打包器校验固定 SHA-256 和 x64 EXE，并附带 TsuLab 及 meow-proxy 的许可。也可使用同一候选包手动侧载。未提供 ZIP 时，现有 Windows 打包方式继续可用。

## 运行与切换

1. 使用包含 `tsu-lab.exe` 的 TSUI 候选目录，或将已校验的 TsuLab EXE 放到 `tsubasa-tui.exe` 同目录。面板使用 `--version` 显示版本。
2. 先在独立安装的 `yamabiko.toml` 中准备 `mode = "proxy"`、回环 `socks-listen` 和至少一条可用的基础 `tsubasa://` 节点。默认 TUN 配置需要由用户主动改为代理模式。配置中的 `socks-listen` 可省略，TsuLab 此时使用 `127.0.0.1:19360`。
3. 可从普通权限终端运行 `tsubasa-tui.exe --local-pilot --config <绝对配置路径> tray <已构建的 Web 目录> <回环面板端口>`。TSUI 在已选 TsuLab 的后续启动中也会使用普通启动路径。`--local-pilot` 控制此次托盘启动方式，内核选择仍需用户操作。
4. 在托盘菜单或 Web「设置 → 内核管理」里选择「TsuLab（Rust）」。读取「概览」中的实际出口、监听、活动连接和累计流量。点击「选择节点」切换已加载的兼容节点。`--check` 和管理接口就绪只证明配置与本地监听通过。
5. 在同一内核管理入口停止 TsuLab 或重新启动。退出 TSUI 时，宿主优先向其拥有的 TsuLab 进程发送 `/quit` 并等待退出。再次选择已缓存的 Yamabiko 版即可切回。另一个渠道尚无缓存时，先通过该渠道现有的下载安装入口获取，或切回原先的 Yamabiko 后再下载。

## 面板功能

概览可切换和探测节点，导流可查看实时速率和历史，连接页可读取活动连接及 Rust 实际解析的 DNS 地址，日志页读取托盘管理的 Rust 进程输出。规则预览使用 Rust 内核的当前路由判定。TUN 模式可在面板维护规则、直连网段和分流组，并调整 TUN、DNS 与域名解析参数。保存需要重启的设置时，托盘预检后启动新配置，并在失败时恢复原实例。回环代理模式可修改代理监听地址。

## 配置和切换

TsuLab 选择与活动节点保存在原配置旁的 `<配置名>.tsui-kernel.json`。旧配置缺省继续沿用现有 Yamabiko 规则。Rust 适配器在当前用户临时目录生成 `mode`、`socks-listen`、`control`、`nodes`、`active`，通过 `--config <绝对路径> --check` 预检。它在独立回环端口建立控制服务，并在生成配置的句柄关闭后删除临时文件。Yamabiko 的两条渠道保留原有共享格式和切换机制。TSUI 保留完整原始节点集合和订阅快照，Rust 仅加载受支持投影。Rust 订阅修改复用面板现有离线解析逻辑，预检并启动通过后才保存新快照。

TsuLab 接受基础 Tsubasa 节点，并通过内核离线检查识别兼容的 URI 和 Mihomo 节点。选择器标识当前内核不支持的节点。同名节点按端点消歧，同名且同端点的歧义项不会进入可用投影。更新订阅后仍能按固定身份匹配当前节点时保留选择；当前节点消失或连接身份变化、且新列表仍有兼容节点时，保存新订阅并将默认出口回退到 `direct`（直连），不自动选择其他代理节点。直连选择持久保存，后续刷新仍保持直连，直到用户手动选择节点。下载、解析、预检或启动失败时保留原快照和选择。此行为需要管理端和 TsuLab 内核均包含默认直连支持。

目标内核通过预检后才停止原自有进程。TsuLab 就绪检查核对 Windows 监听 PID、预期版本与活动节点。切换失败仍保留原选择，并尝试恢复切换前实际运行的实例。Yamabiko 缓存切换继续核对目标版本及活跃路径。恢复失败会返回相应错误。TSUI 不接管用户自行启动的 TsuLab。

## 试点范围

本候选验收模式为回环 HTTP CONNECT、SOCKS5 TCP/UDP、节点选择和状态统计。已有受管 TUN 入口要求管理员权限、同目录的 `wintun.dll` 和兼容的分流配置，真实接管和路由恢复仍待管理员隔离环境验收。Yamabiko 两个渠道保留已有选择与更新方式。TsuLab 候选随显式生成的 Windows ZIP 分发，暂不提供独立远程更新渠道。

## Windows x64 Release 本地候选

2026-12-28 的本地候选使用锁定依赖构建 Windows x64 MSVC Release。解压到独立目录，将 `tsubasa-tui.exe`、`tsu-lab.exe` 和 `web/` 保持在同一层，按候选 `README.md` 复制回环配置模板并启动。设置页的内核管理仍保留两个 Yamabiko 渠道及 TsuLab。退出使用托盘菜单，回退可直接关闭并弃用独立目录。

Release 冷启动时 Chrome 加载了三个入口，TsuLab 0.1.0 由 TSUI 受管启动并上报状态，普通权限停止后代理和控制端口均释放。短载荷数据验收使用 Windows Debug 宿主，分别经 HTTP CONNECT 和 SOCKS5 转发 96 字节，回环 Go Tsubasa 对端与客户端逐字节校验通过，每次上传、下载计数各增加 96 字节，累计连接数增加 1，活动连接归零。

Debug 隔离故障注入覆盖了两个回切请求的缺失文件预检，以及目标 EXE 无法启动时原 Rust 进程正常退出后由新 PID 恢复，原选择保持。具备完整性校验的两个 Yamabiko 测试 EXE 尚待准备，六向切换、真实 Yamabiko 缓存回切、从任一 Yamabiko 恢复和跨内核统计显示仍待验收。本地候选单独归档，正式分发需先完成这些实际运行验收及现有打包流程。
