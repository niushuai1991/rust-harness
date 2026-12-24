//! CLI 构建脚本：编译期把仓库根 `dist/` 打包成 tar.gz 写入 OUT_DIR。
//!
//! 服务模式（`harness serve`）经 `include_bytes!` 内嵌该归档，桥接连上中转
//! 后按需推送给房间缓存托管手机页面（见 docs/specs/cli-service-mode.md）。
//! dist 缺失（未跑 `npm run build` 的纯 cargo 构建）时输出空归档，运行时
//! 跳过推送，由中转的磁盘目录/内嵌产物兜底。
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../dist");
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let dist = manifest.join("..").join("..").join("dist");
    let target = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("dist-bundle.tar.gz");
    harness_dist_pack::bundle_dir(&dist, &target).expect("write dist bundle into OUT_DIR");
}
