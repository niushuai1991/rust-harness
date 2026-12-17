# harness CLI Linux 一键安装规范

- 日期：2026-12-16
- 状态：现行规范
- 范围：`harness` CLI 在 Linux 下的分发资产、CI 发布链路与一键安装脚本；不含 Windows 安装链路、Linux 桌面端与 npm 分发。

## 背景与范围

项目此前只有 Windows NSIS 安装链路（手动构建），Linux 用户无法一条命令装上 CLI。参考 openai/codex 的分发模式（GitHub Releases 按平台发布 `<名>-<rust target>.tar.gz`），补齐 Linux 一键安装。

不在范围：Linux 桌面端（ConPTY 沙箱与 WebView2 依赖 Windows）、npm 全局包分发、Linux 平台能力补齐（凭据存储 `harness-platform::secrets` 与沙箱 shell `harness-platform::shell` 在非 Windows 平台均返回 `UNSUPPORTED`：装完后暂无法配置供应商 API Key，shell 类工具调用会报错；两者另行交付）。

## 设计约定

- **安装命令**：正式版 `curl -fsSL https://raw.githubusercontent.com/niushuai1991/rust-harness/main/scripts/install.sh | sh`（取 GitHub 最新 Release）；预览版 `… | HARNESS_VERSION=preview sh`（取 preview 预发布通道）。
- **支持平台**：Linux x86_64 与 aarch64，musl 静态链接（`x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`），无 glibc 版本依赖。macOS 显式提示暂不支持；其他架构与操作系统明确报错退出。
- **发布资产**（GitHub Release 附件，tag `v*` 命名）：
  - `harness-x86_64-unknown-linux-musl.tar.gz` / `harness-aarch64-unknown-linux-musl.tar.gz`，包内为单一可执行文件 `harness`；
  - `harness-linux-sha256sums.txt`，覆盖全部 tar.gz 的标准 `<hash>  <文件名>` 清单，安装前强制校验。
- **发布工作流**（`.github/workflows/release-linux.yml`）：push tag `v*` 与手动触发；matrix 两 job 分别在 ubuntu-latest 与 ubuntu-24.04-arm 上 `cargo build --release --locked -p harness-cli --target <target>`（musl-tools 提供链接器，checkout 触发处代码：手动触发默认为 main）；构建 job 只上传 artifact；汇总 job 生成校验清单后用 `gh release upload --clobber` 附到目标 Release——tag 触发为该 tag 对应的 Release（不存在则创建正式发布），手动触发为输入参数 `tag`（缺省 `preview`）。
- **预览通道**：固定 tag `preview` 的预发布 Release，资产随 main 随时滚动更新（手动触发工作流即重新构建并覆盖上传，同名资产 `--clobber` 覆盖）；它不参与 latest 解析，正式安装命令不受影响。为旧版本 tag 补齐资产时，在 Actions 运行选择器把 ref 切到该 tag 并将输入 `tag` 填为其名称（构建该 tag 的代码，不改既有 Release 的预发布标记）。
- **安装脚本契约**（`scripts/install.sh`，POSIX sh）：
  - 环境变量：`HARNESS_VERSION`（指定 tag，缺省经 GitHub API 解析最新 Release）、`HARNESS_INSTALL_DIR`（缺省 `$HOME/.local/bin`）、`HARNESS_RELEASE_URL_BASE`（覆盖下载基址，指向 `<基址>/<版本>/<资产名>` 布局；设置后必须同时给 `HARNESS_VERSION`，用于镜像与离线测试）。
  - 流程：依赖检查（curl/tar/sha256sum）→ 操作系统与架构映射 → 下载 tar.gz 与校验清单 → `sha256sum -c --ignore-missing` 校验失败即中止且不落安装产物 → 解包覆盖安装到目标目录（755）→ 运行 `harness --version` 自检 → 安装目录不在 PATH 时打印提示（不自动改 shell rc）。
- **测试**（`scripts/test-install.sh`）：离线驱动，`HARNESS_RELEASE_URL_BASE=file://` 指向临时构造的伪 release 目录（夹具按 `<基址>/<版本>/<资产名>` 布局生成假 harness 二进制与校验清单），用 PATH 垫假 `uname` 模拟未知架构与 macOS。断言五项：安装成功且可覆盖重装、sha256 篡改中止且不安装、未知架构报错、macOS 提示暂不支持、自定义基址缺版本报错。
- **CI 门禁**：同一工作流内对两个 shell 脚本跑 shellcheck、跑 `scripts/test-install.sh`，均通过才允许发布。

## 验证

- `bash scripts/test-install.sh` 五项断言全过（先红后绿：夹具与脚本同步开发，先确认缺实现失败）。
- shellcheck 对 `scripts/install.sh`、`scripts/test-install.sh` 无告警（CI 执行；本地未安装 shellcheck 时在 PR 中说明）。
- 发布后人工步骤：预览通道在 Actions 手动触发工作流（tag 默认 `preview`）→ 确认 Release 资产齐全（两个 tar.gz + 校验清单）→ Linux 真机 `curl | HARNESS_VERSION=preview sh` 实测；正式版推 `v*` tag 后同样验证。
