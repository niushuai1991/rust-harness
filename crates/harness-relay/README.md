# harness-relay 中转服务

手机远程控制的中转服务：负责配对鉴权、心跳与业务帧透传，同时托管手机访问的前端构建产物。
中转不解析业务负载、不落盘；所有远程命令在桌面端执行（见 [docs/specs/remote-mobile-control.md](../../docs/specs/remote-mobile-control.md)）。

## 构建与运行

```bash
# 仓库根目录构建（Windows 开发机或 Linux 服务器均可）
cargo build --release -p harness-relay

# 服务器上先构建前端产物并随二进制一起部署
npm run build          # 产出 dist/
# 部署目录布局：
#   harness-relay        （二进制）
#   dist/                （前端构建产物）
./harness-relay --host 0.0.0.0 --port 8787 --web-root ./dist
```

- `--host`：监听地址，默认 `0.0.0.0`。
- `--port`：监听端口，默认 `8787`。
- `--web-root`：前端构建产物目录（vite build 的 `dist`），缺目录时返回内建提示页。

## HTTPS 与 WSS

中转本身只监听 HTTP；生产部署必须经反向代理终结 TLS（手机浏览器要求安全上下文才能
在部分能力下稳定运行，且 WSS 需要证书）。Caddy 最小配置：

```caddy
relay.example.com {
    reverse_proxy /ws  127.0.0.1:8787
    reverse_proxy      127.0.0.1:8787
}
```

Nginx 等价配置需开启 WebSocket 升级头（`Upgrade`/`Connection`）并把 `/ws` 转发到同一端口。

## 配对流程

1. 桌面端「设置 → 手机连接」填入服务器地址（`https://relay.example.com`）并启用；
2. 桌面生成 8 位一次性配对码（5 分钟有效），渲染为二维码；
3. 手机扫码打开 `<server>/pair/<code>`，配对成功后两端进入透传房间；
4. 断线后两端凭房间 token 自动重连；房间在两端均离线 10 分钟后回收，届时重新扫码即可。

## 安全边界

- 配对码一次性、5 分钟过期；房间 token 仅存两端本地与中转内存。
- 中转只透传 `data` 帧，不解析、不记录业务内容。
- 部署在自有服务器：请启用 HTTPS（反向代理）并限制端口暴露面；进程重启即清空全部房间状态。
