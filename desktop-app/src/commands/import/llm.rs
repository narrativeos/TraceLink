// ============================================================================/
// import/llm.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use serde_json::{json, Value};
use std::time::Duration;
use trace_core::import::blog;
use trace_core::import::llm::chat;
use trace_core::import::llm::drain_usage_buffer;
use trace_core::import::llm::load_settings;
use trace_core::import::llm::model_ids_from_data;
use trace_core::import::llm::resolve_models_key;
use trace_core::import::llm::structured_call;
use trace_core::import::llm::usage_buffer_len;
use trace_core::import::llm::with_auth_hint;
#[tauri::command]
pub fn llm_structured_call(
    db: tauri::State<trace_core::db::DbState>,
    prompt: String,
    schema: Value,
    temperature: Option<f64>,
    label: Option<String>,
) -> Result<Value, String> {
    let conn = db.lock();
    let settings = load_settings(&conn)?;
    drop(conn);
    if let Some(l) = &label {
        blog::log(&format!("[LLM] 前端调用: {}", l));
    }
    structured_call(&settings, temperature, &prompt, &schema)
}

#[tauri::command]
pub fn llm_chat(
    db: tauri::State<trace_core::db::DbState>,
    prompt: String,
) -> Result<String, String> {
    let conn = db.lock();
    let settings = load_settings(&conn)?;
    drop(conn);
    chat(&settings, &prompt)
}

#[tauri::command]
pub fn llm_list_models(
    db: tauri::State<trace_core::db::DbState>,
    base_url: String,
    api_key: String,
    mode: Option<String>,
) -> Result<Vec<String>, String> {
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("Base URL 为空".into());
    }
    let configured = {
        let conn = db.lock();
        load_settings(&conn).ok()
    };
    let key = match &configured {
        Some(s) => resolve_models_key(&api_key, base, &s.base_url, Some(&s.api_key)),
        None => api_key.trim().to_string(),
    };
    let url = format!("{}/models", base);
    let resp = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build()
        .get(&url)
        .set("Authorization", &format!("Bearer {}", key))
        .call()
        .map_err(|e| with_auth_hint(format!("请求失败: {}", e)))?;
    let data: Value = resp.into_json().map_err(|e| format!("响应解析失败: {}", e))?;
    let ids = model_ids_from_data(&data, mode.as_deref());
    if ids.is_empty() {
        return Err(
            "端点未返回模型列表（确认 Base URL 以 /v1 结尾，如 http://127.0.0.1:11434/v1）".into(),
        );
    }
    Ok(ids)
}

#[tauri::command]
pub fn llm_usage_stats(db: tauri::State<trace_core::db::DbState>) -> Result<Value, String> {
    let rows = drain_usage_buffer();
    let conn = db.lock();
    if !rows.is_empty() {
        for (channel, model, in_tok, out_tok, total, ms) in &rows {
            conn.execute(
                "INSERT INTO llm_usage (model, channel, prompt_tokens, completion_tokens, total_tokens, duration_ms) VALUES (?1,?2,?3,?4,?5,?6)",
                rusqlite::params![model, channel, in_tok, out_tok, total, ms],
            )
            .map_err(|e| format!("llm_usage 落库失败: {}", e))?;
        }
    }
    let mut stmt = conn
        .prepare(
            "SELECT model, channel, COUNT(*) AS calls,
                    COALESCE(SUM(prompt_tokens),0), COALESCE(SUM(completion_tokens),0),
                    COALESCE(SUM(total_tokens),0), COALESCE(SUM(duration_ms),0)
             FROM llm_usage GROUP BY model, channel ORDER BY calls DESC",
        )
        .map_err(|e| e.to_string())?;
    let by_model: Vec<Value> = stmt
        .query_map([], |r| {
            Ok(json!({
                "model": r.get::<_, String>(0)?,
                "channel": r.get::<_, String>(1)?,
                "calls": r.get::<_, i64>(2)?,
                "promptTokens": r.get::<_, i64>(3)?,
                "completionTokens": r.get::<_, i64>(4)?,
                "totalTokens": r.get::<_, i64>(5)?,
                "durationMs": r.get::<_, i64>(6)?,
            }))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let totals: (i64, i64, i64, i64, i64) = conn
        .query_row(
            "SELECT COUNT(*), COALESCE(SUM(prompt_tokens),0), COALESCE(SUM(completion_tokens),0),
                    COALESCE(SUM(total_tokens),0), COALESCE(SUM(duration_ms),0) FROM llm_usage",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap_or((0, 0, 0, 0, 0));
    Ok(json!({
        "flushed": rows.len(),
        "pending": usage_buffer_len(),
        "totals": {
            "calls": totals.0,
            "promptTokens": totals.1,
            "completionTokens": totals.2,
            "totalTokens": totals.3,
            "durationMs": totals.4,
        },
        "byModel": by_model,
    }))
}
