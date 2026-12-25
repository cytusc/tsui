# TSUI Web 控制面板

先启用本机 Yamabiko 的 TCP 控制口。在仓库根目录运行以下命令。

```sh
npm --prefix web ci
npm --prefix web run build
cargo run --locked -- --control 127.0.0.1:9301 web web/dist 8787
```

浏览器打开 <http://127.0.0.1:8787>。开发时保持 Rust 进程运行，再另开终端运行 `npm --prefix web run dev`。Vite 将 `/api` 请求转发到本机 `8787` 端口。
