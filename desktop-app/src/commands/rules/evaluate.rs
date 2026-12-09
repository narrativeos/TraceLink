// ============================================================================/
// rules/evaluate.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use serde_json::Value;
use trace_core::rules::compile::compile_check_spec;
use trace_core::rules::evaluate::evaluate_sync;
use trace_core::rules::evaluate::EvalOutcome;
use trace_core::rules::evaluate::EvaluateArgs;
#[tauri::command]
pub async fn evaluate_check_rules(args: EvaluateArgs) -> Result<EvalOutcome, String> {
    let jdm = match args.jdm.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(j) => j.to_string(),
        None => compile_check_spec(&args.spec)?,
    };
    let spec = args.spec.clone();
    let table = args.table.clone();
    tokio::task::spawn_blocking(move || evaluate_sync(&jdm, &spec, &table))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn compile_check_spec_cmd(spec: Value) -> Result<String, String> {
    compile_check_spec(&spec)
}
