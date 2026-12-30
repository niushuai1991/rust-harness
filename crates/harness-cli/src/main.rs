//! `harness` 命令行入口：JSON-RPC 宿主与 Agent 任务驱动。
use clap::{Parser, Subcommand};
use harness_cli::{config, manage, run, serve};
use harness_contracts::{AppError, AppResult};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "harness",
    version,
    about = "Rust Harness：本地开发协作 Agent 命令行"
)]
#[command(subcommand_required = true, arg_required_else_help = true)]
struct Cli {
    /// 数据目录（默认 RUST_HARNESS_DATA_DIR 或 ~/.RustHarness）
    #[arg(long, global = true, value_name = "PATH")]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// stdio JSON-RPC 长连接宿主（推送 session.event）
    Rpc,
    /// 服务模式：进程常驻，手机经中转远程连接使用
    Serve(serve::ServeArgs),
    /// ACP（Agent Client Protocol）v1 agent 端，供编辑器客户端经 stdio 接入
    Acp {
        /// 模型 ID（缺省用 cli.default_model）
        #[arg(long)]
        model: Option<String>,
        /// 能力预设（显式 --model 优先于预设字段）
        #[arg(long)]
        preset: Option<String>,
    },
    /// 单次 JSON-RPC 调用并打印结果
    Call {
        /// 方法名，如 workspace.list
        method: String,
        /// JSON 参数
        #[arg(default_value = "{}")]
        params: String,
    },
    /// 一次性执行 Agent 任务，流式输出后退出
    Run(run::Args),
    /// 会话查看
    Sessions(manage::SessionsArgs),
    /// 数据库维护
    Db(manage::DbArgs),
    /// 审阅工作副本改动
    Diff(manage::DiffArgs),
    /// 审阅后同步到原项目
    Apply(manage::ApplyArgs),
    /// 模型管理
    Models(manage::ModelsArgs),
    /// 配置读取与保存（settings KV 白名单）
    Config(config::ConfigArgs),
    /// 预设管理
    Presets(manage::PresetsArgs),
    /// 技能管理
    Skills(manage::SkillsArgs),
    /// 插件管理（文件插件）
    Plugin(manage::PluginArgs),
    /// 审核项目 Hook 信任
    Hooks {
        #[command(subcommand)]
        action: HookAction,
    },
    /// ChatGPT 账号登录（浏览器 OAuth）
    Login(manage::LoginArgs),
    /// 登出 ChatGPT 账号并清除本地凭据
    Logout,
}

#[derive(Subcommand)]
enum HookAction {
    /// 查看当前会话执行目录中的 Hook
    Review {
        #[arg(long)]
        session: String,
    },
    /// 信任刚刚审核的指定摘要
    Trust {
        #[arg(long)]
        session: String,
        #[arg(long)]
        digest: String,
    },
    /// 撤销指定摘要的信任
    Revoke {
        #[arg(long)]
        session: String,
        #[arg(long)]
        digest: String,
    },
}

fn data_dir(cli: &Cli) -> AppResult<PathBuf> {
    harness_platform::resolve_data_dir(cli.data_dir.clone())
}

#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

async fn run() -> AppResult<()> {
    let cli = Cli::parse();
    let dir = data_dir(&cli)?;
    // config 只做 settings KV 读写，不承载会话执行：免 host.lock 打开，
    // 桌面端或服务模式占用数据目录时仍可用；其余命令保持宿主互斥。
    if let Commands::Config(args) = cli.command {
        let runtime = harness_runtime::Runtime::open_without_host_lock(dir).await?;
        return config::execute(runtime, args).await;
    }
    let runtime = harness_runtime::Runtime::open(dir).await?;
    let orch = harness_orchestration::install(runtime.clone())?;
    let _browser = harness_browser::install(runtime.clone())?;
    match cli.command {
        Commands::Rpc => harness_cli::serve(runtime).await,
        Commands::Serve(args) => serve::execute(runtime, orch, args).await,
        Commands::Acp { model, preset } => {
            harness_cli::acp::serve(runtime, harness_cli::acp::AcpOptions { model, preset }).await
        }
        Commands::Call { method, params } => {
            let parsed: serde_json::Value =
                serde_json::from_str(&params).map_err(|e| AppError::new("JSON", e.to_string()))?;
            println!("{}", harness_cli::dispatch(runtime, &method, parsed).await?);
            Ok(())
        }
        Commands::Run(args) => {
            let code = run::execute(runtime, args).await?;
            if code != 0 {
                std::process::exit(code);
            }
            Ok(())
        }
        Commands::Sessions(args) => manage::sessions(runtime, args).await,
        Commands::Db(args) => manage::db(runtime, args).await,
        Commands::Diff(args) => manage::diff(runtime, args).await,
        Commands::Apply(args) => manage::apply(runtime, args).await,
        Commands::Models(args) => manage::models(runtime, args).await,
        // config 已在宿主打开前免锁分流，不会进入本 match。
        Commands::Config(_) => unreachable!("config 在宿主打开前分流"),
        Commands::Presets(args) => manage::presets(runtime, args).await,
        Commands::Skills(args) => manage::skills(runtime, args).await,
        Commands::Plugin(args) => manage::plugin(runtime, args).await,
        Commands::Hooks { action } => {
            match action {
                HookAction::Review { session } => println!(
                    "{}",
                    serde_json::to_string_pretty(&runtime.review_project_hooks(&session).await?)
                        .map_err(|e| AppError::new("JSON", e.to_string()))?
                ),
                HookAction::Trust { session, digest } => {
                    runtime.trust_project_hook(&session, &digest).await?
                }
                HookAction::Revoke { session, digest } => {
                    runtime.revoke_project_hook(&session, &digest).await?
                }
            }
            Ok(())
        }
        Commands::Login(args) => manage::login(runtime, args).await,
        Commands::Logout => manage::logout(runtime).await,
    }
}
