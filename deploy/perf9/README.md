# 历史 perf.9 试用工具

服务端部署已迁到 cytusc/tsubasa 的 deploy/isolated。以下是旧安装方式的记录，仅用于重现历史试用，已迁至标准路径的网关不要再次执行。

## 家里云

仅适用于使用 /opt/tsu/gateway run 的现有 bash 网关。独立目录中准备 yamabiko-arm64、home.py、activate-home、home-rollback、90-perf9.conf。用安全通道临时传入 server.env。执行以下命令前确认网关配置使用单行 nodes 数组，且专用分流保持不变。

```bash
umask 077
sha256sum /etc/tsu/yamabiko.toml >before.sha
python3 home.py /etc/tsu/yamabiko.toml "$ENDPOINT" server.env candidate.toml
```

ENDPOINT 为出口地址加端口 35431。独立 SOCKS 验证通过后执行 bash activate-home。脚本会备份原始 TOML，用独立网关启动副本和 systemd 覆盖项切换客户端，重启时会短暂中断连接。五分钟内确认 /run/tsu/state 为 active、默认节点和内核版本正确、DNS 与 HTTPS 可用后执行 systemctl stop tsu-perf9-rollback.timer，否则系统自动恢复原配置。完成后清理暂存文件。原服务的开机策略不变。

手动回退先执行 /opt/tsu-perf9/home-rollback。该命令恢复整个试用前配置，若试用后又改过配置，应先保留后续改动。确认家里云恢复后在出口执行 systemctl disable --now tsu-perf9。TSUI 更新或重装后需要重新核对网关启动脚本和试用覆盖项。