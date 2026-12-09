// ============================================================================
// 会话输入加载（P5-C1）
// ----------------------------------------------------------------------------
// 移植自前端 resume.js loadSessionInputs：会话 → 报告 + 关联标准（全部来自 DB）。
// 复用 db 模块既有 *_impl（与前端 db.getReport/db.getStandard 同数据同形态）。
// ============================================================================
use rusqlite::Connection;
use serde_json::Value;

use crate::db::{reports, sessions, standards};

/// 会话输入：(report, standards)
pub struct SessionInputs {
    pub report: Value,
    pub standards: Vec<Value>,
}

/// 加载会话输入（报告 + 关联标准，全部来自 DB）
/// 错误语义与前端 loadSessionInputs 一致（未找到会话/报告/标准 → Err）
pub fn load_session_inputs(conn: &Connection, session_id: &str) -> Result<SessionInputs, String> {
    let full = sessions::get_session_full_impl(conn, session_id)?
        .ok_or_else(|| "未找到会话数据".to_string())?;

    let report_id = full
        .get("report_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "未找到报告数据（可能已从数据资料库删除）".to_string())?;
    let report = reports::get_report_impl(conn, report_id)?
        .ok_or_else(|| "未找到报告数据（可能已从数据资料库删除）".to_string())?;

    let standard_ids: Vec<String> = full
        .get("standard_ids")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let mut standards = Vec::new();
    for sid in standard_ids {
        if let Some(std) = standards::get_standard_impl(conn, &sid)? {
            standards.push(std);
        }
    }
    if standards.is_empty() {
        return Err("未找到关联标准数据（可能已从数据资料库删除）".to_string());
    }
    Ok(SessionInputs { report, standards })
}
