use std::path::Path;
use std::process::Command;

fn main() {
    bundle_dist();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu")
    {
        // MinGW 下 bin 与测试二进制的 manifest 统一由下方 windres 对象提供，
        // 让 tauri-build 跳过自带的 app manifest（图标与版本信息仍会编译进
        // 资源文件），避免 bin 的 .rsrc 里出现两份 manifest 触发 ld 合并警告。
        tauri_build::try_build(
            tauri_build::Attributes::new()
                .windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest()),
        )
        .expect("failed to run tauri-build");
    } else {
        tauri_build::build();
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:16777216");
        // Integration tests link rfd's TaskDialogIndirect too; unlike the app bin they
        // do not receive Tauri's embedded Common Controls v6 resource automatically.
        println!("cargo:rustc-link-arg-tests=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-tests=/MANIFESTINPUT:{}\\windows-app.manifest",
            std::env::var("CARGO_MANIFEST_DIR").unwrap()
        );
        return;
    }
    // MinGW 的 ld 会把 MSVC 风格参数当作文件名（cannot find /STACK:16777216），
    // 因此按 ld 语法透传，并用 windres 内嵌 manifest。
    println!("cargo:rustc-link-arg-bins=-Wl,--stack,16777216");
    match compile_test_manifest_object() {
        Some(object) => {
            // rustc-link-arg-tests 只作用于 tests/ 目录的集成测试目标，cargo test
            // --lib 的测试二进制拿不到该参数，会因 comctl32 v5 缺少
            // TaskDialogIndirect 导出而无法启动（STATUS_ENTRYPOINT_NOT_FOUND）。
            // 因此改用作用于全部链接单元的 rustc-link-arg，bin 与测试二进制共用
            // 这一份 manifest；tauri-build 已通过 new_without_app_manifest 跳过
            // 自带 manifest，bin 的 .rsrc 里不会出现重复。
            println!("cargo:rustc-link-arg={}", object.display())
        }
        None => println!(
            "cargo:warning=failed to embed a Common Controls v6 manifest into test binaries via windres"
        ),
    }
}

// 把仓库根 dist/ 打包成 tar.gz 写入 OUT_DIR，供桌面桥接在握手后推送给中转
// 服务缓存（手机页面托管，见 remote-mobile-control spec）。
// dist 缺失（未跑 npm run build 的纯 cargo 构建）时输出空归档，运行时跳过推送。
fn bundle_dist() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../dist");
    let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let dist = manifest.join("..").join("dist");
    let target =
        std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("dist-bundle.tar.gz");
    if !dist.join("index.html").is_file() {
        std::fs::write(&target, b"").expect("write empty dist bundle");
        return;
    }
    let file = std::fs::File::create(&target).expect("create dist bundle");
    let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    add_tree(&mut builder, &dist, "");
    builder
        .into_inner()
        .expect("finish dist bundle tar")
        .finish()
        .expect("finish dist bundle gzip");
}

/// 递归打包目录；归档内路径以 `/` 分隔、相对根目录，mtime 固定为 0
/// 保证同内容构建产出相同哈希（中转据此跳过重复推送）。
fn add_tree(
    builder: &mut tar::Builder<flate2::write::GzEncoder<std::fs::File>>,
    dir: &Path,
    prefix: &str,
) {
    for entry in std::fs::read_dir(dir).expect("read dist dir") {
        let entry = entry.expect("read dist entry");
        let path = entry.path();
        let name = if prefix.is_empty() {
            entry.file_name().to_string_lossy().replace('\\', "/")
        } else {
            format!(
                "{prefix}/{}",
                entry.file_name().to_string_lossy().replace('\\', "/")
            )
        };
        if path.is_dir() {
            add_tree(builder, &path, &name);
        } else {
            let metadata = entry.metadata().expect("read dist file metadata");
            let mut header = tar::Header::new_gnu();
            header.set_size(metadata.len());
            header.set_mode(0o644);
            header.set_mtime(0);
            header.set_cksum();
            builder
                .append_data(
                    &mut header,
                    &name,
                    std::fs::File::open(&path).expect("open dist file"),
                )
                .expect("append dist file");
        }
    }
}

// 用 windres 把 windows-app.manifest 编译成 COFF 对象，供 bin 与测试二进制
// 内嵌：激活 Common Controls v6，让 rfd 的 TaskDialogIndirect 正常工作
// （MinGW 下等价于 MSVC 的 /MANIFEST:EMBED）。
fn compile_test_manifest_object() -> Option<std::path::PathBuf> {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").ok()? + "\\windows-app.manifest";
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").ok()?);
    let resource = out_dir.join("test_manifest.rc");
    let object = out_dir.join("test_manifest.o");
    // rc 字符串沿用 C 转义规则，路径统一改用正斜杠，避开反斜杠转义问题。
    let quoted = manifest.replace('\\', "/");
    std::fs::write(&resource, format!("1 24 \"{quoted}\"\n")).ok()?;
    let windres = ["x86_64-w64-mingw32-windres", "windres"]
        .into_iter()
        .find(|name| which(name))?;
    let status = Command::new(windres)
        .arg("-O")
        .arg("coff")
        .arg(&resource)
        .arg("-o")
        .arg(&object)
        .status()
        .ok()?;
    (status.success() && object.is_file()).then_some(object)
}

fn which(name: &str) -> bool {
    let exe = format!("{name}.exe");
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(&exe).is_file()))
        .unwrap_or(false)
}
