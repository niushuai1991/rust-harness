//! 中转服务入口：`harness-relay --port 8787 [--web-root ./dist]`
use clap::Parser;
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "harness-relay", about = "Rust Harness 手机远程控制中转服务")]
struct Args {
    /// 监听地址
    #[arg(long, default_value = "0.0.0.0")]
    host: String,
    /// 监听端口
    #[arg(long, default_value_t = 8787)]
    port: u16,
    /// 前端构建产物目录（vite build 的 dist）；缺省时仅使用内嵌产物
    /// （以 --features embed-dist 构建的单二进制）。
    #[arg(long)]
    web_root: Option<PathBuf>,
}

#[tokio::main]
async fn main() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "harness_relay=info".into()),
        )
        .try_init();
    let args = Args::parse();
    let bind: SocketAddr = format!("{}:{}", args.host, args.port)
        .parse()
        .expect("监听地址不合法");
    if let Err(e) = harness_relay::serve(bind, args.web_root).await {
        eprintln!("中转服务退出：{e}");
        std::process::exit(1);
    }
}
