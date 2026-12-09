// ============================================================================/
// db/files.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use tauri::AppHandle;
use tauri::Manager;
#[tauri::command]
pub fn save_source_file(
    app: AppHandle,
    filename: String,
    content: String,
) -> Result<String, String> {
    let home = trace_core::paths::resolve(app.path().app_data_dir().ok().as_deref())?;
    let files_dir = trace_core::paths::files_dir(&home.root);
    std::fs::create_dir_all(&files_dir).map_err(|e| e.to_string())?;

    // filename 允许带相对子路径（如 `rpt/<id>/traceview_source.json`），
    // 但不允许 `..` 越出 files/
    if filename.split(['/', '\\']).any(|c| c == "..") || filename.starts_with('/') {
        return Err(format!("非法文件名（不得含 .. 或绝对路径）：{filename}"));
    }
    let path = files_dir.join(&filename);
    std::fs::write(&path, content).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
pub fn get_data_dir(app: AppHandle) -> Result<String, String> {
    let home = trace_core::paths::resolve(app.path().app_data_dir().ok().as_deref())?;
    Ok(home.root.to_string_lossy().to_string())
}

#[tauri::command]
pub fn get_home_layout(app: AppHandle) -> Result<serde_json::Value, String> {
    let home = trace_core::paths::resolve(app.path().app_data_dir().ok().as_deref())?;
    Ok(trace_core::paths::layout_json(&home.root))
}

#[tauri::command]
pub fn save_export_file(path: String, data: Vec<u8>) -> Result<String, String> {
    let p = std::path::Path::new(&path);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    std::fs::write(p, &data).map_err(|e| format!("写入文件失败: {e}"))?;
    Ok(path)
}
