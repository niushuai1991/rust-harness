#!/usr/bin/env bash
# scripts/install.sh 的离线测试：构造伪 release 目录（file:// 提供下载源），
# 驱动安装脚本走完下载、校验、安装、自检全流程，不访问网络。
#
# 用法：bash scripts/test-install.sh
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
INSTALL_SH="$SCRIPT_DIR/install.sh"

pass() { printf 'PASS: %s\n' "$1"; }
fail() { printf 'FAIL: %s\n' "$1" >&2; exit 1; }

FIXTURE_VERSION="9.9.9-test"
FIXTURE_TAG="v$FIXTURE_VERSION"

# 构造伪 release 目录：按下载契约 <基址>/<版本>/<资产名> 布局，
# 版本子目录内含目标架构 tar.gz（包内是可执行的假 harness，支持 --version）
# 与 sha256 清单。
make_fixture() {
    local dir="$1"
    local arch
    case "$(uname -m)" in
        x86_64) arch=x86_64-unknown-linux-musl ;;
        aarch64 | arm64) arch=aarch64-unknown-linux-musl ;;
        *) fail "测试机架构 $(uname -m) 不在用例覆盖范围" ;;
    esac
    mkdir -p "$dir/$FIXTURE_TAG/pkg"
    cat >"$dir/$FIXTURE_TAG/pkg/harness" <<EOF
#!/bin/sh
case "\$1" in
    --version) echo "harness $FIXTURE_VERSION (fixture)" ;;
    *) echo "fixture harness" ;;
esac
EOF
    chmod 755 "$dir/$FIXTURE_TAG/pkg/harness"
    tar -czf "$dir/$FIXTURE_TAG/harness-$arch.tar.gz" \
        -C "$dir/$FIXTURE_TAG/pkg" harness
    sha256sum "$dir/$FIXTURE_TAG/harness-$arch.tar.gz" | awk '{print $1 "  " $2}' \
        >"$dir/$FIXTURE_TAG/harness-linux-sha256sums.txt"
}

# 正常安装：下载、sha256 校验、安装、自检全部成功；重复安装可覆盖（幂等）。
test_install_success() {
    local tmp
    tmp=$(mktemp -d)
    make_fixture "$tmp/rel"
    local run
    for run in 1 2; do
        HARNESS_RELEASE_URL_BASE="file://$tmp/rel" \
            HARNESS_VERSION="$FIXTURE_TAG" \
            HARNESS_INSTALL_DIR="$tmp/bin" \
            sh "$INSTALL_SH" >/dev/null 2>"$tmp/stderr.$run" \
            || fail "安装脚本应成功（第 ${run} 次运行，stderr 见 $tmp/stderr.$run）"
    done
    [ -x "$tmp/bin/harness" ] || fail "安装产物缺失或不可执行"
    "$tmp/bin/harness" --version | grep -q "$FIXTURE_VERSION (fixture)" \
        || fail "安装后 --version 输出与 fixture 不符"
    rm -rf "$tmp"
    pass "下载/校验/安装/自检成功，且可覆盖重装"
}

# sha256 清单与实际资产不符：必须中止且不落任何安装产物。
test_corrupt_checksum() {
    local tmp
    tmp=$(mktemp -d)
    make_fixture "$tmp/rel"
    local asset
    asset=$(cd "$tmp/rel/$FIXTURE_TAG" && ls harness-*.tar.gz)
    printf '%s  %s\n' \
        "0000000000000000000000000000000000000000000000000000000000000000" \
        "$asset" >"$tmp/rel/$FIXTURE_TAG/harness-linux-sha256sums.txt"
    if HARNESS_RELEASE_URL_BASE="file://$tmp/rel" \
        HARNESS_VERSION="$FIXTURE_TAG" \
        HARNESS_INSTALL_DIR="$tmp/bin" \
        sh "$INSTALL_SH" >/dev/null 2>&1; then
        fail "sha256 不匹配时脚本应失败"
    fi
    [ ! -e "$tmp/bin/harness" ] || fail "校验失败时不应产生安装产物"
    rm -rf "$tmp"
    pass "sha256 不匹配时中止且不安装"
}

# 在 PATH 前置假 uname，模拟脚本无法识别的架构，应明确报错退出。
test_unknown_arch() {
    local tmp
    tmp=$(mktemp -d)
    mkdir -p "$tmp/fakebin" "$tmp/rel"
    make_fixture "$tmp/rel"
    cat >"$tmp/fakebin/uname" <<'EOF'
#!/bin/sh
case "$1" in
    -s) echo Linux ;;
    -m) echo sparc64 ;;
    *) exec /bin/uname "$@" ;;
esac
EOF
    chmod 755 "$tmp/fakebin/uname"
    if PATH="$tmp/fakebin:$PATH" \
        HARNESS_RELEASE_URL_BASE="file://$tmp/rel" \
        HARNESS_VERSION="$FIXTURE_TAG" \
        HARNESS_INSTALL_DIR="$tmp/bin" \
        sh "$INSTALL_SH" >/dev/null 2>&1; then
        fail "未知架构时应失败"
    fi
    rm -rf "$tmp"
    pass "未知架构明确报错退出"
}

# 模拟 macOS：当前仅支持 Linux，应报"暂不支持"。
test_darwin_rejected() {
    local tmp
    tmp=$(mktemp -d)
    mkdir -p "$tmp/fakebin" "$tmp/rel"
    make_fixture "$tmp/rel"
    cat >"$tmp/fakebin/uname" <<'EOF'
#!/bin/sh
case "$1" in
    -s) echo Darwin ;;
    -m) echo arm64 ;;
    *) exec /bin/uname "$@" ;;
esac
EOF
    chmod 755 "$tmp/fakebin/uname"
    local output
    if output=$(PATH="$tmp/fakebin:$PATH" \
        HARNESS_RELEASE_URL_BASE="file://$tmp/rel" \
        HARNESS_VERSION="$FIXTURE_TAG" \
        HARNESS_INSTALL_DIR="$tmp/bin" \
        sh "$INSTALL_SH" 2>&1); then
        fail "macOS 上应失败"
    fi
    printf '%s\n' "$output" | grep -q "暂不支持" || fail "macOS 提示语应包含『暂不支持』"
    rm -rf "$tmp"
    pass "macOS 明确提示暂不支持"
}

# 覆盖下载基址但未指定版本：无法解析 latest，应报错而不是静默用错地址。
test_custom_base_requires_version() {
    local tmp
    tmp=$(mktemp -d)
    make_fixture "$tmp/rel"
    if HARNESS_RELEASE_URL_BASE="file://$tmp/rel" \
        HARNESS_INSTALL_DIR="$tmp/bin" \
        sh "$INSTALL_SH" >/dev/null 2>&1; then
        fail "自定义下载基址缺少 HARNESS_VERSION 时应失败"
    fi
    rm -rf "$tmp"
    pass "自定义下载基址必须显式指定版本"
}

main() {
    [ -f "$INSTALL_SH" ] || fail "缺少 $INSTALL_SH（测试目标不存在）"
    test_install_success
    test_corrupt_checksum
    test_unknown_arch
    test_darwin_rejected
    test_custom_base_requires_version
    printf '全部 %s 项测试通过\n' 5
}

main "$@"
