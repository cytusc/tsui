# 家里云 perf.9 独立试用

两个内核源码均使用 cytusc 下的 perf/v310.34-perf.9 分支。将 yamabiko 和 tsubasa 放在同一父目录。在父目录使用 Go 1.27.3 编译。

```bash
export GOWORK="$PWD/yamabiko/go.work.perf9" GOFLAGS=-mod=readonly CGO_ENABLED=0 GOOS=linux
flags="-s -w -X github.com/AFK-in-RL/tsubasa/version.Version=310.34-perf.9"
GOARCH=amd64 go build -trimpath -pgo=off -ldflags="$flags" -o tsubasa-tun ./tsubasa/cmd/tsubasa-tun
GOARCH=arm64 go build -trimpath -pgo=off -ldflags="$flags" -o yamabiko-arm64 ./yamabiko/cmd/yamabiko
```

## 服务端

适用于 IPv4 转发已经开启的 Linux 主机。先确认 UDP 35431、172.31.253.0/30 和 tsup9 未占用。将 server、tsubasa-tun 放在 /opt/tsu-perf9 下，目录和程序权限 0700。uplink 文件一行存放出口网卡名与公网 IPv4，中间用空格分隔。server.env 使用 0600 权限，存放 TSUBASA_PASSWORD 变量，值为本次独立生成的 32 字节随机数的十六进制表示。密钥、节点链接和实际配置均不入库。

将 tsu-perf9.service 安装到 /etc/systemd/system，执行 daemon-reload 和 enable --now。仅将指定公网地址的 UDP 35431 转给独立命名空间。正式 15300 和原有 TUN 保持不变。检查 ip netns exec tsu-perf9 ss -lun 和 systemctl is-active tsu-perf9。停止服务后确认 tsup9 和带 tsu-perf9 标记的 iptables 规则消失。

## 家里云

仅适用于使用 /opt/tsu/gateway run 的现有 bash 网关。独立目录中准备 yamabiko-arm64、home.py、activate-home、home-rollback、90-perf9.conf。用安全通道临时传入 server.env。执行以下命令前确认网关配置使用单行 nodes 数组，且专用分流保持不变。

```bash
umask 077
sha256sum /etc/tsu/yamabiko.toml >before.sha
python3 home.py /etc/tsu/yamabiko.toml "$ENDPOINT" server.env candidate.toml
```

ENDPOINT 为出口地址加端口 35431。独立 SOCKS 验证通过后执行 bash activate-home。脚本会备份原始 TOML，用独立网关启动副本和 systemd 覆盖项切换客户端，重启时会短暂中断连接。五分钟内确认 /run/tsu/state 为 active、默认节点和内核版本正确、DNS 与 HTTPS 可用后执行 systemctl stop tsu-perf9-rollback.timer，否则系统自动恢复原配置。完成后清理暂存文件。原服务的开机策略不变。

手动回退先执行 /opt/tsu-perf9/home-rollback。该命令恢复整个试用前配置，若试用后又改过配置，应先保留后续改动。确认家里云恢复后在出口执行 systemctl disable --now tsu-perf9。TSUI 更新或重装后需要重新核对网关启动脚本和试用覆盖项。
