//! Human-selected import/export adapters; models can only read scoped artifact chunks.
use base64::{Engine, engine::general_purpose::STANDARD};
use harness_contracts::{AppError, AppResult, ArtifactChunk, ArtifactMetadata};
use harness_runtime::Runtime;
use std::{path::PathBuf, sync::Arc};
use tauri::State;

#[tauri::command]
#[specta::specta]
pub async fn artifact_import(
    state: State<'_, Arc<Runtime>>,
    session_id: String,
    path: String,
) -> AppResult<ArtifactMetadata> {
    state
        .artifact_import(&session_id, &PathBuf::from(path))
        .await
}
/// 剪贴板粘贴等无宿主路径的来源：按字节导入（前端以 base64 传输）。
#[tauri::command]
#[specta::specta]
pub async fn artifact_import_data(
    state: State<'_, Arc<Runtime>>,
    session_id: String,
    name: String,
    data_base64: String,
) -> AppResult<ArtifactMetadata> {
    let bytes = STANDARD
        .decode(data_base64.as_bytes())
        .map_err(|_| AppError::new("ARTIFACT", "附件数据不是有效的 base64"))?;
    state
        .artifact_import_bytes(&session_id, &name, &bytes)
        .await
}
#[tauri::command]
#[specta::specta]
pub async fn artifact_read(
    state: State<'_, Arc<Runtime>>,
    session_id: String,
    hash: String,
    offset: u32,
    length: u32,
) -> AppResult<ArtifactChunk> {
    state
        .artifact_read(&session_id, &hash, offset, length)
        .await
}
#[tauri::command]
#[specta::specta]
pub async fn artifact_save(
    state: State<'_, Arc<Runtime>>,
    session_id: String,
    hash: String,
    path: String,
) -> AppResult<()> {
    state
        .artifact_save(&session_id, &hash, &PathBuf::from(path))
        .await
}
