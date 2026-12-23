//! 桌面推送的前端产物归档：base64 → gzip → tar 解包为文件映射。
//!
//! 归档由桌面端构建期打包（`src-tauri/build.rs`），条目为相对路径；
//! 解包拒绝绝对路径、`..` 组件与非常规条目，防止单一房间把越界内容写进缓存。

use std::collections::HashMap;
use std::io::Read as _;

/// 房间内的前端产物缓存：按请求路径查找文件。
#[derive(Debug, Clone)]
pub struct DistCache {
    /// 桌面端版本号（打包时的 exe 版本）。
    pub version: String,
    /// 归档 SHA-256（hex）；哈希一致的重复推送直接跳过解压。
    pub hash: String,
    /// 相对路径 → 文件内容；路径以 `/` 分隔，不含 `./` 前缀。
    pub files: HashMap<String, Vec<u8>>,
}

/// 单文件解包上限。
const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
/// 单房间解包总量上限（防压缩炸弹；正常 dist 解包后约 4.5 MB）。
const MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;

/// 解包 base64 编码的 tar.gz 归档；编码、解压、路径或首页缺失一律返回错误文本。
pub fn unpack(version: &str, hash: &str, data: &str) -> Result<DistCache, String> {
    use base64::Engine as _;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .map_err(|err| format!("归档 base64 解码失败：{err}"))?;
    let gzip = flate2::read::GzDecoder::new(&raw[..]);
    let mut archive = tar::Archive::new(gzip);
    let mut files = HashMap::new();
    let mut total = 0usize;
    for entry in archive
        .entries()
        .map_err(|err| format!("归档读取失败：{err}"))?
    {
        let mut entry = entry.map_err(|err| format!("归档条目读取失败：{err}"))?;
        let entry_type = entry.header().entry_type();
        if entry_type.is_dir() {
            continue;
        }
        if entry_type != tar::EntryType::Regular {
            return Err(format!("归档含非常规条目：{entry_type:?}"));
        }
        let name = normalize_entry(&entry)?;
        let size = entry.size() as usize;
        if size > MAX_FILE_BYTES {
            return Err(format!("条目 {name} 超过单文件上限"));
        }
        total += size;
        if total > MAX_TOTAL_BYTES {
            return Err("归档解包总量超过上限".into());
        }
        let mut content = Vec::with_capacity(size);
        entry
            .read_to_end(&mut content)
            .map_err(|err| format!("条目 {name} 读取失败：{err}"))?;
        files.insert(name, content);
    }
    if !files.contains_key("index.html") {
        return Err("归档缺少 index.html".into());
    }
    Ok(DistCache {
        version: version.to_string(),
        hash: hash.to_string(),
        files,
    })
}

/// 归档条目路径归一化：统一 `/` 分隔、剥离 `./` 前缀；拒绝绝对路径与 `..` 组件。
fn normalize_entry<R: std::io::Read>(entry: &tar::Entry<'_, R>) -> Result<String, String> {
    let path = entry
        .path()
        .map_err(|err| format!("条目路径读取失败：{err}"))?;
    let mut text = path.to_string_lossy().replace('\\', "/");
    while let Some(stripped) = text.strip_prefix("./") {
        text = stripped.to_string();
    }
    if text.is_empty() || text.starts_with('/') || text.split('/').any(|segment| segment == "..") {
        return Err(format!("归档含非法路径：{text}"));
    }
    Ok(text)
}

/// 构造 base64 编码的测试归档：`名称 → 内容` 键值对；symlink 条目为 `(链接名, 目标)`。
#[cfg(test)]
pub(crate) fn build_archive(entries: &[(&str, &[u8])], symlinks: &[(&str, &str)]) -> String {
    use base64::Engine as _;
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    for (name, content) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, name, *content)
            .expect("append archive entry");
    }
    for (link, target) in symlinks {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_mode(0o777);
        header.set_size(0);
        header.set_cksum();
        builder
            .append_link(&mut header, link, target)
            .expect("append archive symlink");
    }
    let encoder = builder.into_inner().expect("finish tar");
    let gzip = encoder.finish().expect("finish gzip");
    base64::engine::general_purpose::STANDARD.encode(gzip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    fn unpack_archive(entries: &[(&str, &[u8])]) -> Result<DistCache, String> {
        let data = build_archive(entries, &[]);
        unpack("0.5.0", "hash-1", &data)
    }

    #[test]
    fn unpacks_entries_into_file_map() {
        let cache = unpack_archive(&[
            ("index.html", b"<html>ok</html>".as_slice()),
            ("assets/app.js", b"console.log(1)".as_slice()),
        ])
        .expect("unpack succeeds");
        assert_eq!(cache.version, "0.5.0");
        assert_eq!(cache.hash, "hash-1");
        assert_eq!(cache.files.len(), 2);
        assert_eq!(
            cache.files.get("index.html").unwrap(),
            b"<html>ok</html>".as_slice()
        );
        assert_eq!(
            cache.files.get("assets/app.js").unwrap(),
            b"console.log(1)".as_slice()
        );
    }

    #[test]
    fn strips_dot_slash_prefix_from_entry_names() {
        let cache = unpack_archive(&[("./index.html", b"<html>ok</html>".as_slice())])
            .expect("unpack succeeds");
        assert!(
            cache.files.contains_key("index.html"),
            "{:?}",
            cache.files.keys()
        );
    }

    #[test]
    fn rejects_path_traversal_entries() {
        let data = encode_raw_archive(&[("../evil.txt", b"x".as_slice())]);
        let err = unpack("0.5.0", "hash-1", &data).expect_err("traversal");
        assert!(err.contains("非法路径"), "{err}");
    }

    #[test]
    fn rejects_absolute_path_entries() {
        let data = encode_raw_archive(&[("/etc/passwd", b"x".as_slice())]);
        let err = unpack("0.5.0", "hash-1", &data).expect_err("absolute");
        assert!(err.contains("非法路径"), "{err}");
    }

    /// 手写 UStar tar 条目（绕过 tar crate 构造期的路径校验），打包为 base64(tar.gz)。
    fn encode_raw_archive(entries: &[(&str, &[u8])]) -> String {
        use base64::Engine as _;
        use std::io::Write as _;
        let mut raw = Vec::new();
        for (name, content) in entries {
            let mut block = vec![0u8; 512];
            let name_bytes = name.as_bytes();
            block[..name_bytes.len()].copy_from_slice(name_bytes);
            block[100..108].copy_from_slice(b"0000644\0");
            block[108..116].copy_from_slice(b"0000000\0");
            block[116..124].copy_from_slice(b"0000000\0");
            let size_field = format!("{:011o}\0", content.len());
            block[124..124 + size_field.len()].copy_from_slice(size_field.as_bytes());
            block[136..148].copy_from_slice(b"00000000000\0");
            block[156] = b'0';
            block[257..263].copy_from_slice(b"ustar\0");
            block[263..265].copy_from_slice(b"00");
            let checksum: u32 = block
                .iter()
                .enumerate()
                .filter(|(i, _)| !(148..156).contains(i))
                .map(|(_, byte)| u32::from(*byte))
                .sum::<u32>()
                + 8 * 32; // checksum 字段按空格参与求和
            let checksum_field = format!("{checksum:06o}\0 ");
            block[148..156].copy_from_slice(checksum_field.as_bytes());
            raw.extend_from_slice(&block);
            raw.extend_from_slice(content);
            while raw.len() % 512 != 0 {
                raw.push(0);
            }
        }
        raw.extend_from_slice(&[0u8; 1024]);
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gzip.write_all(&raw).unwrap();
        base64::engine::general_purpose::STANDARD.encode(gzip.finish().unwrap())
    }

    #[test]
    fn rejects_symlink_entries() {
        let data = build_archive(
            &[("index.html", b"<html>ok</html>".as_slice())],
            &[("link.txt", "target.txt")],
        );
        let err = unpack("0.5.0", "hash-1", &data).expect_err("symlink");
        assert!(err.contains("非常规条目"), "{err}");
    }

    #[test]
    fn rejects_archive_without_index() {
        let err = unpack_archive(&[("assets/app.js", b"x".as_slice())]).expect_err("no index");
        assert!(err.contains("index.html"), "{err}");
    }

    #[test]
    fn rejects_bad_base64_and_bad_gzip() {
        assert!(unpack("0.5.0", "h", "!!!not-base64!!!").is_err());
        let bogus = base64::engine::general_purpose::STANDARD.encode(b"not a gzip stream");
        assert!(unpack("0.5.0", "h", &bogus).is_err());
    }
}
