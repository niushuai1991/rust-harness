use crate::{io, text};
use harness_contracts::{AppError, AppResult};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

/// 用户主目录下的数据目录名。
pub const DATA_DIR_NAME: &str = ".RustHarness";

/// 用户主目录：`USERPROFILE` → `HOME` → 平台默认。
pub fn home_dir() -> Option<PathBuf> {
    ["USERPROFILE", "HOME"]
        .into_iter()
        .find_map(|key| {
            std::env::var_os(key)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .or_else(dirs::home_dir)
}

/// 默认数据目录 `<home>/.RustHarness`。
pub fn default_data_dir() -> AppResult<PathBuf> {
    home_dir()
        .map(|home| home.join(DATA_DIR_NAME))
        .ok_or_else(|| AppError::new("DATA_DIR", "无法定位用户主目录"))
}

/// 数据目录解析：显式参数 > `RUST_HARNESS_DATA_DIR` > 默认主目录点目录。
pub fn resolve_data_dir(explicit: Option<PathBuf>) -> AppResult<PathBuf> {
    resolve_data_dir_from(
        home_dir(),
        explicit,
        std::env::var_os("RUST_HARNESS_DATA_DIR"),
    )
}

fn resolve_data_dir_from(
    home: Option<PathBuf>,
    explicit: Option<PathBuf>,
    env: Option<std::ffi::OsString>,
) -> AppResult<PathBuf> {
    if let Some(path) = explicit {
        return Ok(path);
    }
    if let Some(path) = env {
        return Ok(PathBuf::from(path));
    }
    home.map(|home| home.join(DATA_DIR_NAME))
        .ok_or_else(|| AppError::new("DATA_DIR", "无法定位用户主目录"))
}

pub(crate) fn validate(relative: &str) -> AppResult<()> {
    if relative.is_empty()
        || relative.starts_with(['/', '\\'])
        || relative.contains([':', '\0', '*', '?', '"', '<', '>', '|'])
        || relative.chars().any(|c| c.is_control())
    {
        return Err(AppError::new(
            "INVALID_PATH",
            "Only relative paths without streams are allowed",
        ));
    }
    for part in relative.split(['/', '\\']) {
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.ends_with(['.', ' '])
            || part.eq_ignore_ascii_case(".git")
            || ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "CLOCK$"].contains(&stem.as_str())
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit())
        {
            return Err(AppError::new("INVALID_PATH", relative));
        }
    }
    Ok(())
}
pub(crate) fn check(path: &Path) -> AppResult<()> {
    let meta = fs::symlink_metadata(path).map_err(io)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(AppError::new("UNSAFE_LINK", path.display().to_string()));
        }
    }
    if meta.file_type().is_symlink() {
        return Err(AppError::new("UNSAFE_LINK", path.display().to_string()));
    }
    if !meta.is_dir() && !meta.is_file() {
        return Err(AppError::new("UNSAFE_FILE", path.display().to_string()));
    }
    if meta.is_file() {
        let _ = open_read(path)?;
    }
    Ok(())
}
pub(crate) fn open_read(path: &Path) -> AppResult<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1).custom_flags(0x00200000);
    }
    let file = options.open(path).map_err(io)?;
    #[cfg(windows)]
    unsafe {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let mut info = std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>();
        if GetFileInformationByHandle(file.as_raw_handle(), &mut info) == 0 {
            return Err(io(std::io::Error::last_os_error()));
        }
        if info.dwFileAttributes & 0x400 != 0 || info.nNumberOfLinks > 1 {
            return Err(AppError::new("UNSAFE_LINK", path.display().to_string()));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if file.metadata().map_err(io)?.nlink() > 1 {
            return Err(AppError::new("UNSAFE_LINK", path.display().to_string()));
        }
    }
    Ok(file)
}
/// Holds ancestor directories without FILE_SHARE_DELETE on Windows.
pub(crate) struct PathGuard {
    pub path: PathBuf,
    _dirs: Vec<File>,
}
pub(crate) fn guarded(root: &Path, relative: &str, must_exist: bool) -> AppResult<PathGuard> {
    validate(relative)?;
    check(root)?;
    let root = dunce::canonicalize(root).map_err(io)?;
    check(&root)?;
    let mut path = root.clone();
    #[cfg(windows)]
    let mut dirs = Vec::new();
    #[cfg(not(windows))]
    let dirs = Vec::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        dirs.push(
            OpenOptions::new()
                .read(true)
                .share_mode(3)
                .custom_flags(0x02200000)
                .open(&root)
                .map_err(io)?,
        );
        check(&root)?;
    }
    for part in relative.split(['/', '\\']) {
        path.push(part);
        match fs::symlink_metadata(&path) {
            #[cfg_attr(not(windows), allow(unused_variables))]
            Ok(meta) => {
                check(&path)?;
                #[cfg(windows)]
                if meta.is_dir() {
                    use std::os::windows::fs::OpenOptionsExt;
                    dirs.push(
                        OpenOptions::new()
                            .read(true)
                            .share_mode(3)
                            .custom_flags(0x02200000)
                            .open(&path)
                            .map_err(io)?,
                    );
                    check(&path)?;
                }
                let real = dunce::canonicalize(&path).map_err(io)?;
                if !real.starts_with(&root) {
                    return Err(AppError::new("INVALID_PATH", "Path escapes root"));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !must_exist => {}
            Err(e) => return Err(io(e)),
        }
    }
    Ok(PathGuard { path, _dirs: dirs })
}
pub fn resolve_path(root: &Path, relative: &str, must_exist: bool) -> AppResult<PathBuf> {
    Ok(guarded(root, relative, must_exist)?.path)
}
/// 读取文本文件，返回去掉 UTF-8 BOM 后的内容与「原文件是否带 BOM」标记。
/// 非 UTF-8 编码的文件以 INVALID_ENCODING 明确报错，不做有损转码。
pub fn read_file_with_bom(root: &Path, relative: &str) -> AppResult<(String, bool)> {
    let guard = guarded(root, relative, true)?;
    let mut data = Vec::new();
    open_read(&guard.path)?.read_to_end(&mut data).map_err(io)?;
    let bom = text::has_utf8_bom(&data);
    let raw = String::from_utf8(data).map_err(|_| {
        AppError::new(
            "INVALID_ENCODING",
            format!("文件不是有效的 UTF-8 编码：{relative}"),
        )
    })?;
    Ok((text::strip_utf8_bom(&raw).to_owned(), bom))
}

pub fn read_file(root: &Path, relative: &str) -> AppResult<String> {
    Ok(read_file_with_bom(root, relative)?.0)
}
/// Bounded human preview using the same guarded handle as full replica reads.
pub fn read_file_bounded(root: &Path, relative: &str, max_bytes: usize) -> AppResult<String> {
    let (text, _, _) = read_file_bounded_sized(root, relative, max_bytes)?;
    Ok(text)
}
/// 有界读取并附带文件完整字节数与实际读取字节数（用于截断判定）。
pub fn read_file_bounded_sized(
    root: &Path,
    relative: &str,
    max_bytes: usize,
) -> AppResult<(String, u64, u64)> {
    let guard = guarded(root, relative, true)?;
    let size = fs::metadata(&guard.path).map_err(io)?.len();
    let mut bytes = Vec::new();
    let read = open_read(&guard.path)?
        .take(max_bytes.min(1 << 20) as u64)
        .read_to_end(&mut bytes)
        .map_err(io)? as u64;
    Ok((String::from_utf8_lossy(&bytes).into_owned(), size, read))
}
pub(crate) fn bytes(root: &Path, relative: &str) -> AppResult<Vec<u8>> {
    let guard = guarded(root, relative, true)?;
    let mut data = Vec::new();
    open_read(&guard.path)?.read_to_end(&mut data).map_err(io)?;
    Ok(data)
}
pub(crate) fn replace(root: &Path, relative: &str, data: &[u8]) -> AppResult<()> {
    validate(relative)?;
    let parent_rel = relative.rsplit_once(['/', '\\']).map(|x| x.0);
    if let Some(parent) = parent_rel {
        let mut current = String::new();
        for part in parent.split(['/', '\\']) {
            if !current.is_empty() {
                current.push('/');
            }
            current.push_str(part);
            let guard = guarded(root, &current, false)?;
            if !guard.path.exists() {
                fs::create_dir(&guard.path).map_err(io)?;
            }
        }
    }
    let guard = guarded(root, relative, false)?;
    let parent = guard
        .path
        .parent()
        .ok_or_else(|| AppError::new("INVALID_PATH", relative))?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(io)?;
    temp.write_all(data).map_err(io)?;
    temp.as_file().sync_all().map_err(io)?;
    temp.persist(&guard.path).map_err(io)?;
    Ok(())
}
pub fn write_file(root: &Path, relative: &str, text: &str) -> AppResult<()> {
    replace(root, relative, text.as_bytes())
}

/// 按调用方给出的 BOM 标记写回文本（编辑后的文本行尾已按文件风格处理）。
pub fn write_file_with_bom(root: &Path, relative: &str, text: &str, bom: bool) -> AppResult<()> {
    replace(root, relative, &text::encode_with_bom(text, bom))
}

/// 保留特征判定的文件大小上限：超过该大小不整体读入内存，直接按原样写入。
const PRESERVE_LIMIT_BYTES: u64 = crate::diffview::MAX_DIFF_BYTES as u64;

/// 全量写回已有文件时保留文件原有特征：行尾统一为文件首选行尾，UTF-8 BOM
/// 原样保留。返回实际落盘内容的无 BOM 文本形态，供后续 read-before-edit
/// 校验与差异展示使用。
///
/// 目标不存在、超过 [`PRESERVE_LIMIT_BYTES`] 或不是有效 UTF-8 时无法判定原有
/// 风格，按原样写入（覆盖二进制文件不因无法解码而被拒绝）。
pub fn write_file_preserving(root: &Path, relative: &str, text: &str) -> AppResult<String> {
    if let Some((original, bom)) = read_preservable_text(root, relative)? {
        let final_text = match text::preferred_line_ending(&original) {
            Some(ending) => text::normalize_line_endings(text, ending),
            None => text.to_owned(),
        };
        write_file_with_bom(root, relative, &final_text, bom)?;
        return Ok(final_text);
    }
    write_file(root, relative, text)?;
    Ok(text.to_owned())
}

/// 读取可用于判定行尾与 BOM 的已有文件内容；目标不存在、过大或不是有效
/// UTF-8 时返回 None（调用方按原样写入）。其它读取错误照常上报。
fn read_preservable_text(root: &Path, relative: &str) -> AppResult<Option<(String, bool)>> {
    let existing = resolve_path(root, relative, false)?;
    if !existing.exists() {
        return Ok(None);
    }
    if fs::metadata(&existing).map_err(io)?.len() > PRESERVE_LIMIT_BYTES {
        return Ok(None);
    }
    match read_file_with_bom(root, relative) {
        Ok(found) => Ok(Some(found)),
        Err(error) if error.code == "INVALID_ENCODING" => Ok(None),
        Err(error) => Err(error),
    }
}
pub fn list_files(root: &Path) -> AppResult<Vec<String>> {
    check(root)?;
    let mut out = Vec::new();
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(true)
        .git_exclude(true)
        .git_global(false)
        .require_git(false)
        .follow_links(false)
        .filter_entry(|e| e.file_name() != ".git")
        .build();
    for item in walker {
        let entry = item.map_err(io)?;
        if entry.depth() == 0 {
            continue;
        }
        check(entry.path())?;
        if entry.file_type().is_some_and(|t| t.is_file()) {
            let relative = entry
                .path()
                .strip_prefix(root)
                .map_err(io)?
                .to_str()
                .ok_or_else(|| AppError::new("INVALID_PATH", "Non UTF8 path"))?
                .replace('\\', "/");
            validate(&relative)?;
            out.push(relative);
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_data_dir_wins_over_env_and_home() {
        assert_eq!(
            resolve_data_dir_from(
                Some(PathBuf::from("C:/home")),
                Some(PathBuf::from("C:/cli")),
                Some("C:/env".into()),
            )
            .unwrap(),
            PathBuf::from("C:/cli")
        );
    }

    #[test]
    fn env_data_dir_wins_over_home() {
        assert_eq!(
            resolve_data_dir_from(Some(PathBuf::from("C:/home")), None, Some("C:/env".into()),)
                .unwrap(),
            PathBuf::from("C:/env")
        );
    }

    #[test]
    fn falls_back_to_home_dot_dir() {
        assert_eq!(
            resolve_data_dir_from(Some(PathBuf::from("C:/home")), None, None).unwrap(),
            PathBuf::from("C:/home").join(DATA_DIR_NAME)
        );
    }

    #[test]
    fn missing_home_is_an_error() {
        assert!(resolve_data_dir_from(None, None, None).is_err());
    }

    #[test]
    fn read_file_strips_bom_and_reports_flag() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("bom.txt"), b"\xEF\xBB\xBFhello\r\n").unwrap();
        assert_eq!(read_file(dir.path(), "bom.txt").unwrap(), "hello\r\n");
        let (text, bom) = read_file_with_bom(dir.path(), "bom.txt").unwrap();
        assert_eq!(text, "hello\r\n");
        assert!(bom);
    }

    #[test]
    fn read_file_rejects_non_utf8_with_semantic_error() {
        let dir = tempfile::tempdir().unwrap();
        // GBK 编码的中文文本字节序列。
        let gbk: &[u8] = &[0xD6, 0xD0, 0xCE, 0xC4];
        std::fs::write(dir.path().join("gbk.txt"), gbk).unwrap();
        let err = read_file(dir.path(), "gbk.txt").unwrap_err();
        assert_eq!(err.code, "INVALID_ENCODING");
        assert!(err.message.contains("UTF-8"));
    }

    #[test]
    fn write_file_with_bom_encodes_prefix() {
        let dir = tempfile::tempdir().unwrap();
        write_file_with_bom(dir.path(), "b.txt", "abc", true).unwrap();
        let bytes = std::fs::read(dir.path().join("b.txt")).unwrap();
        assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
    }

    #[test]
    fn write_file_preserving_keeps_bom_and_line_endings() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("c.txt"), b"\xEF\xBB\xBFa\r\nb\r\n").unwrap();
        let written = write_file_preserving(dir.path(), "c.txt", "x\r\ny\r\nz\r\n").unwrap();
        assert_eq!(written, "x\r\ny\r\nz\r\n");
        let bytes = std::fs::read(dir.path().join("c.txt")).unwrap();
        assert_eq!(bytes, b"\xEF\xBB\xBFx\r\ny\r\nz\r\n");
    }

    #[test]
    fn write_file_preserving_converts_to_existing_lf_style() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("lf.txt"), "a\nb\n").unwrap();
        let written = write_file_preserving(dir.path(), "lf.txt", "x\r\ny\r\n").unwrap();
        assert_eq!(written, "x\ny\n");
        assert_eq!(
            std::fs::read(dir.path().join("lf.txt")).unwrap(),
            b"x\ny\n".to_vec()
        );
    }

    #[test]
    fn write_file_preserving_new_file_writes_verbatim() {
        let dir = tempfile::tempdir().unwrap();
        let written = write_file_preserving(dir.path(), "new.txt", "hello\n").unwrap();
        assert_eq!(written, "hello\n");
        assert_eq!(
            std::fs::read(dir.path().join("new.txt")).unwrap(),
            b"hello\n".to_vec()
        );
    }

    #[test]
    fn write_file_preserving_falls_back_verbatim_for_non_utf8_target() {
        let dir = tempfile::tempdir().unwrap();
        // 已有文件不是 UTF-8 时无法判定行尾风格：按原样写入，不因读取失败拒绝覆盖。
        std::fs::write(dir.path().join("bin.dat"), [0xD6u8, 0xD0, 0xCE, 0xC4]).unwrap();
        let written = write_file_preserving(dir.path(), "bin.dat", "text\n").unwrap();
        assert_eq!(written, "text\n");
        assert_eq!(
            std::fs::read(dir.path().join("bin.dat")).unwrap(),
            b"text\n".to_vec()
        );
    }

    #[test]
    fn write_file_preserving_skips_oversized_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        // 超过保留上限的已有文件不整体读入，按原样写入。
        let big = "x\r\n".repeat(crate::diffview::MAX_DIFF_BYTES / 3 + 1);
        std::fs::write(dir.path().join("big.txt"), &big).unwrap();
        let written = write_file_preserving(dir.path(), "big.txt", "y\n").unwrap();
        assert_eq!(written, "y\n");
        assert_eq!(
            std::fs::read(dir.path().join("big.txt")).unwrap(),
            b"y\n".to_vec()
        );
    }
}
