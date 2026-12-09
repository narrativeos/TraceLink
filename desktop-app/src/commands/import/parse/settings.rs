// ============================================================================/
// import/parse/settings.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use serde_json::{json, Value};
use tauri::State;
use trace_core::db::secret::SecretStorage;
use trace_core::db::DbState;
use trace_core::import::parse::settings::ParseSettings;
use trace_core::import::parse::settings::DEFAULT_MINERU_BASE;
use trace_core::import::parse::settings::DEFAULT_POPO_BASE;
use trace_core::import::parse::settings::SECRET_KEY_MINERU;
use trace_core::import::parse::settings::SETTINGS_KEY;
#[tauri::command]
pub fn get_parse_settings(state: State<DbState>) -> Result<Value, String> {
    let conn = state.lock();
    let s = ParseSettings::load(&conn);
    // 未知时按 Blob（明文回退）报，不得声称「已入钥匙串」（红线 R-I8）
    let storage = trace_core::db::secret::secret_storage_mode(&conn).unwrap_or(SecretStorage::Blob);
    Ok(json!({
        "mineru_base": s.mineru_base,
        "popo_base": s.popo_base,
        "tier": s.tier,
        "ocr_mode": s.ocr_mode,
        "output_formats": s.output_formats,
        "popo_model": s.popo_model,
        "poll_interval_ms": s.poll_interval_ms,
        "timeout_secs": s.timeout_secs,
        "allow_remote": s.allow_remote,
        "has_mineru_api_key": s.mineru_api_key.is_some(),
        "secret_storage": storage,
        "endpoint_class": {
            "mineru": trace_core::net_class::classify(&s.mineru_base),
            "popo": trace_core::net_class::classify(&s.popo_base),
        },
        "defaults": { "mineru_base": DEFAULT_MINERU_BASE, "popo_base": DEFAULT_POPO_BASE },
    }))
}

#[tauri::command]
pub fn save_parse_settings(state: State<DbState>, settings: Value) -> Result<Value, String> {
    let conn = state.lock();
    let raw: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [SETTINGS_KEY], |r| r.get(0))
        .ok();
    let mut obj: Value =
        raw.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_else(|| json!({}));
    if !obj.is_object() {
        obj = json!({});
    }
    for key in ["mineru_base", "popo_base", "ocr_mode", "popo_model"] {
        if let Some(v) = settings.get(key).and_then(|x| x.as_str()) {
            obj[key] = json!(v.trim());
        }
    }
    if let Some(v) = settings.get("tier").and_then(|x| x.as_str()) {
        obj["tier"] = json!(v.trim());
    }
    for key in ["poll_interval_ms", "timeout_secs"] {
        if let Some(v) = settings.get(key).and_then(|x| x.as_u64()) {
            if v > 0 {
                obj[key] = json!(v);
            }
        }
    }
    if let Some(v) = settings.get("allow_remote").and_then(|x| x.as_bool()) {
        obj["allow_remote"] = json!(v);
    }
    if let Some(arr) = settings.get("output_formats").and_then(|x| x.as_array()) {
        obj["output_formats"] = json!(arr);
    }
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        rusqlite::params![
            SETTINGS_KEY,
            serde_json::to_string(&obj).unwrap_or_else(|_| "{}".into())
        ],
    )
    .map_err(|e| e.to_string())?;
    if let Some(k) = settings.get("mineru_api_key").and_then(|x| x.as_str()) {
        let k = k.trim();
        if !k.is_empty() {
            trace_core::db::secret::secret_set_default(&conn, SECRET_KEY_MINERU, k)?;
        }
    }
    drop(conn);
    get_parse_settings(state)
}

#[tauri::command]
pub fn probe_parse_services(state: State<DbState>) -> Result<Value, String> {
    let conn = state.lock();
    let s = ParseSettings::load(&conn);
    let mineru = trace_core::import::parse::mineru_client::MinerUClient::new(
        &s.mineru_base,
        s.mineru_api_key.clone(),
        s.timeout_secs,
    )
    .health()
    .map(|h| {
        json!({
            "ok": true,
            "version": h.version,
            "sources": h.sources,
            "output_formats": h.output_formats,
            "supports_local_source": h.supports_local_source(),
            "endpoint_class": trace_core::net_class::classify(&s.mineru_base),
        })
    })
    .unwrap_or_else(|e| json!({ "ok": false, "error": e.label() }));
    let popo =
        trace_core::import::parse::popo_client::PopoClient::new(&s.popo_base, s.timeout_secs)
            .health()
            .map(|h| {
                json!({
                    "ok": true,
                    "status": h.status,
                    "version": h.version,
                    "db_connected": h.db_connected,
                    "queue_length": h.queue_length,
                    "workers_active": h.workers_active,
                    "endpoint_class": trace_core::net_class::classify(&s.popo_base),
                })
            })
            .unwrap_or_else(|e| json!({ "ok": false, "error": e.label() }));
    Ok(json!({ "mineru": mineru, "popo": popo, "allow_remote": s.allow_remote }))
}
