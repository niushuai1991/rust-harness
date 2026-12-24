//! 目录打包为 tar.gz 归档的构建期工具：桌面壳与 CLI 服务共用同一实现。
//!
//! 归档内路径以 `/` 分隔、相对根目录，条目 mtime 固定为 0、权限 0o644，
//! 保证同内容构建产出字节相同的归档（中转据此跳过重复推送）。
use std::path::{Path, PathBuf};

/// 把 `dir` 递归打包为 tar.gz 写入 `out_path`；返回是否打包了实际内容。
///
/// 目录不存在或缺少 `index.html` 时写出一个空文件并返回 `false`——
/// 调用方以「空归档 = 无前端产物」约定跳过内嵌与推送。
/// 条目按归档路径字典序排序，保证同内容目录产出字节相同的归档
/// （中转按 SHA-256 跳过重复解包）；归档在内存中组装并跳过 `out_path` 自身。
pub fn bundle_dir(dir: &Path, out_path: &Path) -> std::io::Result<bool> {
    if !dir.join("index.html").is_file() {
        std::fs::write(out_path, b"")?;
        return Ok(false);
    }
    let excluded = out_path.canonicalize().ok();
    let mut entries = Vec::new();
    collect_entries(dir, "", excluded.as_deref(), &mut entries)?;
    // 与桌面壳 pack_dist_archive 相同的排序与头字段约定（同内容 → 同字节）。
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut bytes = Vec::new();
    {
        let encoder = flate2::write::GzEncoder::new(&mut bytes, flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        for (name, path) in &entries {
            let metadata = std::fs::metadata(path)?;
            let mut header = tar::Header::new_gnu();
            header.set_size(metadata.len());
            header.set_mode(0o644);
            header.set_mtime(0);
            header.set_cksum();
            builder.append_data(&mut header, name, std::fs::File::open(path)?)?;
        }
        builder.into_inner()?.finish()?;
    }
    std::fs::write(out_path, &bytes)?;
    Ok(true)
}

/// 递归收集（归档路径, 源文件路径）：归档路径以 `/` 分隔、相对根目录；
/// 跳过调用方要求排除的文件（`out_path` 自身的 canonicalize 路径）。
fn collect_entries(
    dir: &Path,
    prefix: &str,
    excluded: Option<&Path>,
    out: &mut Vec<(String, PathBuf)>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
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
            collect_entries(&path, &name, excluded, out)?;
        } else {
            let is_output = excluded.is_some_and(|skip| {
                path.canonicalize()
                    .map(|canonical| canonical == skip)
                    .unwrap_or(false)
            });
            if !is_output {
                out.push((name, path));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::GzDecoder;
    use std::fs;
    use tar::Archive;

    fn write_sample(root: &Path) {
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::write(root.join("index.html"), b"<html>ok</html>").unwrap();
        fs::write(root.join("assets").join("app.js"), b"console.log(1)").unwrap();
    }

    fn entry_names(bytes: &[u8]) -> Vec<(String, u64)> {
        let mut archive = Archive::new(GzDecoder::new(bytes));
        archive
            .entries()
            .expect("read archive")
            .map(|entry| {
                let entry = entry.expect("archive entry");
                (
                    entry
                        .path()
                        .expect("entry path")
                        .to_string_lossy()
                        .replace('\\', "/"),
                    entry.header().mtime().expect("entry mtime"),
                )
            })
            .collect()
    }

    #[test]
    fn bundles_directory_recursively_with_stable_mtime() {
        let temp = tempfile::tempdir().unwrap();
        write_sample(temp.path());
        let out = temp.path().join("bundle.tar.gz");
        assert!(bundle_dir(temp.path(), &out).unwrap());
        let bytes = fs::read(&out).unwrap();
        assert_eq!(&bytes[..2], &[0x1f, 0x8b], "归档应为 gzip 格式");
        let entries = entry_names(&bytes);
        assert_eq!(entries.len(), 2, "应包含两个文件：{entries:?}");
        assert!(entries.iter().any(|(name, _)| name == "index.html"));
        assert!(entries.iter().any(|(name, _)| name == "assets/app.js"));
        assert!(
            entries.iter().all(|(_, mtime)| *mtime == 0),
            "条目 mtime 应固定为 0：{entries:?}"
        );
    }

    #[test]
    fn output_file_inside_source_root_is_not_bundled_into_itself() {
        let temp = tempfile::tempdir().unwrap();
        write_sample(temp.path());
        let out = temp.path().join("bundle.tar.gz");
        assert!(bundle_dir(temp.path(), &out).unwrap());
        let entries = entry_names(&fs::read(&out).unwrap());
        assert_eq!(entries.len(), 2, "归档不应包含输出文件自身：{entries:?}");
        // 再次打包（输出文件已存在）仍应产出可解析的有效归档。
        assert!(bundle_dir(temp.path(), &out).unwrap());
        assert_eq!(entry_names(&fs::read(&out).unwrap()).len(), 2);
    }

    #[test]
    fn identical_content_produces_identical_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let out_dir = tempfile::tempdir().unwrap();
        write_sample(temp.path());
        let first = out_dir.path().join("first.tar.gz");
        let second = out_dir.path().join("second.tar.gz");
        bundle_dir(temp.path(), &first).unwrap();
        // 两次打包之间改动文件 mtime，不影响归档字节（mtime 固定为 0）。
        let later = temp.path().join("index.html");
        let file = fs::OpenOptions::new().append(true).open(&later).unwrap();
        file.set_modified(std::time::SystemTime::now()).unwrap();
        drop(file);
        fs::write(&later, b"<html>ok</html>").unwrap();
        bundle_dir(temp.path(), &second).unwrap();
        assert_eq!(
            fs::read(&first).unwrap(),
            fs::read(&second).unwrap(),
            "同内容应产出字节相同的归档"
        );
    }

    #[test]
    fn missing_index_html_writes_empty_archive() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("assets")).unwrap();
        let out = temp.path().join("bundle.tar.gz");
        assert!(!bundle_dir(temp.path(), &out).unwrap());
        assert!(fs::read(&out).unwrap().is_empty());
    }

    #[test]
    fn missing_directory_writes_empty_archive() {
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("bundle.tar.gz");
        assert!(!bundle_dir(&temp.path().join("absent"), &out).unwrap());
        assert!(fs::read(&out).unwrap().is_empty());
    }

    #[test]
    fn archive_entries_are_sorted_by_full_path() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("b")).unwrap();
        fs::write(temp.path().join("index.html"), b"ok").unwrap();
        fs::write(temp.path().join("z.js"), b"z").unwrap();
        fs::write(temp.path().join("b.js"), b"b").unwrap();
        fs::write(temp.path().join("b").join("a.js"), b"a").unwrap();
        let out = temp.path().join("bundle.tar.gz");
        bundle_dir(temp.path(), &out).unwrap();
        let names: Vec<String> = entry_names(&fs::read(&out).unwrap())
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        // 完整路径字典序（与桌面壳 pack_dist_archive 一致）：b.js 排在 b/ 前。
        assert_eq!(
            names,
            vec!["b.js", "b/a.js", "index.html", "z.js"],
            "归档条目应按完整路径字典序排序：{names:?}"
        );
    }

    #[test]
    fn unicode_file_names_round_trip_with_forward_slashes() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("子目录")).unwrap();
        fs::write(temp.path().join("index.html"), b"ok").unwrap();
        fs::write(temp.path().join("子目录").join("文件.txt"), "内容").unwrap();
        let out = temp.path().join("bundle.tar.gz");
        assert!(bundle_dir(temp.path(), &out).unwrap());
        let names: Vec<String> = entry_names(&fs::read(&out).unwrap())
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert!(
            names.iter().any(|name| name == "子目录/文件.txt"),
            "归档路径应使用 / 分隔且保留 Unicode 名：{names:?}"
        );
    }
}
