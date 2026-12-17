use harness_contracts::{AppError, AppResult};
fn target(reference: &str) -> AppResult<String> {
    if reference.is_empty() || reference.len() > 1024 || reference.contains('\0') {
        return Err(AppError::new(
            "INVALID_CREDENTIAL",
            "Invalid credential reference",
        ));
    }
    Ok(format!("RustHarness/{reference}"))
}
pub fn set_secret(reference: &str, value: &str) -> AppResult<()> {
    let target = target(reference)?;
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Security::Credentials::*;
        let mut name: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
        let mut bytes = value.as_bytes().to_vec();
        if bytes.len() > 2560 {
            return Err(AppError::new(
                "INVALID_CREDENTIAL",
                "Credential is too large",
            ));
        }
        let mut credential: CREDENTIALW = std::mem::zeroed();
        credential.Type = CRED_TYPE_GENERIC;
        credential.TargetName = name.as_mut_ptr();
        credential.CredentialBlob = bytes.as_mut_ptr();
        credential.CredentialBlobSize = bytes.len() as u32;
        credential.Persist = CRED_PERSIST_LOCAL_MACHINE;
        let result = CredWriteW(&credential, 0);
        bytes.fill(0);
        if result == 0 {
            return Err(crate::io(std::io::Error::last_os_error()));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = target;
        let root = file_store::secrets_root()?;
        file_store::store(&root, reference, value)
    }
}
pub fn get_secret(reference: &str) -> AppResult<Option<String>> {
    let target = target(reference)?;
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Security::Credentials::*;
        let name: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
        let mut credential = std::ptr::null_mut();
        if CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) == 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(1168) {
                return Ok(None);
            }
            return Err(crate::io(e));
        }
        let bytes = if (*credential).CredentialBlobSize == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(
                (*credential).CredentialBlob,
                (*credential).CredentialBlobSize as usize,
            )
            .to_vec()
        };
        let value = String::from_utf8(bytes).map_err(crate::io);
        CredFree(credential.cast());
        value.map(Some)
    }
    #[cfg(not(windows))]
    {
        let _ = target;
        let root = file_store::secrets_root()?;
        file_store::load(&root, reference)
    }
}
/// 非 Windows 平台的凭据文件存储：
///
/// - 位置：`<数据目录>/secrets/<reference 层级路径>`（如 `provider/abc`）；
/// - 权限：secrets 目录 0700、凭据文件 0600（写入时创建并每次校正），凭据
///   明文仅对属主可见，与 gh CLI 等工具的密钥文件同级威胁模型；
/// - 写入：同目录临时文件 0600 原子 rename 覆盖——若目标路径是符号链接，
///   rename 只替换链接本身，不改写链接目标；
/// - 读取/删除：复用 `paths::guarded` 守卫路径（拒绝符号链接与多硬链接），
///   引用合法性复用 `paths::validate`；
/// - 大小上限 2560 字节与 Windows CredentialBlob 上限保持一致。
#[cfg(not(windows))]
mod file_store {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    const MAX_SECRET_BYTES: usize = 2560;
    const SECRETS_DIR_NAME: &str = "secrets";

    pub(super) fn secrets_root() -> AppResult<PathBuf> {
        Ok(crate::paths::resolve_data_dir(None)?.join(SECRETS_DIR_NAME))
    }

    /// 目录存在并强制 0700（已存在的目录每次校正，防 umask 放宽）。
    fn ensure_private_dir(dir: &Path) -> AppResult<()> {
        std::fs::create_dir_all(dir).map_err(crate::io)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(crate::io)?;
        Ok(())
    }

    /// 引用映射为相对路径（层级镜像引用，天然无文件名歧义）。
    fn relative_path(reference: &str) -> AppResult<PathBuf> {
        crate::paths::validate(reference)?;
        Ok(PathBuf::from(reference))
    }

    fn write_atomic(target: &Path, value: &str) -> AppResult<()> {
        let temp = target.with_file_name(format!(
            ".{}.tmp-{}",
            target
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            uuid::Uuid::new_v4().simple()
        ));
        let cleanup = |temp: &Path| {
            let _ = std::fs::remove_file(temp);
        };
        let result = (|| {
            #[cfg(unix)]
            use std::os::unix::fs::OpenOptionsExt;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            options.mode(0o600);
            let mut file = options.open(&temp).map_err(crate::io)?;
            file.write_all(value.as_bytes()).map_err(crate::io)?;
            file.sync_all().map_err(crate::io)?;
            drop(file);
            std::fs::rename(&temp, target).map_err(crate::io)?;
            Ok(())
        })();
        if result.is_err() {
            cleanup(&temp);
        }
        result
    }

    pub(super) fn store(root: &Path, reference: &str, value: &str) -> AppResult<()> {
        if value.len() > MAX_SECRET_BYTES {
            return Err(AppError::new(
                "INVALID_CREDENTIAL",
                "Credential is too large",
            ));
        }
        let relative = relative_path(reference)?;
        ensure_private_dir(root)?;
        if let Some(parent) = root.join(&relative).parent() {
            ensure_private_dir(parent)?;
        }
        write_atomic(&root.join(relative), value)
    }

    pub(super) fn load(root: &Path, reference: &str) -> AppResult<Option<String>> {
        let relative = relative_path(reference)?;
        let path = root.join(&relative);
        if path.symlink_metadata().is_err() {
            return Ok(None);
        }
        let bytes = crate::paths::bytes(
            root,
            relative.to_str().ok_or_else(|| {
                AppError::new("INVALID_CREDENTIAL", "Invalid credential reference")
            })?,
        )?;
        String::from_utf8(bytes).map(Some).map_err(crate::io)
    }

    pub(super) fn remove(root: &Path, reference: &str) -> AppResult<()> {
        let relative = relative_path(reference)?;
        let path = root.join(&relative);
        if path.symlink_metadata().is_err() {
            // 不存在的引用删除视为幂等成功，与 Windows CredDeleteW 语义一致。
            return Ok(());
        }
        let guard = crate::paths::guarded(
            root,
            relative.to_str().ok_or_else(|| {
                AppError::new("INVALID_CREDENTIAL", "Invalid credential reference")
            })?,
            false,
        )?;
        std::fs::remove_file(&guard.path).map_err(crate::io)
    }
}

pub fn delete_secret(reference: &str) -> AppResult<()> {
    let target = target(reference)?;
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Security::Credentials::*;
        let name: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
        if CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) == 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() != Some(1168) {
                return Err(crate::io(e));
            }
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = target;
        let root = file_store::secrets_root()?;
        file_store::remove(&root, reference)
    }
}

#[cfg(all(test, not(windows)))]
mod file_store_tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    /// 独立临时根目录：单元测试直接驱动带显式根的内部函数，
    /// 不读写真实数据目录（resolve_data_dir）。
    fn store_root() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("secrets");
        (temp, root)
    }

    #[test]
    fn roundtrip_overwrite_and_delete() {
        let (_temp, root) = store_root();
        file_store::store(&root, "provider/abc", "key-v1").unwrap();
        assert_eq!(
            file_store::load(&root, "provider/abc").unwrap().as_deref(),
            Some("key-v1")
        );
        file_store::store(&root, "provider/abc", "key-v2").unwrap();
        assert_eq!(
            file_store::load(&root, "provider/abc").unwrap().as_deref(),
            Some("key-v2")
        );
        file_store::remove(&root, "provider/abc").unwrap();
        assert_eq!(file_store::load(&root, "provider/abc").unwrap(), None);
    }

    #[test]
    fn missing_reference_reads_none_and_delete_is_idempotent() {
        let (_temp, root) = store_root();
        assert_eq!(file_store::load(&root, "provider/none").unwrap(), None);
        file_store::remove(&root, "provider/none").unwrap();
    }

    #[test]
    fn invalid_reference_rejected() {
        let (_temp, root) = store_root();
        for reference in ["", "provider/\0x", &"provider/x".repeat(600)] {
            assert!(
                file_store::store(&root, reference, "v").is_err(),
                "非法引用应拒绝: {reference:?}"
            );
        }
    }

    #[test]
    fn oversized_value_rejected_like_windows() {
        let (_temp, root) = store_root();
        let oversized = "x".repeat(2561);
        assert!(file_store::store(&root, "provider/big", &oversized).is_err());
    }

    #[test]
    fn file_and_directory_permissions_enforced() {
        let (_temp, root) = store_root();
        file_store::store(&root, "chatgpt/main", "token").unwrap();
        let mode =
            |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&root), 0o700, "secrets 目录应为 0700");
        assert_eq!(
            mode(&root.join("chatgpt").join("main")),
            0o600,
            "凭据文件应为 0600"
        );
    }

    #[test]
    fn symlinked_reference_rejected() {
        let (_temp, root) = store_root();
        let dir = root.join("provider");
        fs::create_dir_all(&dir).unwrap();
        let outside = _temp.path().join("outside.txt");
        fs::write(&outside, "escaped").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, dir.join("leak")).unwrap();
        assert!(
            file_store::load(&root, "provider/leak").is_err(),
            "符号链接引用读取应拒绝"
        );
        assert_eq!(
            fs::read(&outside).unwrap(),
            b"escaped",
            "外部文件不得被改写"
        );
    }

    #[test]
    fn overwrite_replaces_symlink_itself_not_target() {
        let (_temp, root) = store_root();
        let dir = root.join("provider");
        fs::create_dir_all(&dir).unwrap();
        let outside = _temp.path().join("outside.txt");
        fs::write(&outside, "escaped").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, dir.join("leak")).unwrap();
        file_store::store(&root, "provider/leak", "real").unwrap();
        assert_eq!(
            fs::read(&outside).unwrap(),
            b"escaped",
            "外部文件不得被改写"
        );
        assert_eq!(
            file_store::load(&root, "provider/leak").unwrap().as_deref(),
            Some("real")
        );
    }
}
