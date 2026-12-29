# Windows 实验性第三内核 TsuLab

TSUI 的两个 Yamabiko 渠道继续共用 `yamabiko.exe`、`yamabiko.toml` 和原控制 API。官方稳定版的标识为 `official`，来源为 `AFK-in-RL/yamabiko`。自编译性能版的标识为 `custom`，来源为 `cytusc/yamabiko`。两条渠道有独立的缓存与版本校验，Windows 正式 ZIP 依旧默认提供官方稳定版。已有安装继续使用磁盘上的 Yamabiko 版本。Linux 网关及独立服务沿用各自的安装默认值。

## 使用本地侧载

1. 把已验证来源的 Windows x64 `tsu-lab.exe` 放到 `tsubasa-tui.exe` 同目录。TsuLab 标识为 `tsu-lab`，由面板用 `--version` 读取其版本。本轮使用 0.1.0 试点候选。
2. 先在独立安装的 `yamabiko.toml` 中准备 `mode = "proxy"`、回环 `socks-listen` 和至少一条可用的基础 `tsubasa://` 节点。默认 TUN 配置需要由用户主动改为代理模式。配置中的 `socks-listen` 可省略，TsuLab 此时使用 `127.0.0.1:19360`。
3. 可从普通权限终端运行 `tsubasa-tui.exe --local-pilot --config <绝对配置路径> tray <已构建的 Web 目录> <回环面板端口>`。TSUI 在已选 TsuLab 的后续启动中也会使用普通启动路径。`--local-pilot` 控制此次托盘启动方式，内核选择仍需用户操作。
4. 在托盘菜单或 Web「设置 → 内核管理」里选择「TsuLab（Rust · 实验性）」。读取「概览」中的实际出口、监听、活动连接和累计流量。点击「选择节点」切换已加载的兼容节点。`--check` 和管理接口就绪只证明配置与本地监听通过。
5. 在同一内核管理入口停止 TsuLab 或重新启动。退出 TSUI 时，宿主优先向其拥有的 TsuLab 进程发送 `/quit` 并等待退出。再次选择已缓存的 Yamabiko 版即可切回。另一个渠道尚无缓存时，先通过该渠道现有的下载安装入口获取，或切回原先的 Yamabiko 后再下载。

## 配置和切换

TsuLab 选择与活动节点保存在原配置旁的 `<配置名>.tsui-kernel.json`。旧配置缺省继续沿用现有 Yamabiko 规则。Rust 适配器在当前用户临时目录生成 `mode`、`socks-listen`、`control`、`nodes`、`active`，通过 `--config <绝对路径> --check` 预检。它在独立回环端口建立控制服务，并在生成配置的句柄关闭后删除临时文件。Yamabiko 的两条渠道保留原有共享格式和切换机制。TSUI 保留完整原始节点集合和订阅快照，Rust 仅加载受支持投影。Rust 订阅修改复用面板现有离线解析逻辑，预检并启动通过后才保存新快照。

TsuLab 仅启用基础 Tsubasa 的 TCP 目标流。该流在线路上使用普通 UDP，`transport=tcp`、FakeTCP、混淆、伪装和中继链均不在试点内。选择器标识当前内核不支持的节点。同名节点按端点消歧，同名且同端点的歧义项不会进入可用投影。选中节点从新订阅消失时，面板报告配置错误并继续运行原快照。

目标内核通过预检后才停止原自有进程。TsuLab 就绪检查核对 Windows 监听 PID、预期版本与活动节点。切换失败仍保留原选择，并尝试恢复切换前实际运行的实例。Yamabiko 缓存切换继续核对目标版本及活跃路径。恢复失败会返回相应错误。TSUI 不接管用户自行启动的 TsuLab。

## 试点范围

试点启用回环 HTTP CONNECT、SOCKS5、基础 Tsubasa、节点选择、活跃连接与字节统计。TUN、系统代理、UDP 目标、网关、DNS 设置、规则与探测未开放。VLESS、VMess、Trojan、AnyTLS 仍待严格 TLS 正向互通验收，当前 UI 将其排除在 TsuLab 可选节点之外。两条 Yamabiko 渠道保留各自能力和在线更新渠道。TsuLab 由用户侧载和离线维护，暂不纳入安装包以及远程更新渠道。

## Windows x64 Release 本地候选

2026-12-28 的本地候选使用锁定依赖构建 Windows x64 MSVC Release。解压到独立目录，将 `tsubasa-tui.exe`、`tsu-lab.exe` 和 `web/` 保持在同一层，按候选 `README.md` 复制回环配置模板并启动。设置页的内核管理仍保留两个 Yamabiko 渠道及 TsuLab。退出使用托盘菜单，回退可直接关闭并弃用独立目录。

Release 冷启动时 Chrome 加载了三个入口，TsuLab 0.1.0 由 TSUI 受管启动并上报状态，普通权限停止后代理和控制端口均释放。短载荷数据验收使用 Windows Debug 宿主，分别经 HTTP CONNECT 和 SOCKS5 转发 96 字节，回环 Go Tsubasa 对端与客户端逐字节校验通过，每次上传、下载计数各增加 96 字节，累计连接数增加 1，活动连接归零。

Debug 隔离故障注入覆盖了两个回切请求的缺失文件预检，以及目标 EXE 无法启动时原 Rust 进程正常退出后由新 PID 恢复，原选择保持。具备完整性校验的两个 Yamabiko 测试 EXE 尚待准备，六向切换、真实 Yamabiko 缓存回切、从任一 Yamabiko 恢复和跨内核统计显示仍待验收。本地候选单独归档，正式分发需先完成这些实际运行验收及现有打包流程。
