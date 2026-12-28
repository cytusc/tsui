# TSUI 管理端开发规范

维护 Windows 托盘、Web 面板、Linux 网关及部署发布工具。先读 [贡献说明](CONTRIBUTING.md) 和 [安全说明](SECURITY.md)，涉及安装、内核或发行时再读 [部署与发布指南](docs/deployment.md) 和 [内核渠道](docs/kernel-channels.md)。

## 开发与验收

- 托盘操作检查 `src/tray.rs` 的权限、忙碌状态和失败恢复。面板接口同时核对 `src/web.rs` 和 `web/src/`。内核切换与应用更新分别检查 `src/kernel.rs` 和 `src/update/`，验证签名、摘要、失败回退与配置保留。
- Windows ZIP 默认内置上游官方稳定内核。更新时保留用户选择。Linux 独立服务默认使用性能版，网关默认使用官方内核。保留根目录 Bash 安装入口和已有管理命令，用户运行不应依赖 Python 或源码编译。
- Rust 改动运行 `cargo fmt --all --check`、`cargo test --locked` 和 `cargo clippy --locked --all-targets -- -D warnings`。发布脚本运行 `python -B -m unittest discover -s tests -p 'test_*.py'`。安装器运行 `bash tests/install_bash.sh`。完整 Linux 检查见 `bash scripts/check.sh`。Windows 和网关特有行为需分别验证。
- 仅在隔离配置与空闲端口上测试。升级演练核对节点、订阅、标签、分流和规则文件，不使用正式密钥做测试签名。

## 发布

`origin` 应指向 `cytusc/tsui`。候选推送至 `origin/dev`，等待 CI 通过。核对 Cargo.toml、Cargo.lock 和 CHANGELOG.md 的版本。在项目根目录运行 `python -B -m scripts.release --tsui "$ui"`，其中 `ui` 为目标标签。授权发布时追加 `--publish`，只读复核历史版使用 `--verify`。需要联合发版时增加 `--perf "$perf"`。全部选定附件通过验包后才快进稳定首页 `main`。有独有提交时先合并到 `dev` 重验，历史标签用于回退。

可再生目录包括 `target/`、`xtask/target/` 和前端构建缓存。保护 `.local/`、用户配置和签名密钥。

## 每次开始与交付

- 在仓库根目录执行 `git status -sb`、`git branch -vv` 和 `git worktree list`。先读相关实现、测试和已有改动。保留他人的修改，日志中隐藏真实地址、节点、订阅、口令和密钥。
- 日常开发、测试及性能优化使用 `dev`。若当前是 `main`，先定位已有开发工作树。只有工作区干净且没有其他工作树占用时才切换分支。修改保持单一目标，行为变化补回归测试。
- 交付前执行 `git diff --check` 和 `git status --short`，另查新增文件与暂存差异。说明影响、验证结果、未测项及回退方式。按授权提交、推送、发布或部署。提交使用中文摘要，显式选择本次文件。

## 归档与清理

- 临时构建和试验放在仓库外的独立临时目录。需要复用的成果集中保存到受限归档根目录下的 `<项目>/<日期>-<主题>/`，本机沿用 `E:\TSUI-backups`。归档附 README，记录基线提交、补丁顺序、环境、复现命令、结果、局限和恢复步骤。
- 保留源码、独有改动、脱敏数据和报告。生成 `SHA256SUMS` 后从归档目录运行 `sha256sum -c SHA256SUMS`，确认可恢复后再清理源副本。敏感配置和签名材料单独受限保存，禁止进入仓库、普通实验包和发布附件。
- 仅清理本次生成或明确授权的可再生产物。先核对真实路径、跟踪状态和占用情况，避免递归清理父目录。保留工作树、stash、上游引用、历史标签和必要回退副本。禁止用 `git clean -fdx` 或强制重置代替逐项检查。
