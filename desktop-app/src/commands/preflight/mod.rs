// ============================================================================/
// preflight/mod.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use std::collections::BTreeSet;
use trace_core::preflight::*;
#[tauri::command]
pub fn run_preflight_cmd(
    state: tauri::State<'_, trace_core::db::DbState>,
    report_id: String,
    signature_ok: Option<bool>,
) -> Result<Vec<PreflightResult>, String> {
    let results = {
        let conn = state.lock();
        // 读取规则启停配置（settings 表 key='tracelink.llm.settings' 的 JSON 中 preflightRules 字段）
        let disabled: BTreeSet<String> = {
            let raw: String = conn
                .query_row(
                    "SELECT value FROM settings WHERE key='tracelink.llm.settings'",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or_default();
            let v: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
            v.get("preflightRules")
                .and_then(|pr| pr.as_object())
                .map(|m| {
                    m.iter()
                        .filter(|(_, val)| !val.as_bool().unwrap_or(true))
                        .map(|(k, _)| k.clone())
                        .collect()
                })
                .unwrap_or_default()
        };
        run_preflight(&conn, &report_id, signature_ok, &disabled)?
    };

    // 落库（先清后写，幂等）
    {
        let conn = state.lock();
        match conn.execute(
            "DELETE FROM preflight_results WHERE report_id=?1",
            rusqlite::params![report_id],
        ) {
            Ok(_) => {}
            Err(e) => return Err(e.to_string()),
        }
        for r in &results {
            match conn.execute(
                "INSERT INTO preflight_results (id, report_id, rule, severity, status, detail, source)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)",
                rusqlite::params![
                    format!("pf_{}_{}", report_id, r.rule),
                    report_id,
                    r.rule,
                    r.severity,
                    r.status,
                    r.detail,
                    r.source
                ],
            ) {
                Ok(_) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
    }
    Ok(results)
}

/// 查某报告最近一次预检结果（无则空数组）。
#[tauri::command]
pub fn list_preflight_results(
    state: tauri::State<'_, trace_core::db::DbState>,
    report_id: String,
) -> Result<Vec<PreflightResult>, String> {
    let conn = state.lock();
    let mut stmt = conn
        .prepare(
            "SELECT rule, severity, status, detail, COALESCE(source,'') FROM preflight_results
             WHERE report_id=?1 ORDER BY rule",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([report_id], |r| {
            Ok(PreflightResult {
                rule: r.get(0)?,
                severity: r.get(1)?,
                status: r.get(2)?,
                detail: r.get(3)?,
                source: r.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}
