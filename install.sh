#!/usr/bin/env bash
# Run with bash <(wget -qO- .../install.sh) [tsubasa|yamabiko|tsui].
# Keep the entry point self-contained: /dev/fd/* from process substitution is not seekable.
tsui_cli() {
    set -euo pipefail
    umask 077
    die() { printf '错误：%s\n' "$*" >&2; exit 1; }
    usage() {
        if [[ -z $role ]]; then
            echo '安装：bash install.sh [tsubasa|yamabiko|tsui] [--kernel custom|official|v版本] [--check|--manage]'
            echo '不指定角色时显示菜单。--check 只查询版本及摘要，--manage 只为已有服务安装管理命令。'
        else
            echo "$ctl  status | start | stop | restart | logs | enable | disable | check | upgrade [v版本]"
            if [[ $role != tsui ]]; then echo "$ctl  version | rollback"; fi
            if [[ $role == tsubasa ]]; then echo 'tsubasa node  显示含密钥的节点，仅供管理员查看'; fi
        fi
    }
    choose() {
        local choice
        echo '1) Tsubasa 服务端    2) Yamabiko 独立客户端    3) TSUI ARM64 网关'
        read -rp '选择部署角色 [1-3]：' choice || die '请指定部署角色'
        case $choice in 1) role=tsubasa;; 2) role=yamabiko;; 3) role=tsui;; *) die '无效角色';; esac
    }
    latest() {
        local url
        url=$(curl -qfsSI --max-time 30 -o /dev/null -w '%{redirect_url}' "https://github.com/$1/releases/latest") || return 1
        [[ $url == "https://github.com/$1/releases/tag/"* ]] || die "无法确定 $1 的正式版本"
        printf '%s\n' "${url##*/}"
    }
    fetch() {
        curl -qfsSL --proto '=https' --proto-redir '=https' --retry 2 --connect-timeout 15 --max-time 240 -o "$2" "$1"
    }
    package() {
        local project=$1 repo=$2 tag=$3 base sums url hash archive
        if [[ -z $tag ]]; then tag=$(latest "$repo"); fi
        if [[ $project == tsui ]]; then
            [[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die 'TSUI 版本格式错误'
            base=tsui-$tag-linux-arm64
            sums=SHA256SUMS
        else
            if [[ $repo == AFK-in-RL/* ]]; then
                [[ $tag =~ ^v[0-9]+\.[0-9]+(\.[0-9]+)?$ ]] || die '官方版本格式错误'
            else
                [[ $tag =~ ^v[0-9]+\.[0-9]+-perf\.[0-9]+$ ]] || die '自编译版本应为 vX.Y-perf.N'
            fi
            base=$project-${tag#v}-linux-$arch
            sums=SHA256SUMS-${tag#v}
        fi
        archive=$base.tar.gz
        url=https://github.com/$repo/releases/download/$tag
        fetch "$url/$sums" "$work/sums"
        hash=$(awk -v file="$archive" '$2==file || $2=="*"file {print $1}' "$work/sums")
        [[ $hash =~ ^[0-9a-f]{64}$ ]] || die "$archive 缺少唯一的 SHA256 摘要"
        echo "$repo $tag  $archive  SHA256 $hash"
        [[ $action != check ]] || return 0
        fetch "$url/$archive" "$work/$archive"
        (cd "$work" && printf '%s  %s\n' "$hash" "$archive" | sha256sum -c -)
        tar -tzf "$work/$archive" | awk -F/ -v root="$base" '$1!=root {exit 1} {for(i=1;i<=NF;i++) if($i=="..") exit 1}' || die '归档路径异常'
        tar -tvzf "$work/$archive" | awk '!/^[-d]/ {exit 1}' || die '归档包含链接或特殊文件'
        tar -xzf "$work/$archive" --no-same-owner -C "$work"
        unpacked=$work/$base
    }
    kernel() {
        local project=yamabiko repo=cytusc/yamabiko tag=
        if [[ $role == tsubasa ]]; then project=tsubasa; repo=cytusc/tsubasa; fi
        case $selector in
            custom) channel=custom;;
            official) channel=official;;
            v*-perf.*) channel=custom; tag=$selector;;
            v*) channel=official; tag=$selector;;
            *) die '内核应为 custom、official 或发行标签';;
        esac
        if [[ $channel == official ]]; then
            [[ $role != tsubasa ]] || die '服务端仅支持自编译正式版'
            repo=AFK-in-RL/yamabiko
        fi
        package "$project" "$repo" "$tag"
    }
    save_command() {
        local dest=$bin/$ctl stage
        if [[ -e $dest || -L $dest ]]; then
            if [[ $action != manage || ! -f $dest || -L $dest ]] || ! grep -Fxq "# TSUI manager: $role" "$dest"; then
                die "已有 $dest，未覆盖"
            fi
        fi
        stage=$(mktemp "$bin/.$ctl.XXXXXX")
        pending=$stage
        {
            echo '#!/usr/bin/env bash'
            echo "# TSUI manager: $role"
            declare -f tsui_cli
            printf 'tsui_cli %q %q "$@"\n' "$role" "$channel"
        } > "$stage"
        bash -n "$stage"
        chmod 755 "$stage"
        mv -fT "$stage" "$dest"
        pending=
        echo "管理命令已安装：$ctl status、$ctl logs、$ctl upgrade。运行 $ctl help 查看全部命令。"
    }
    clean_up() {
        local rc=$?
        trap - EXIT INT TERM HUP
        set +e
        if [[ -n $restore ]]; then
            echo '切换失败，正在恢复原程序。' >&2
            if mv -fT "$restore" "$live" && systemctl restart "$unit" && healthy "$oldhash"; then
                echo '已恢复原程序，服务已启动。' >&2
            else
                echo "自动恢复失败，请检查 $unit 和 $backup，保留现场 $work。" >&2
                exit 1
            fi
        fi
        if [[ $installing == yes ]]; then
            if [[ $enabled == yes ]] && ! systemctl disable --now "$unit"; then
                echo "无法确认 $unit 已停止，保留安装文件，请检查服务。" >&2
            else
                rm -f -- "${created[@]}"
                systemctl daemon-reload
            fi
        fi
        if [[ -n $pending ]]; then rm -f -- "$pending"; fi
        if [[ -n $work ]]; then rm -rf -- "$work"; fi
        exit "$rc"
    }
    new_file() {
        local src=$1 dst=$2 mode=$3
        (set -C; : > "$dst") || die "无法创建 $dst"
        created+=("$dst")
        cat "$src" > "$dst"
        chmod "$mode" "$dst"
    }
    install_service() {
        local path host password flags link
        local -a paths=("$bin/$program" "$units/$unit" "$bin/$ctl") args
        if [[ $role == tsubasa ]]; then paths+=("$etc/tun.env" "$etc/node.txt"); else paths+=("$etc/yamabiko.toml" "$etc/yamabiko.env"); fi
        for path in "${paths[@]}"; do
            [[ ! -e $path && ! -L $path ]] || die "已有 $path，若已部署可加 --manage 安装管理命令"
        done
        if systemctl cat "$unit" >/dev/null 2>&1; then die "系统已有 $unit，请使用 --manage"; fi
        kernel
        local exe=$unpacked/$program template=$unpacked/deploy/systemd
        [[ -x $exe && -f $template/$unit ]] || die '缺少可执行程序或服务模板'
        if [[ $role == tsubasa ]]; then
            read -rp '客户端可访问的服务端域名或 IP（可含端口）：' host
            [[ -n $host && $host != -* && $host != *[[:space:]@/]* ]] || die '请填写有效的服务端地址'
            password=$(od -An -N32 -tx1 /dev/urandom | tr -d ' \n')
            [[ ${#password} == 64 ]] || die '生成密钥失败'
            flags=$(sed -n 's/^TSUBASA_FLAGS=//p' "$template/tun.env.example")
            [[ -n $flags && $flags != *$'\n'* ]] || die '无效的服务参数模板'
            read -ra args <<< "$flags"
            TSUBASA_PASSWORD=$password "$exe" "${args[@]}" -link "$host" > "$work/node.txt"
            grep -q '^tsubasa://' "$work/node.txt" || die '生成节点失败'
            printf 'TSUBASA_PASSWORD=%s\nTSUBASA_FLAGS=%s\n' "$password" "$flags" > "$work/tun.env"
        else
            [[ -t 0 ]] || die '请在交互终端输入节点或订阅'
            read -rsp '粘贴节点或订阅（输入不回显）：' link
            echo
            [[ -n $link ]] || die '节点不能为空'
            printf '%s\n' "$link" | "$exe" -config "$work/yamabiko.toml" -init >/dev/null 2>&1 || die '初始化失败，请检查节点或订阅'
            [[ -s $work/yamabiko.toml ]] || die '客户端配置为空'
        fi
        mkdir -p "$etc"
        installing=yes
        new_file "$exe" "$bin/$program" 755
        new_file "$template/$unit" "$units/$unit" 644
        if [[ $role == tsubasa ]]; then
            new_file "$work/tun.env" "$etc/tun.env" 600
            new_file "$work/node.txt" "$etc/node.txt" 600
        else
            new_file "$work/yamabiko.toml" "$etc/yamabiko.toml" 600
        fi
        systemctl daemon-reload
        enabled=yes
        systemctl enable --now "$unit"
        systemctl is-active --quiet "$unit"
        save_command
        installing=no
    }
    gateway() {
        local addr router ui path
        for path in "$bin/$ctl" "$units"/tsu-{gateway.service,web.service,web.socket,web-proxy.service}; do
            [[ ! -e $path && ! -L $path ]] || die "已有 $path，请使用 --manage"
        done
        addr=$(ip -4 -o addr show dev eth0 scope global | awk 'NR!=1 || / dynamic / || $3!="inet" {exit 1} {print $4}') || die 'eth0 需要唯一静态地址'
        router=$(ip -4 route show default dev eth0 | awk 'NR!=1 || $1!="default" || $2!="via" {exit 1} {print $3}') || die 'eth0 需要唯一默认路由'
        [[ $addr =~ ^[0-9.]+/24$ && $router =~ ^[0-9.]+$ ]] || die '需要 eth0 静态私网 /24 和同网段路由器'
        package tsui cytusc/tsui "$ui_tag"
        ui=$unpacked
        kernel
        printf 'address = "%s"\nrouter = "%s"\n' "$addr" "$router" > "$ui/network.toml"
        YAMABIKO=$unpacked/yamabiko bash "$ui/install.sh"
        systemctl is-active --quiet tsu-web.socket
        save_command
        echo '网关面板 http://127.0.0.1:8787，使用 tsu 打开终端界面。'
    }
    live_pid() {
        systemctl is-active --quiet "$unit" || return 1
        systemctl show -p MainPID --value "$unit"
    }
    sha() { sha256sum "$1" | cut -d ' ' -f 1; }
    healthy() {
        local pid
        pid=$(live_pid) || return 1
        [[ $pid =~ ^[1-9][0-9]+$ ]] || return 1
        sleep 5
        [[ $(live_pid) == "$pid" && $(readlink -e "/proc/$pid/exe") == "$live" && $(sha "/proc/$pid/exe") == "$1" ]]
    }
    switch_service() {
        local pid src target mode staged undo
        pid=$(live_pid) || die "请先启动 $unit"
        [[ $pid =~ ^[1-9][0-9]+$ ]] || die '无有效主进程'
        live=$(readlink -e "/proc/$pid/exe")
        [[ -f $live && ( ${live##*/} == "$program" || ${live##*/} == "$program"-* ) ]] || die '正在运行的程序名与服务不符'
        mode=$(stat -c %a "$live")
        [[ $(stat -c %u "$live") == 0 && $mode =~ ^[0-7][0145][0145]$ ]] || die '请核对程序所有者和权限'
        oldhash=$(sha "$live")
        if [[ $action == rollback ]]; then
            src=$backup/previous
            [[ -f $src && -f $backup/previous.sha256 && $(sha "$src") == "$(<"$backup/previous.sha256")" ]] || die '无可验证的升级前备份'
        else
            kernel
            src=$unpacked/$program
            [[ -x $src ]] || die '发行包缺少可执行程序'
        fi
        target=$(sha "$src")
        if [[ $oldhash == "$target" ]]; then echo '已是目标版本，未重启。'; return; fi
        [[ $(live_pid) == "$pid" && $(sha "$live") == "$oldhash" ]] || die '服务已变化，取消切换'
        if [[ $action == upgrade ]]; then
            cp "$live" "$backup/previous.tmp"
            [[ $(sha "$backup/previous.tmp") == "$oldhash" ]] || die '备份校验失败'
            mv -fT "$backup/previous.tmp" "$backup/previous"
            printf '%s\n' "$oldhash" > "$backup/previous.sha256"
        fi
        staged=$(mktemp "${live}.new.XXXXXX")
        pending=$staged
        cat "$src" > "$staged"
        chmod "$mode" "$staged"
        [[ $(sha "$staged") == "$target" ]] || die '替换前校验失败'
        undo=$staged.old
        ln "$live" "$undo"
        restore=$undo
        mv -fT "$staged" "$live"
        systemctl restart "$unit"
        healthy "$target" || die '服务进程或运行文件检查失败'
        restore=
        rm -f -- "$undo"
        echo "$unit 已切换，请复核实际连接。"
    }

    role=$1 channel=$2
    shift 2
    bin=/usr/local/bin etc=/etc/tsubasa units=/etc/systemd/system
    ui_tag='' selector=$channel
    if [[ -z $role ]]; then
        case ${1:-} in
            help|--help|-h) usage; return;;
            '') choose;;
            *) role=$1; shift;;
        esac
        action=install
        if [[ $role == tsui ]]; then selector=official; fi
        while (($#)); do
            case $1 in
                --kernel) selector=${2:?缺少内核版本}; shift;;
                --tsui) ui_tag=${2:?缺少网关版本}; shift;;
                --check|--manage) [[ $action == install ]] || die '操作冲突'; action=${1#--};;
                *) die "未知参数 $1";;
            esac
            shift
        done
    else
        action=${1:-help}
        if [[ $action == update ]]; then action=upgrade; fi
        if [[ $action == upgrade ]]; then
            [[ $# -le 2 ]] || die '升级仅接受一个目标标签'
            if [[ $role == tsui ]]; then ui_tag=${2:-}; else selector=${2:-$channel}; fi
        else
            [[ $# -le 1 ]] || die '参数过多'
        fi
        case $action in help|-h|--help|status|start|stop|restart|logs|enable|disable|version|node|check|upgrade|rollback) ;; *) die '未知操作，请使用 help';; esac
    fi
    case $role in
        tsubasa) ctl=tsubasa; program=tsubasa-tun;;
        yamabiko) ctl=yamabikoctl; program=yamabiko;;
        tsui) ctl=tsuictl; program=tsu-gateway;;
        *) die '角色应为 tsubasa、yamabiko 或 tsui';;
    esac
    [[ $role == tsui || -z $ui_tag ]] || die '--tsui 仅适用于网关'
    unit=$program.service
    case $action in help|-h|--help) usage; return;; esac
    if [[ $action != check && $(id -u) != 0 ]]; then die '请先用 sudo -i 进入 root 终端'; fi
    case $action in
        logs) exec journalctl -u "$unit" -n 80 -f;;
        status|start|stop|restart|enable|disable)
            if [[ $role == tsui ]]; then exec "$bin/tsu" "$action"; fi
            exec systemctl "$action" "$unit";;
        node) [[ $role == tsubasa && -t 1 ]] || die '仅允许管理员在终端查看服务端节点'; exec cat "$etc/node.txt";;
        version) [[ $role != tsui ]] || die '网关请使用 tsu status'; pid=$(live_pid); exec "/proc/$pid/exe" -version;;
        manage)
            systemctl cat "$unit" >/dev/null || die "未安装 $unit"
            channel=$selector
            [[ $channel == custom || ( $channel == official && $role != tsubasa ) ]] || die '请选择适用的发行渠道'
            save_command
            return;;
    esac
    if [[ $role == tsui && $action == upgrade ]]; then
        if [[ -z $ui_tag ]]; then ui_tag=$(latest cytusc/tsui); fi
        [[ $ui_tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die '无效的网关版本'
        curl -qfsS --noproxy '*' --max-time 180 -H 'X-TSUI: panel' -H 'Content-Type: application/json' \
            --data "{\"version\":\"${ui_tag#v}\"}" http://127.0.0.1:8787/api/update/install
        echo ' 已提交签名更新任务，请在本机面板确认完成状态。'
        return
    fi
    [[ $role != tsui || $action != rollback ]] || die '网关回退请参照部署文档'
    case $(uname -m) in x86_64|amd64) arch=amd64;; aarch64|arm64) arch=arm64;; *) die '不支持该架构';; esac
    [[ $role != tsui || $arch == arm64 ]] || die 'TSUI 网关仅支持 ARM64'
    work=$(mktemp -d)
    restore='' pending='' installing=no enabled=no created=()
    trap clean_up EXIT
    trap 'exit 130' INT TERM HUP
    if [[ $action == check ]]; then
        if [[ $role == tsui ]]; then package tsui cytusc/tsui "$ui_tag"; fi
        kernel
        return
    fi
    [[ $(uname -s) == Linux && -d /run/systemd/system && -c /dev/net/tun ]] || die '需要 Linux、systemd 和 /dev/net/tun'
    command -v flock >/dev/null || die '缺少 flock，请安装 util-linux'
    backup=/var/backups/tsui/$program
    mkdir -p "$backup"
    [[ ! -L $backup && $(stat -c %u:%a "$backup") == 0:700 ]] || die "请检查 $backup 的 root 权限和模式 0700"
    exec 9>"$backup/lock"
    flock -n 9 || die '另一个安装或升级任务正在运行'
    if [[ $action == install ]]; then
        for tool in curl tar sha256sum ip systemctl; do command -v "$tool" >/dev/null || die "缺少 $tool"; done
        if [[ $role == tsubasa ]]; then command -v iptables >/dev/null || die '缺少 iptables'; fi
        if [[ ! -d $bin ]]; then (umask 022; mkdir -p "$bin"); fi
        if [[ $role == tsui ]]; then gateway; else install_service; fi
    else
        switch_service
    fi
}
tsui_cli '' custom "$@"
