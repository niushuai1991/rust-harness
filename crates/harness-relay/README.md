# harness-relay 中转服务

手机远程控制的中转服务：负责配对鉴权、心跳与业务帧透传，同时托管手机访问的前端构建产物。
中转不解析业务负载、不落盘；所有远程命令在桌面端执行（见 [docs/specs/remote-mobile-control.md](../../docs/specs/remote-mobile-control.md)）。

## 构建与运行

两种部署形态：单二进制（推荐，前端页面内嵌）或二进制 + dist 目录（调试用）。

```bash
# 形态一：单二进制分发（推荐）。先构建前端，再以内嵌方式编译中转：
npm run build                                  # 仓库根执行，产出 dist/
cargo build --release -p harness-relay --features embed-dist
# 服务器上只需要一个二进制，无需携带 dist 目录：
./harness-relay --host 0.0.0.0 --port 8787

# 形态二：外置目录（调试前端或热更新时用）
cargo build --release -p harness-relay
./harness-relay --host 0.0.0.0 --port 8787 --web-root ./dist
```

- `--host`：监听地址，默认 `0.0.0.0`。
- `--port`：监听端口，默认 `8787`。
- `--web-root`：前端构建产物目录；缺省时仅使用内嵌产物。磁盘目录里缺 `index.html`
  时回落内嵌产物，两者都没有时返回内建提示页。
- `--features embed-dist`：编译期内嵌仓库根 `dist/`（`include_dir`）；构建顺序必须是
  先 `npm run build` 再编译本 crate。`--all-features` 构建时若 `dist/` 不存在，
  build.rs 会生成占位首页兜底，不会失败。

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
- 命令白名单与审计在桌面端落地：白名单外的命令直接拒绝（`CMD_FORBIDDEN`），
  手机发起的命令、配对与上下线记录在桌面数据目录 `remote-audit.jsonl`，
  设置页「手机连接 → 最近远程活动」可查看最近 20 条。
