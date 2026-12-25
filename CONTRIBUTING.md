# 参与开发

请在独立分支上提交范围明确的变更，说明目标、验证结果和影响范围。使用中文提交摘要，前缀可用 feat、fix、docs、test 或 chore。

在仓库根目录运行 `bash scripts/check.sh`。建议使用稳定版 Rust、Python 3.11+ 和 Bash。CI 只运行无需真实节点、root 和网络设备的测试。

网关测试需要单独的 Linux 环境。阅读 [部署文档](deploy/README.md) 后再执行。请用虚构地址和示例数据编写测试，不要提交本机配置、订阅、节点、抓包或带标识的终端截图。

提交变更前请检查文件清单并阅读 [安全说明](SECURITY.md)。
