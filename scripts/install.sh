#!/bin/sh
# harness CLI 一键安装脚本（Linux）。
#
# 用法：
#   curl -fsSL https://raw.githubusercontent.com/niushuai1991/rust-harness/main/scripts/install.sh | sh
#
# 环境变量：
#   HARNESS_VERSION          指定版本（tag 名，如 v0.1.2）；缺省取 GitHub 最新 Release
#   HARNESS_INSTALL_DIR      安装目录，缺省 $HOME/.local/bin
#   HARNESS_RELEASE_URL_BASE 覆盖下载基址（指向 <基址>/<版本>/<资产名> 布局，
#                            可用于镜像与离线测试；此时必须显式指定 HARNESS_VERSION）
#
# 资产：GitHub Release 上按平台分发 harness-<rust target>.tar.gz 与
#       harness-linux-sha256sums.txt 校验清单，安装前强制校验。
set -eu

REPO="niushuai1991/rust-harness"
DEFAULT_URL_BASE="https://github.com/$REPO/releases/download"
SUMS_FILE="harness-linux-sha256sums.txt"

die() {
    printf 'harness 安装失败: %s\n' "$1" >&2
    exit 1
}

for tool in curl tar sha256sum; do
    command -v "$tool" >/dev/null 2>&1 || die "缺少依赖命令 $tool"
done

case "$(uname -s)" in
    Linux) ;;
    Darwin) die "暂不支持 macOS，当前仅提供 Linux 构建" ;;
    *) die "不支持的操作系统: $(uname -s)，当前仅提供 Linux 构建" ;;
esac

case "$(uname -m)" in
    x86_64) target=x86_64-unknown-linux-musl ;;
    aarch64 | arm64) target=aarch64-unknown-linux-musl ;;
    *) die "不支持的架构: $(uname -m)，当前支持 x86_64 与 aarch64" ;;
esac

url_base="${HARNESS_RELEASE_URL_BASE:-$DEFAULT_URL_BASE}"
if [ -n "${HARNESS_VERSION:-}" ]; then
    version=$HARNESS_VERSION
elif [ "$url_base" = "$DEFAULT_URL_BASE" ]; then
    # 默认源走 GitHub API 解析最新 Release 的 tag
    version=$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" |
        sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p') ||
        die "无法获取最新版本号，可改用 HARNESS_VERSION 指定"
    [ -n "$version" ] || die "无法解析最新版本号，可改用 HARNESS_VERSION 指定"
else
    die "使用 HARNESS_RELEASE_URL_BASE 时必须同时指定 HARNESS_VERSION"
fi

asset="harness-$target.tar.gz"
base_url="$url_base/$version"

work_dir=$(mktemp -d)
trap 'rm -rf "$work_dir"' EXIT INT TERM

printf '下载 %s ...\n' "$base_url/$asset"
curl -fsSL "$base_url/$asset" -o "$work_dir/$asset" ||
    die "下载失败: $base_url/$asset"
curl -fsSL "$base_url/$SUMS_FILE" -o "$work_dir/$SUMS_FILE" ||
    die "下载校验清单失败: $base_url/$SUMS_FILE"

printf '校验 sha256 ...\n'
(cd "$work_dir" && sha256sum -c --ignore-missing "$SUMS_FILE") ||
    die "sha256 校验未通过，已中止安装"

tar -xzf "$work_dir/$asset" -C "$work_dir" ||
    die "解包失败"
[ -f "$work_dir/harness" ] || die "压缩包内缺少 harness 可执行文件"

install_dir="${HARNESS_INSTALL_DIR:-$HOME/.local/bin}"
mkdir -p "$install_dir"
cp -f "$work_dir/harness" "$install_dir/harness"
chmod 755 "$install_dir/harness"

printf '已安装到 %s\n' "$install_dir/harness"
"$install_dir/harness" --version || die "安装自检失败"

case ":$PATH:" in
    *":$install_dir:"*) ;;
    *)
        printf '提示: %s 不在 PATH 中，请将其加入 PATH，例如:\n' "$install_dir" >&2
        printf '  export PATH="%s:$PATH"\n' "$install_dir" >&2
        ;;
esac

printf '安装完成。\n'
