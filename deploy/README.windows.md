# TSUI Windows x64

TSUI 的 Windows 发布包是一个解压即用的独立目录：包含 TSUI 本身、[Yamabiko 官方稳定版](https://github.com/AFK-in-RL/yamabiko/releases/latest) 内核、Wintun 驱动、Web 控制面板与依赖许可。双击 `tsubasa-tui.exe` 进入系统托盘并准备 Web 面板，配置中已有节点或订阅时自动启动同目录的 yamabiko 内核；左键单击托盘图标在默认浏览器打开面板，右键弹出菜单。

## 首次启动

1. 将 ZIP 解压到**当前用户可写**的目录，例如 `D:\Apps\TSUI`。不要在压缩包内直接运行；如果放在 `Program Files` 等受保护目录，内核更新与配置写入需要管理员权限。
2. 双击 `tsubasa-tui.exe`。程序直接进入托盘，不弹出控制台：
   - 在程序目录发现 `yamabiko.exe` 与 `wintun.dll`；
   - 若缺少 `yamabiko.toml`，自动生成一份不含节点与订阅的基础配置。控制地址默认为 `127.0.0.1:9301`，`tun-addr` 首次从 `10.9.0.10`–`10.9.0.99` 随机选择并保存。已有配置保留原内层地址，缺少顶层 `control` 时自动补上。旧版占位出口配置会迁移为基础配置。
   - 请求一次 Windows 管理员授权（UAC）后以管理员身份运行托盘与面板，显示系统托盘图标；配置中已有节点或订阅时自动启动内核。授权后后续重启内核、保存设置自动重启和内核更新都复用该权限；
   - 在 `127.0.0.1:8787` 提供 Web 控制面板服务。
3. 左键单击托盘图标，浏览器会打开 <http://127.0.0.1:8787>。如果 TSUI 已在运行，再次双击 `tsubasa-tui.exe` 不会重复启动内核，而是直接打开已有面板。

首次打开面板会显示「等待首次配置」。选择「前往订阅」即可在面板完成配置：

- 点击「添加节点」粘贴一条或多条 `tsubasa://` 链接，每行一条。重复链接会跳过。无效链接或同名冲突会提示行号，修正后再导入整批；
- 或点击「添加订阅」填写 HTTP(S) 订阅地址，由 yamabiko 或 TSUI 获取 `tsubasa://` 节点并保存；也可点击「立即更新」重新抓取已保存的订阅；
- 保存首个节点或订阅时，TSUI 会自动请求启动内核；启动时已完成管理员授权，不再重复弹出 UAC。内核上线后即可探测和切换节点；后续修改通过「重启内核」应用，同样复用启动时的管理员权限。

也可以从托盘右键菜单选择「编辑内核配置」，在 `yamabiko.toml` 中填入已有配置的节点与出口。可参考同目录的 `yamabiko.example.toml`。保存后选择「重启内核」。之后再次启动 TSUI 且配置中已有节点或订阅时，会自动启动内核。

## 默认分流规则

首次在面板导入节点或订阅时，TSUI 为 TUN 配置加入远程规则源。已有节点的安装可在「规则 → 添加默认规则源」迁移，再从托盘重启内核。迁移用远程源替换旧版预设域名条目，保留自定义规则和已有分组出口。

面板预设顺序为 AI、去广告、局域网、YouTube、Google、Telegram、GitHub、Netflix、流媒体、社交、游戏平台、国内直连、非中国、漏网之鱼。去广告由内核的域名规则拦截，局域网使用本地 IPv4 网段与本地域名，国内直连由内核国家网段设置管理。非中国只匹配收录的海外域名与地区后缀，漏网之鱼使用默认出口接收未匹配流量。

规则源来自 [MetaCubeX 的 GeoSite HTTPS 域名清单](https://github.com/MetaCubeX/meta-rules-dat/tree/meta/geo/geosite)，配置索引位于 `deploy/windows-rule-providers.txt`。Yamabiko 启动后下载清单，默认每 24 小时检查一次，下载失败时继续使用已有缓存。首次下载完成前，各远程源尚无缓存，局域网和国内直连仍按本地配置处理。也可从「规则 → 刷新规则源」请求立即检查更新，在内核日志查看下载结果。

## 托盘菜单

- **打开面板**：在默认浏览器打开 Web 控制面板（与左键单击托盘图标相同）。
- **编辑内核配置**：在记事本打开同目录的 `yamabiko.toml`。保存后可从托盘重启内核。
- **TUN 模式**：勾选表示 yamabiko 正以 TUN 模式运行。取消勾选会停止内核；再次勾选会直接复用启动时的管理员权限以 TUN 模式启动 yamabiko。
- **重启内核**：停止当前内核并按磁盘上的最新配置重新启动；修改 `yamabiko.toml` 或订阅后使用。
- **检查内核更新**：查询 [AFK-in-RL/yamabiko](https://github.com/AFK-in-RL/yamabiko/releases) 的最新发布，发现有比 `yamabiko.version` 更新的版本时，确认后下载 `windows-amd64` 归档，停止内核、用新文件替换程序目录中的 `yamabiko.exe`、写入新的 `yamabiko.version`，并在原先内核在线时自动重启。下载和替换期间需要可写程序目录，并保持网络畅通。
- **开机启动**：在当前用户的 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 中设置或取消 `TSUI` 自启动项，不修改系统级启动项。
  Yamabiko v313.05 另提供独立的 Windows 系统服务，使用单独的配置目录。使用 TSUI 托盘管理内核时，请只启用 TSUI 的开机启动，避免两个实例同时接管本机网络。TSUI 不会注册或移除该系统服务。
- **退出**：关闭托盘与 TSUI 的 Web 服务；由 TSUI 启动的 yamabiko 内核会一并停止，事先手动启动的内核保持运行。

通过 `--yamabiko` / `--config` 参数或 `YAMABIKO_CORE` / `YAMABIKO_CONFIG` 环境变量可指定其他文件。默认使用 `tsubasa-tui.exe` 同目录的文件。`wintun.dll` 必须与 `yamabiko.exe` 位于同一目录，TUN 模式才能启动。

## 在线更新

面板顶栏发现稳定版后会显示更新胶囊，也可点击左上角 TSUI 标识查看版本并手动检查。确认后由独立执行器等待托盘和面板退出，再替换 `tsubasa-tui.exe`、`tsubasa-cli.exe` 与 `web/`，保留配置、内核、启动参数和工作目录。切换前会注册当前用户的一次性登录恢复入口 `TSUIUpdateRecovery`，成功后自动移除；替换中断或验证失败时自动回滚一次并恢复旧版。更新状态、恢复记录、错误日志与执行器位于 `%LOCALAPPDATA%\TSUI\update\`，最近一份可用备份保留在程序目录下的 `.tsui-update\backup\`。程序位于受保护目录时会沿用托盘的管理员权限；原先由 TSUI 启动的内核会按升级前状态恢复，外部内核不受影响，也不会重复打开浏览器。没有在线更新入口的旧版需先手动解压新版一次。

## 命令行入口

需要终端输出时，在 PowerShell 中使用 `tsubasa-cli.exe`：

```powershell
# 进入 TUI（终端界面）；退出 TUI 不会停止 yamabiko
.\tsubasa-cli.exe tui

# 仅启动 Web 面板（不显示托盘）
.\tsubasa-cli.exe web .\web 8787

# 托盘模式；不传目录和端口时默认使用程序旁的 web 目录和 8787
.\tsubasa-cli.exe --control 127.0.0.1:9301 tray

# 查看本机内核状态
.\tsubasa-cli.exe status

# 从原配置生成带内置独立分流组的副本（先设置 active 为已有节点名）
.\tsubasa-cli.exe init-groups .\yamabiko.toml .\yamabiko-groups.toml
```

不调用 `tui` 子命令且只带 `--yamabiko` / `--config` 等选项时，Windows 下仍默认进入托盘。含空格的路径请加引号。`web` 与 `tray` 的端口只监听 `127.0.0.1`；`web` 模式不会显示托盘，也不会自动启动内核。

## 分流与诊断

- 在概览或规则页按 `p` 输入域名或 IPv4，按 `Enter` 预览并定位匹配的规则。实际 DNS 决策在连接页按 `D` 查看。
- 导入 Geo 规则时，将 `GeoSite.dat` 或 `GeoIP.dat` 放在 `tsubasa-tui.exe` 旁边（或当前目录）。规则页按 `s`，输入 `geosite,steam,games` 或 `geoip,telegram,telegram`。
- Web 面板顶部的「重载域名规则」仅刷新域名分流；其他待生效项通过面板的「重启内核」或托盘右键菜单「重启内核」应用。
- Linux 网关的 LAN 接管、过滤 DNS 中继、网关事件和后台选点策略入口只在 Linux 版提供，Windows 版不包含这些功能。Windows 版通过 yamabiko 的 TUN 接管本机流量，支持为各独立分流组手动选择出口。

## 从源码构建

在仓库根目录使用 Windows x64 Rust MSVC 工具链、Node.js、Python 3 和 curl。

```powershell
rustup target add x86_64-pc-windows-msvc
npm --prefix web ci
npm --prefix web run build
cargo build --locked --release --target x86_64-pc-windows-msvc
cargo run --locked --manifest-path xtask/Cargo.toml -- windows
```

归档工具默认获取 Yamabiko 最新正式发行版，按 GitHub 提供的 SHA256 校验 Windows AMD64 压缩包。查询、下载或校验失败会中止打包。实际内核版本写入 `yamabiko.version` 和 TSUI 发布说明。应用内升级 TSUI 会保留原有内核和配置。

需要固定版本时设置 `YAMABIKO_VERSION`（例如 `v312.25`）。离线打包时同时设置 `YAMABIKO_ZIP`、`YAMABIKO_VERSION` 和 `YAMABIKO_SHA256`。默认下载的内核和 [Wintun 0.14.1](https://www.wintun.net/) 归档缓存在 `build/cache`。可用 `WINTUN_ZIP` 指定本地 Wintun 归档，或用 `WINTUN_DLL` 指定 amd64 驱动。

ZIP 与 `.zip.sha256` 文件输出到 `dist`。ZIP 根目录包含图形入口 `tsubasa-tui.exe`、命令行入口 `tsubasa-cli.exe`、`yamabiko.exe`、`wintun.dll`、`yamabiko.version`、`yamabiko.example.toml`、`web/` 和文档许可。Geo 数据、订阅和节点仍需自行准备。
