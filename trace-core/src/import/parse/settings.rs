// ============================================================================
// 解析服务设置（MinerU / Popo base URL、tier、ocr_mode、模型、超时、出境开关）
// ----------------------------------------------------------------------------
// 为什么端口必须可配：上游 Popo 代码默认 8440，**本机实测运行在 8412**；MinerU 本机实测
// 8401。写死任何一个都会在别的机器上静默失效（PARSE_PIPELINE_DESIGN §2.2）。
// 出境开关 `allow_remote`：解析通道外送的是 PDF 全文（含版面与图片），比 LLM 文本出境更重
// ⇒ 非本机端点默认拒绝，必须显式打开（与 WP-04 同级；UI 二次确认属 WP-G）。
// 密钥：MinerU apiKey 走 WP-32 密钥存储（keyring，不可用时 blob 回退），不进 settings blob。
// ============================================================================
use crate::db::secret::SecretStorage;
use serde_json::{json, Value};

use super::{ErrorKind, ParseError};

pub const SETTINGS_KEY: &str = "tracelink.parse.settings";
/// MinerU apiKey 的密钥逻辑键（经 `db::secret` 存 OS 钥匙串 / blob 回退）
pub const SECRET_KEY_MINERU: &str = "parse.mineruApiKey";
/// 实测本机默认端口（不是上游代码默认值 —— 见文件头）
pub const DEFAULT_MINERU_BASE: &str = "http://127.0.0.1:8401";
pub const DEFAULT_POPO_BASE: &str = "http://127.0.0.1:8412";

#[derive(Debug, Clone)]
pub struct ParseSettings {
    pub mineru_base: String,
    pub popo_base: String,
    /// 空串 = 不传 tier，交给服务端默认选择策略（PARSE_PIPELINE_DESIGN O1）
    pub tier: String,
    /// auto | txt | ocr
    pub ocr_mode: String,
    /// 请求的产物格式（P0 只消费 markdown + middle_json）
    pub output_formats: Vec<String>,
    /// Popo OCR 模型（mineru / monkeyocr / PaddleOCR-VL-1.5 / dolphin / glm-ocr）
    pub popo_model: String,
    pub poll_interval_ms: u64,
    pub timeout_secs: u64,
    /// 非本机端点必须显式打开（解析通道出境门禁）
    pub allow_remote: bool,
    pub mineru_api_key: Option<String>,
}

impl Default for ParseSettings {
    fn default() -> Self {
        Self {
            mineru_base: DEFAULT_MINERU_BASE.to_string(),
            popo_base: DEFAULT_POPO_BASE.to_string(),
            tier: "standard".to_string(),
            ocr_mode: "auto".to_string(),
            output_formats: vec!["markdown".to_string(), "middle_json".to_string()],
            popo_model: "mineru".to_string(),
            poll_interval_ms: 2000,
            timeout_secs: 1800,
            allow_remote: false,
            mineru_api_key: None,
        }
    }
}

fn str_field(v: &Value, key: &str, fallback: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

/// 可显式为空的字段（tier="" 有语义：不传 tier，让服务端按默认策略选）
fn str_field_allow_empty(v: &Value, key: &str, fallback: &str) -> String {
    match v.get(key).and_then(|x| x.as_str()) {
        Some(s) => s.trim().to_string(),
        None => fallback.to_string(),
    }
}

fn num_field(v: &Value, key: &str, fallback: u64) -> u64 {
    v.get(key)
        .and_then(|x| x.as_u64())
        .filter(|n| *n > 0)
        .unwrap_or(fallback)
}

impl ParseSettings {
    /// 从 settings 表 + 密钥存储加载（缺失取默认；坏 JSON 不炸启动，按默认继续）
    pub fn load(conn: &rusqlite::Connection) -> Self {
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                [SETTINGS_KEY],
                |r| r.get(0),
            )
            .ok();
        let parsed: Value = raw
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_else(|| json!({}));
        let d = ParseSettings::default();
        let formats = parsed
            .get("output_formats")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<String>>()
            })
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| d.output_formats.clone());
        Self {
            mineru_base: str_field(&parsed, "mineru_base", &d.mineru_base),
            popo_base: str_field(&parsed, "popo_base", &d.popo_base),
            tier: str_field_allow_empty(&parsed, "tier", &d.tier),
            ocr_mode: str_field(&parsed, "ocr_mode", &d.ocr_mode),
            output_formats: formats,
            popo_model: str_field(&parsed, "popo_model", &d.popo_model),
            poll_interval_ms: num_field(&parsed, "poll_interval_ms", d.poll_interval_ms),
            timeout_secs: num_field(&parsed, "timeout_secs", d.timeout_secs),
            allow_remote: parsed
                .get("allow_remote")
                .and_then(|x| x.as_bool())
                .unwrap_or(d.allow_remote),
            mineru_api_key: crate::db::secret::secret_get_default(conn, SECRET_KEY_MINERU)
                .ok()
                .flatten()
                .filter(|s| !s.trim().is_empty()),
        }
    }

    /// 两个端点是否都是本机（复用 `net_class`，与 LLM 通道同一判据）
    pub fn is_local_endpoint(&self) -> bool {
        crate::net_class::classify(&self.mineru_base) == "local"
            && crate::net_class::classify(&self.popo_base) == "local"
    }

    /// 出境门禁：非本机端点且未显式允许 ⇒ 拒绝（错误里点明目标主机，便于用户判断）
    pub fn egress_guard(&self) -> Result<(), ParseError> {
        if self.allow_remote || self.is_local_endpoint() {
            return Ok(());
        }
        let hosts: Vec<String> = [self.mineru_base.as_str(), self.popo_base.as_str()]
            .iter()
            .filter(|b| crate::net_class::classify(b) != "local")
            .map(|b| crate::net_class::parse_host(b).unwrap_or_else(|| b.to_string()))
            .collect();
        Err(ParseError::new(
            ErrorKind::Rejected,
            format!(
                "解析服务指向非本机主机（{}）：解析会把 PDF 全文外送，此通道默认关闭。\
                 确认要外送请在设置中打开「允许远端解析服务」。",
                hosts.join(", ")
            ),
        ))
    }
}

// ============================================================================
// Tauri 命令
// ============================================================================

/// 读取解析设置（apiKey 不回传明文，只回传是否已配置 + 密钥存储位置）
/// 保存解析设置（部分字段合并；apiKey 非空才写密钥存储，空串 = 不改动）
/// 探活两个解析服务：能力真源（`features.sources` / `output_formats`）+ 错误分类。
/// 服务没起不算命令失败 ⇒ 返回 `{ok:false, error}`，让 UI 给可操作提示而不是弹错。
// ---- WP-4 抽取（壳 desktop-app/src/commands/import/parse/settings.rs → impl）----
pub fn get_parse_settings_impl(db: &crate::db::DbState) -> Result<Value, String> {
    let state = db;
    let conn = state.lock();
    let s = ParseSettings::load(&conn);
    // 未知时按 Blob（明文回退）报，不得声称「已入钥匙串」（红线 R-I8）
    let storage = crate::db::secret::secret_storage_mode(&conn).unwrap_or(SecretStorage::Blob);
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
            "mineru": crate::net_class::classify(&s.mineru_base),
            "popo": crate::net_class::classify(&s.popo_base),
        },
        "defaults": { "mineru_base": DEFAULT_MINERU_BASE, "popo_base": DEFAULT_POPO_BASE },
    }))
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/parse/settings.rs → impl）----
pub fn save_parse_settings_impl(db: &crate::db::DbState, settings: Value) -> Result<Value, String> {
    let state = db;
    let conn = state.lock();
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            [SETTINGS_KEY],
            |r| r.get(0),
        )
        .ok();
    let mut obj: Value = raw
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_else(|| json!({}));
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
            crate::db::secret::secret_set_default(&conn, SECRET_KEY_MINERU, k)?;
        }
    }
    drop(conn);
    get_parse_settings_impl(state)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/parse/settings.rs → impl）----
pub fn probe_parse_services_impl(db: &crate::db::DbState) -> Result<Value, String> {
    let state = db;
    let conn = state.lock();
    let s = ParseSettings::load(&conn);
    let mineru = crate::import::parse::mineru_client::MinerUClient::new(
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
            "endpoint_class": crate::net_class::classify(&s.mineru_base),
        })
    })
    .unwrap_or_else(|e| json!({ "ok": false, "error": e.label() }));
    let popo = crate::import::parse::popo_client::PopoClient::new(&s.popo_base, s.timeout_secs)
        .health()
        .map(|h| {
            json!({
                "ok": true,
                "status": h.status,
                "version": h.version,
                "db_connected": h.db_connected,
                "queue_length": h.queue_length,
                "workers_active": h.workers_active,
                "endpoint_class": crate::net_class::classify(&s.popo_base),
            })
        })
        .unwrap_or_else(|e| json!({ "ok": false, "error": e.label() }));
    Ok(json!({ "mineru": mineru, "popo": popo, "allow_remote": s.allow_remote }))
}

#[cfg(test)]
mod tests {
    use super::{super::ErrorKind, *};

    fn conn() -> rusqlite::Connection {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute(
            "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
            [],
        )
        .unwrap();
        c
    }

    fn set_raw(c: &rusqlite::Connection, json: &str) {
        c.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            rusqlite::params![SETTINGS_KEY, json],
        )
        .unwrap();
    }

    #[test]
    fn defaults_use_measured_local_ports_not_upstream_defaults() {
        let s = ParseSettings::load(&conn());
        assert_eq!(s.mineru_base, "http://127.0.0.1:8401");
        // 上游 Popo 代码默认 8440，本机实测 8412 —— 默认值必须是实测值
        assert_eq!(s.popo_base, "http://127.0.0.1:8412");
        assert_eq!(s.ocr_mode, "auto");
        assert_eq!(s.tier, "standard");
        assert!(!s.allow_remote, "远端解析通道默认关闭");
        assert!(s.is_local_endpoint());
    }

    #[test]
    fn corrupt_blob_falls_back_to_defaults_instead_of_failing() {
        let c = conn();
        set_raw(&c, "{ not json");
        let s = ParseSettings::load(&c);
        assert_eq!(s.popo_base, DEFAULT_POPO_BASE);
        assert_eq!(s.output_formats, vec!["markdown", "middle_json"]);
    }

    #[test]
    fn stored_values_override_defaults_zero_is_ignored_empty_tier_is_meaningful() {
        let c = conn();
        set_raw(
            &c,
            r#"{"popo_base":"http://127.0.0.1:9999","timeout_secs":0,"poll_interval_ms":800,"tier":""}"#,
        );
        let s = ParseSettings::load(&c);
        assert_eq!(s.popo_base, "http://127.0.0.1:9999");
        assert_eq!(s.timeout_secs, 1800, "0 视为未设置，不得变成 0 超时");
        assert_eq!(s.poll_interval_ms, 800);
        assert_eq!(s.tier, "", "空 tier 有语义：让服务端按默认策略选 tier");
    }

    #[test]
    fn egress_guard_blocks_remote_unless_explicitly_allowed() {
        let c = conn();
        set_raw(&c, r#"{"mineru_base":"http://192.168.1.20:8401"}"#);
        let s = ParseSettings::load(&c);
        let e = s.egress_guard().unwrap_err();
        assert_eq!(e.kind, ErrorKind::Rejected);
        assert!(
            e.message.contains("192.168.1.20"),
            "错误里必须点明目标主机: {e}"
        );

        set_raw(
            &c,
            r#"{"mineru_base":"http://192.168.1.20:8401","allow_remote":true}"#,
        );
        assert!(ParseSettings::load(&c).egress_guard().is_ok());
    }
}
