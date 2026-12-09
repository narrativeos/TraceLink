// ============================================================================
use tauri::Manager;
// 命令壳模块树（WP-2）：与 trace-core 引擎模块层级一致
// ----------------------------------------------------------------------------
// 抽壳脚本按原子模块生成 commands/<top>/<sub>.rs；本文件声明子模块，
// lib.rs 的 generate_handler! 按 commands::<top>::<sub>::<cmd> 注册。
// ============================================================================
pub mod backup;
pub mod check_plan_edits;
pub mod checkpoints;
pub mod determinism;
pub mod domains;
pub mod eval;
pub mod files;
pub mod ontology;
pub mod reports;
pub mod scale;
pub mod scope_diff;
pub mod secret;
pub mod sessions;
pub mod settings;
pub mod snapshot;
pub mod standards;
pub mod timestamp;
pub mod vectors;

// ============================================================================
// db 命令壳的 Tauri 专属辅助（WP-2：资产协议放行）
// ----------------------------------------------------------------------------
// 取值判定在 core（trace_core::db::asset_path_from_info）；放行在这里。
// ============================================================================

/// WP-02（E1）：asset 协议按需授权（Tauri 专属：只有登记过的文件能被 asset:// 读取）。
/// 新增任何把本地路径交给 webview 渲染的入口，必须同时在这里放行。
pub fn allow_asset_path(app: &tauri::AppHandle, path: &str) {
    if let Err(e) = app.asset_protocol_scope().allow_file(path) {
        eprintln!("[asset] 放行失败 {path}: {e}");
    }
}

/// 从 `{ path, exists }` 解析结果中取值放行（exists=false 时无需登记）
pub fn allow_asset_path_from_info(app: &tauri::AppHandle, info: &serde_json::Value) {
    if let Some(p) = trace_core::db::asset_path_from_info(info) {
        allow_asset_path(app, &p);
    }
}
