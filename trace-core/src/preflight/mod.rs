//! 预检门禁（Pre-flight Gate）：报告进入条款对齐前的规则前置层。
//!
//! 架构与对齐判定层一致：**代码提特征 → JDM 决策表定处置**，zen 引擎统一裁决。
//! 处置三态：block（拦截，阻断对齐）/ warn（预警，记录不阻断）/ mark（标记不合格）。
//!
//! P1 规则（数据源已就绪）：
//! - `completeness`  完整性校验（拦截）：样品名/标准号/检测值/签字缺失
//! - `format`        格式校验（预警）：单位尾随空格、非数值
//! - `timeliness`    标准时效性校验（拦截）：声明标准被替代/不在库
//!
//! P2/P3 规则（修约/逻辑一致性/时间逻辑/差值/资质范围/跨指标）见 PREFLIGHT_GATE_PLAN.md。

use serde::Serialize;
use std::collections::BTreeSet;

// ---------------------------------------------------------------------------
// 结果结构
// ---------------------------------------------------------------------------

/// 单条预检结果。severity=规则固处置（block/warn/mark），status=本次裁决。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightResult {
    pub rule: String,
    pub severity: String,
    /// pass / warn / block / pending
    pub status: String,
    pub detail: String,
    /// 审计依据来源（标准号+章节号+条款号）
    pub source: String,
}

// ---------------------------------------------------------------------------
// JDM 决策表（内嵌常量：预检规则随代码版本走，不走模板库）
// ---------------------------------------------------------------------------

/// 完整性：worst_missing = 最严重缺失字段（sample > standard > values > signature）。
/// 仅签字缺失 → warn（扫描件常见）；其余任一缺失 → block。
pub const PREFLIGHT_COMPLETENESS_JDM: &str = r#"{
  "nodes": [
    { "id": "input", "type": "inputNode", "name": "Input" },
    {
      "id": "table",
      "type": "decisionTableNode",
      "name": "完整性判定",
      "content": {
        "hitPolicy": "first",
        "inputs": [ { "id": "in_miss", "name": "最严重缺失字段", "field": "worst_missing" } ],
        "outputs": [
          { "id": "out_verdict", "name": "判定", "field": "verdict" },
          { "id": "out_detail", "name": "说明", "field": "detail" }
        ],
        "rules": [
          { "_id": "r-sample", "in_miss": "== \"sample\"", "out_verdict": "\"block\"", "out_detail": "\"缺少样品名称\"" },
          { "_id": "r-standard", "in_miss": "== \"standard\"", "out_verdict": "\"block\"", "out_detail": "\"缺少执行标准号\"" },
          { "_id": "r-values", "in_miss": "== \"values\"", "out_verdict": "\"block\"", "out_detail": "\"无有效检测值\"" },
          { "_id": "r-signature", "in_miss": "== \"signature\"", "out_verdict": "\"warn\"", "out_detail": "\"未识别到签字/签章\"" },
          { "_id": "r-pass", "in_miss": "== \"\"", "out_verdict": "\"pass\"", "out_detail": "\"必填字段齐全\"" }
        ]
      }
    },
    { "id": "output", "type": "outputNode", "name": "Output" }
  ],
  "edges": [
    { "id": "e1", "sourceId": "input", "type": "edge", "targetId": "table" },
    { "id": "e2", "sourceId": "table", "type": "edge", "targetId": "output" }
  ]
}"#;

/// 格式：issue 为问题类型（unit_space/non_numeric），仅预警不拦截。
pub const PREFLIGHT_FORMAT_JDM: &str = r#"{
  "nodes": [
    { "id": "input", "type": "inputNode", "name": "Input" },
    {
      "id": "table",
      "type": "decisionTableNode",
      "name": "格式判定",
      "content": {
        "hitPolicy": "first",
        "inputs": [ { "id": "in_issue", "name": "问题类型", "field": "issue" } ],
        "outputs": [
          { "id": "out_verdict", "name": "判定", "field": "verdict" },
          { "id": "out_detail", "name": "说明", "field": "detail" }
        ],
        "rules": [
          { "_id": "r-nonnum", "in_issue": "== \"non_numeric\"", "out_verdict": "\"warn\"", "out_detail": "\"存在无法解析的数值\"" },
          { "_id": "r-unitspace", "in_issue": "== \"unit_space\"", "out_verdict": "\"warn\"", "out_detail": "\"单位含多余空格\"" },
          { "_id": "r-pass", "in_issue": "== \"\"", "out_verdict": "\"pass\"", "out_detail": "\"单位与数值格式规范\"" }
        ]
      }
    },
    { "id": "output", "type": "outputNode", "name": "Output" }
  ],
  "edges": [
    { "id": "e1", "sourceId": "input", "type": "edge", "targetId": "table" },
    { "id": "e2", "sourceId": "table", "type": "edge", "targetId": "output" }
  ]
}"#;

/// 逻辑一致性：worst 为矛盾状态（ok/contradiction）。contradiction → block。
pub const PREFLIGHT_CONSISTENCY_JDM: &str = r#"{
  "nodes": [
    { "id": "input", "type": "inputNode", "name": "Input" },
    {
      "id": "table",
      "type": "decisionTableNode",
      "name": "逻辑一致性判定",
      "content": {
        "hitPolicy": "first",
        "inputs": [ { "id": "in_worst", "name": "矛盾状态", "field": "worst" } ],
        "outputs": [
          { "id": "out_verdict", "name": "判定", "field": "verdict" },
          { "id": "out_detail", "name": "说明", "field": "detail" }
        ],
        "rules": [
          { "_id": "r-contradiction", "in_worst": "== \"contradiction\"", "out_verdict": "\"block\"", "out_detail": "\"结论与实测值矛盾\"" },
          { "_id": "r-pass", "in_worst": "== \"ok\"", "out_verdict": "\"pass\"", "out_detail": "\"结论与实测值一致\"" }
        ]
      }
    },
    { "id": "output", "type": "outputNode", "name": "Output" }
  ],
  "edges": [
    { "id": "e1", "sourceId": "input", "type": "edge", "targetId": "table" },
    { "id": "e2", "sourceId": "table", "type": "edge", "targetId": "output" }
  ]
}"#;

/// 差值检查：worst 为波动状态（ok/delta）。delta → block。
pub const PREFLIGHT_DELTA_JDM: &str = r#"{
  "nodes": [
    { "id": "input", "type": "inputNode", "name": "Input" },
    {
      "id": "table",
      "type": "decisionTableNode",
      "name": "差值检查判定",
      "content": {
        "hitPolicy": "first",
        "inputs": [ { "id": "in_worst", "name": "波动状态", "field": "worst" } ],
        "outputs": [
          { "id": "out_verdict", "name": "判定", "field": "verdict" },
          { "id": "out_detail", "name": "说明", "field": "detail" }
        ],
        "rules": [
          { "_id": "r-delta", "in_worst": "== \"delta\"", "out_verdict": "\"block\"", "out_detail": "\"与历史报告值波动超阈值\"" },
          { "_id": "r-pass", "in_worst": "== \"ok\"", "out_verdict": "\"pass\"", "out_detail": "\"与历史报告值一致或无历史数据\"" }
        ]
      }
    },
    { "id": "output", "type": "outputNode", "name": "Output" }
  ],
  "edges": [
    { "id": "e1", "sourceId": "input", "type": "edge", "targetId": "table" },
    { "id": "e2", "sourceId": "table", "type": "edge", "targetId": "output" }
  ]
}"#;

/// 时间逻辑校验：worst 为日期状态（ok/violation）。violation → block。
pub const PREFLIGHT_TIMELOGIC_JDM: &str = r#"{
  "nodes": [
    { "id": "input", "type": "inputNode", "name": "Input" },
    {
      "id": "table",
      "type": "decisionTableNode",
      "name": "时间逻辑判定",
      "content": {
        "hitPolicy": "first",
        "inputs": [ { "id": "in_worst", "name": "日期状态", "field": "worst" } ],
        "outputs": [
          { "id": "out_verdict", "name": "判定", "field": "verdict" },
          { "id": "out_detail", "name": "说明", "field": "detail" }
        ],
        "rules": [
          { "_id": "r-violation", "in_worst": "== \"violation\"", "out_verdict": "\"block\"", "out_detail": "\"日期逻辑矛盾\"" },
          { "_id": "r-pass", "in_worst": "== \"ok\"", "out_verdict": "\"pass\"", "out_detail": "\"日期逻辑正常\"" }
        ]
      }
    },
    { "id": "output", "type": "outputNode", "name": "Output" }
  ],
  "edges": [
    { "id": "e1", "sourceId": "input", "type": "edge", "targetId": "table" },
    { "id": "e2", "sourceId": "table", "type": "edge", "targetId": "output" }
  ]
}"#;

/// 数值修约校验：worst 为精度状态（ok/inconsistent）。inconsistent → block。
pub const PREFLIGHT_ROUNDING_JDM: &str = r#"{
  "nodes": [
    { "id": "input", "type": "inputNode", "name": "Input" },
    {
      "id": "table",
      "type": "decisionTableNode",
      "name": "数值修约校验",
      "content": {
        "hitPolicy": "first",
        "inputs": [ { "id": "in_worst", "name": "精度状态", "field": "worst" } ],
        "outputs": [
          { "id": "out_verdict", "name": "判定", "field": "verdict" },
          { "id": "out_detail", "name": "说明", "field": "detail" }
        ],
        "rules": [
          { "_id": "r-inconsistent", "in_worst": "== \"inconsistent\"", "out_verdict": "\"block\"", "out_detail": "\"同参数修约位数不一致\"" },
          { "_id": "r-pass", "in_worst": "== \"ok\"", "out_verdict": "\"pass\"", "out_detail": "\"修约位数一致\"" }
        ]
      }
    },
    { "id": "output", "type": "outputNode", "name": "Output" }
  ],
  "edges": [
    { "id": "e1", "sourceId": "input", "type": "edge", "targetId": "table" },
    { "id": "e2", "sourceId": "table", "type": "edge", "targetId": "output" }
  ]
}"#;

/// 时效性：worst 为声明标准的最差状态（ok/transitional/superseded/missing）。
/// 被替代（superseded）或不在库（missing，无法确认现行有效）→ block。
pub const PREFLIGHT_TIMELINESS_JDM: &str = r#"{
  "nodes": [
    { "id": "input", "type": "inputNode", "name": "Input" },
    {
      "id": "table",
      "type": "decisionTableNode",
      "name": "时效性判定",
      "content": {
        "hitPolicy": "first",
        "inputs": [ { "id": "in_worst", "name": "最差状态", "field": "worst" } ],
        "outputs": [
          { "id": "out_verdict", "name": "判定", "field": "verdict" },
          { "id": "out_detail", "name": "说明", "field": "detail" }
        ],
        "rules": [
          { "_id": "r-superseded", "in_worst": "== \"superseded\"", "out_verdict": "\"block\"", "out_detail": "\"引用标准已被替代\"" },
          { "_id": "r-missing", "in_worst": "== \"missing\"", "out_verdict": "\"block\"", "out_detail": "\"引用标准不在库，无法确认现行有效\"" },
          { "_id": "r-transitional", "in_worst": "== \"transitional\"", "out_verdict": "\"warn\"", "out_detail": "\"引用标准处于过渡期\"" },
          { "_id": "r-pass", "in_worst": "== \"ok\"", "out_verdict": "\"pass\"", "out_detail": "\"引用标准均现行有效\"" }
        ]
      }
    },
    { "id": "output", "type": "outputNode", "name": "Output" }
  ],
  "edges": [
    { "id": "e1", "sourceId": "input", "type": "edge", "targetId": "table" },
    { "id": "e2", "sourceId": "table", "type": "edge", "targetId": "output" }
  ]
}"#;

/// 跨指标逻辑校验：worst 为逻辑矛盾状态（ok/violation）。violation → block。
pub const PREFLIGHT_CROSS_INDICATOR_JDM: &str = r#"{
  "nodes": [
    { "id": "input", "type": "inputNode", "name": "Input" },
    {
      "id": "table",
      "type": "decisionTableNode",
      "name": "跨指标逻辑判定",
      "content": {
        "hitPolicy": "first",
        "inputs": [ { "id": "in_worst", "name": "逻辑状态", "field": "worst" } ],
        "outputs": [
          { "id": "out_verdict", "name": "判定", "field": "verdict" },
          { "id": "out_detail", "name": "说明", "field": "detail" }
        ],
        "rules": [
          { "_id": "r-violation", "in_worst": "== \"violation\"", "out_verdict": "\"block\"", "out_detail": "\"跨指标逻辑矛盾\"" },
          { "_id": "r-pass", "in_worst": "== \"ok\"", "out_verdict": "\"pass\"", "out_detail": "\"跨指标逻辑一致\"" }
        ]
      }
    },
    { "id": "output", "type": "outputNode", "name": "Output" }
  ],
  "edges": [
    { "id": "e1", "sourceId": "input", "type": "edge", "targetId": "table" },
    { "id": "e2", "sourceId": "table", "type": "edge", "targetId": "output" }
  ]
}"#;

pub mod features;
pub mod rules;

pub use features::*;
pub use rules::*;

/// 跑 P1 全部规则（zen 求值；单条求值失败 → pending，不阻塞其余规则）。
/// signature_ok：前端从 PDF 文本识别的签字状态（None=跳过签字特征）。
/// disabled_rules：被禁用的规则名集合（来自 settings.preflight_rules JSON）。
pub fn run_preflight(
    conn: &rusqlite::Connection,
    report_id: &str,
    signature_ok: Option<bool>,
    disabled_rules: &BTreeSet<String>,
) -> Result<Vec<PreflightResult>, String> {
    let mut out = Vec::new();
    for rule in P1_RULES {
        if disabled_rules.contains(rule) {
            continue;
        }
        let features = match rule {
            "completeness" => completeness_features(conn, report_id, signature_ok)?.0,
            "format" => format_features(conn, report_id)?.0,
            "timeliness" => timeliness_features(conn, report_id)?.0,
            "consistency" => consistency_features(conn, report_id)?.0,
            "rounding" => rounding_features(conn, report_id)?.0,
            "timelogic" => time_logic_features(conn, report_id)?.0,
            "delta" => delta_features(conn, report_id)?.0,
            "cross_indicator" => cross_indicator_features(conn, report_id)?.0,
            _ => continue,
        };
        let (status, detail) = match run_rule_zen(rule, &features) {
            Ok(v) => v,
            Err(e) => ("pending".to_string(), format!("zen 求值失败: {e}")),
        };
        out.push(PreflightResult {
            rule: rule.to_string(),
            severity: rule_severity(rule).to_string(),
            status,
            detail,
            source: rule_source(rule).to_string(),
        });
    }
    Ok(out)
}
// ---------------------------------------------------------------------------
// Tauri 命令
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

// ---- WP-4 抽取（壳 desktop-app/src/commands/preflight/mod.rs → impl）----
pub fn run_preflight_cmd_impl(
    db: &crate::db::DbState,
    report_id: String,
    signature_ok: Option<bool>,
) -> Result<Vec<PreflightResult>, String> {
    let state = db;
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

// ---- WP-4 抽取（壳 desktop-app/src/commands/preflight/mod.rs → impl）----
pub fn list_preflight_results_impl(
    db: &crate::db::DbState,
    report_id: String,
) -> Result<Vec<PreflightResult>, String> {
    let state = db;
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
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::schema::migrate(&conn).unwrap();
        conn
    }

    fn seed_report(conn: &rusqlite::Connection, id: &str, product: &str, declared: &str, mv: &str) {
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, declared_standards, pdf_path)
             VALUES (?1,'R-1',?2,?3,'')",
            rusqlite::params![id, product, declared],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, measured_values)
             VALUES ('i1',?1,'直流电阻',?2)",
            rusqlite::params![id, mv],
        )
        .unwrap();
    }

    const MV_OK: &str = r#"[{"param":"高压侧 1 A-0","unit":"Ω","value":"0.352"}]"#;
    const MV_BAD_UNIT: &str = r#"[{"param":"高压侧 1 A-0","unit":"Ω ","value":"0.352"}]"#;
    const MV_NONNUM: &str = r#"[{"param":"高压侧 1 A-0","unit":"Ω","value":"约0.35"}]"#;

    #[test]
    fn completeness_all_present() {
        let conn = tmp_db();
        seed_report(&conn, "r1", "主变", r#"["GB 50150-2016"]"#, MV_OK);
        let (missing, note) = completeness_features(&conn, "r1", None).unwrap();
        // 无 PDF → 签字跳过（不参与 block）
        assert_eq!(missing, "");
        assert!(note.contains("签字未校验"));
        let (status, _) = run_rule_zen("completeness", &missing).unwrap();
        assert_eq!(status, "pass");
    }

    #[test]
    fn completeness_missing_sample_blocks() {
        let conn = tmp_db();
        seed_report(&conn, "r1", "", r#"["GB 50150-2016"]"#, MV_OK);
        let (missing, _) = completeness_features(&conn, "r1", None).unwrap();
        assert_eq!(missing, "sample");
        let (status, _) = run_rule_zen("completeness", &missing).unwrap();
        assert_eq!(status, "block");
    }

    #[test]
    fn completeness_no_values_blocks() {
        let conn = tmp_db();
        seed_report(&conn, "r1", "主变", r#"["GB 50150-2016"]"#, "[]");
        let (missing, _) = completeness_features(&conn, "r1", None).unwrap();
        assert_eq!(missing, "values");
        let (status, _) = run_rule_zen("completeness", &missing).unwrap();
        assert_eq!(status, "block");
    }

    #[test]
    fn format_unit_space_warns() {
        let conn = tmp_db();
        seed_report(&conn, "r1", "主变", "[]", MV_BAD_UNIT);
        let (issue, detail) = format_features(&conn, "r1").unwrap();
        assert_eq!(issue, "unit_space");
        let (status, _) = run_rule_zen("format", &issue).unwrap();
        assert_eq!(status, "warn");
        assert!(detail.contains("单位空格 1 处"));
    }

    #[test]
    fn format_non_numeric_warns() {
        let conn = tmp_db();
        seed_report(&conn, "r1", "主变", "[]", MV_NONNUM);
        let (issue, _) = format_features(&conn, "r1").unwrap();
        assert_eq!(issue, "non_numeric");
        let (status, _) = run_rule_zen("format", &issue).unwrap();
        assert_eq!(status, "warn");
    }

    #[test]
    fn timeliness_superseded_blocks() {
        let conn = tmp_db();
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name, version_status, supersedes)
             VALUES ('s1','GB 2762-2017','食品中污染物','已替代','GB 2762-2025')",
            [],
        )
        .unwrap();
        seed_report(&conn, "r1", "样品", r#"["GB 2762-2017"]"#, MV_OK);
        let (worst, detail) = timeliness_features(&conn, "r1").unwrap();
        assert_eq!(worst, "superseded");
        let (status, _) = run_rule_zen("timeliness", &worst).unwrap();
        assert_eq!(status, "block");
        assert!(detail.contains("GB 2762-2025"));
    }

    #[test]
    fn timeliness_missing_blocks() {
        let conn = tmp_db();
        seed_report(&conn, "r1", "样品", r#"["GB 9999-2000"]"#, MV_OK);
        let (worst, _) = timeliness_features(&conn, "r1").unwrap();
        assert_eq!(worst, "missing");
        let (status, _) = run_rule_zen("timeliness", &worst).unwrap();
        assert_eq!(status, "block");
    }

    #[test]
    fn timeliness_current_passes() {
        let conn = tmp_db();
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name, version_status)
             VALUES ('s1','GB 50150-2016','交接试验','现行')",
            [],
        )
        .unwrap();
        seed_report(&conn, "r1", "主变", r#"["GB 50150-2016"]"#, MV_OK);
        let (worst, _) = timeliness_features(&conn, "r1").unwrap();
        assert_eq!(worst, "ok");
        let (status, _) = run_rule_zen("timeliness", &worst).unwrap();
        assert_eq!(status, "pass");
    }

    // ---- 「报告声明了 X」只能有一个判据（WP-09 · B1 第三份副本收敛）----
    // features.rs 原自带一份归一化（去空白 + 大写 + GBT→GB/T + 仅全等），注释却写「与
    // standardMatch.js 口径一致」。差异在**写法不同的声明**上：对齐侧认得前缀与全角，
    // 预检侧不认得 ⇒ 一个已废止/已替代的标准被判成 missing（"不在库"）而不是
    // superseded，真正该拦的那条被漏掉。下面两例在收敛前是红的。

    fn seed_superseded(conn: &rusqlite::Connection) {
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name, version_status, supersedes)
             VALUES ('s1','GB 2762-2017','食品中污染物限量','已替代','GB 2762-2025')",
            [],
        )
        .unwrap();
    }

    #[test]
    fn timeliness_prefix_form_declared_still_flags_superseded() {
        let conn = tmp_db();
        seed_superseded(&conn);
        // 同一标准的简写（漏年份）：对齐侧按前缀命中，预检侧此前判 missing
        seed_report(&conn, "r1", "样品", r#"["GB 2762"]"#, MV_OK);
        let (worst, _) = timeliness_features(&conn, "r1").unwrap();
        assert_eq!(worst, "superseded", "写法不同的声明必须与对齐侧同结论");
    }

    #[test]
    fn timeliness_fullwidth_declared_still_flags_superseded() {
        let conn = tmp_db();
        seed_superseded(&conn);
        seed_report(&conn, "r1", "样品", r#"["ＧＢ２７６２－２０１７"]"#, MV_OK);
        let (worst, _) = timeliness_features(&conn, "r1").unwrap();
        assert_eq!(worst, "superseded");
    }

    #[test]
    fn timeliness_short_declared_below_guard_stays_missing() {
        let conn = tmp_db();
        seed_superseded(&conn);
        // 短于 6 字符的号不认（与对齐侧 no_hit 的短码防线同口径）：不得为凑结论而放宽
        seed_report(&conn, "r1", "样品", r#"["GB 27"]"#, MV_OK);
        let (worst, _) = timeliness_features(&conn, "r1").unwrap();
        assert_eq!(worst, "missing");
    }

    #[test]
    fn run_preflight_full_report() {
        let conn = tmp_db();
        conn.execute(
            "INSERT INTO standards (standard_id, standard_no, standard_name, version_status)
             VALUES ('s1','GB 50150-2016','交接试验','现行')",
            [],
        )
        .unwrap();
        seed_report(&conn, "r1", "主变", r#"["GB 50150-2016"]"#, MV_OK);
        let disabled: BTreeSet<String> = BTreeSet::new();
        let results = run_preflight(&conn, "r1", None, &disabled).unwrap();
        assert_eq!(results.len(), 8);
        let by_rule = |r: &str| results.iter().find(|x| x.rule == r).unwrap();
        assert_eq!(by_rule("completeness").status, "pass");
        assert_eq!(by_rule("format").status, "pass");
        assert_eq!(by_rule("timeliness").status, "pass");
        assert_eq!(by_rule("consistency").status, "pass");
    }

    #[test]
    fn consistency_nd_with_value_blocks() {
        let conn = tmp_db();
        // 先建 report（FK 约束），再插带结论的 item
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, declared_standards, pdf_path)
             VALUES ('r1','R-1','主变','[]','')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, item_conclusion, measured_values)
             VALUES ('i1','r1','铅','未检出','[{\"param\":\"铅\",\"unit\":\"mg/kg\",\"value\":\"0.5\"}]')",
            [],
        )
        .unwrap();
        let (count, detail) = consistency_features(&conn, "r1").unwrap();
        assert_eq!(count, "contradiction");
        assert!(detail.contains("未检出"));
        let (status, _) = run_rule_zen("consistency", &count).unwrap();
        assert_eq!(status, "block");
    }

    #[test]
    fn consistency_no_conclusion_passes() {
        let conn = tmp_db();
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, declared_standards, pdf_path)
             VALUES ('r1','R-1','主变','[]','')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, item_conclusion, measured_values)
             VALUES ('i1','r1','铅',NULL,'[{\"param\":\"铅\",\"unit\":\"mg/kg\",\"value\":\"0.5\"}]')",
            [],
        )
        .unwrap();
        let (count, _) = consistency_features(&conn, "r1").unwrap();
        assert_eq!(count, "ok");
        let (status, _) = run_rule_zen("consistency", &count).unwrap();
        assert_eq!(status, "pass");
    }

    // ---- 规则 5：数值修约校验 ----

    #[test]
    fn rounding_consistent_passes() {
        let conn = tmp_db();
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, declared_standards, pdf_path)
             VALUES ('r1','R-1','主变','[]','')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, measured_values)
             VALUES ('i1','r1','直流电阻','[{\"param\":\"A-0\",\"unit\":\"Ω\",\"value\":\"0.352\"},{\"param\":\"B-0\",\"unit\":\"Ω\",\"value\":\"0.353\"},{\"param\":\"C-0\",\"unit\":\"Ω\",\"value\":\"0.355\"}]')",
            [],
        )
        .unwrap();
        let (worst, _) = rounding_features(&conn, "r1").unwrap();
        assert_eq!(worst, "ok");
        let (status, _) = run_rule_zen("rounding", &worst).unwrap();
        assert_eq!(status, "pass");
    }

    #[test]
    fn rounding_inconsistent_blocks() {
        let conn = tmp_db();
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, declared_standards, pdf_path)
             VALUES ('r1','R-1','主变','[]','')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, measured_values)
             VALUES ('i1','r1','直流电阻','[{\"param\":\"A-0\",\"unit\":\"Ω\",\"value\":\"0.352\"},{\"param\":\"B-0\",\"unit\":\"Ω\",\"value\":\"0.3533\"}]')",
            [],
        )
        .unwrap();
        let (worst, detail) = rounding_features(&conn, "r1").unwrap();
        assert_eq!(worst, "inconsistent");
        assert!(detail.contains("修约位数不一致"));
        let (status, _) = run_rule_zen("rounding", &worst).unwrap();
        assert_eq!(status, "block");
    }

    #[test]
    fn round_gb8170_basic() {
        assert!((round_gb8170(0.125, 2) - 0.12).abs() < 1e-9);
        assert!((round_gb8170(0.135, 2) - 0.14).abs() < 1e-9);
        assert!((round_gb8170(0.145, 2) - 0.14).abs() < 1e-9);
        assert!((round_gb8170(0.155, 2) - 0.16).abs() < 1e-9);
        assert!((round_gb8170(2.5, 0) - 2.0).abs() < 1e-9);
        assert!((round_gb8170(3.5, 0) - 4.0).abs() < 1e-9);
    }

    // ---- 规则 9：时间逻辑校验 ----

    #[test]
    fn timelogic_valid_dates_pass() {
        let conn = tmp_db();
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, declared_standards, pdf_path, test_date, received_date, report_date)
             VALUES ('r1','R-1','主变','[]','', '2024-03-15', '2024-03-10', '2024-03-20')",
            [],
        )
        .unwrap();
        let (worst, _) = time_logic_features(&conn, "r1").unwrap();
        assert_eq!(worst, "ok");
        let (status, _) = run_rule_zen("timelogic", &worst).unwrap();
        assert_eq!(status, "pass");
    }

    #[test]
    fn timelogic_test_before_received_blocks() {
        let conn = tmp_db();
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, declared_standards, pdf_path, test_date, received_date, report_date)
             VALUES ('r1','R-1','主变','[]','', '2024-03-10', '2024-03-15', '2024-03-20')",
            [],
        )
        .unwrap();
        let (worst, detail) = time_logic_features(&conn, "r1").unwrap();
        assert_eq!(worst, "violation");
        assert!(detail.contains("检测日"));
        let (status, _) = run_rule_zen("timelogic", &worst).unwrap();
        assert_eq!(status, "block");
    }

    #[test]
    fn timelogic_report_before_test_blocks() {
        let conn = tmp_db();
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, declared_standards, pdf_path, test_date, received_date, report_date)
             VALUES ('r1','R-1','主变','[]','', '2024-03-20', '2024-03-10', '2024-03-15')",
            [],
        )
        .unwrap();
        let (worst, detail) = time_logic_features(&conn, "r1").unwrap();
        assert_eq!(worst, "violation");
        assert!(detail.contains("报告日"));
    }

    #[test]
    fn timelogic_missing_dates_pass() {
        let conn = tmp_db();
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, declared_standards, pdf_path)
             VALUES ('r1','R-1','主变','[]','')",
            [],
        )
        .unwrap();
        let (worst, _) = time_logic_features(&conn, "r1").unwrap();
        assert_eq!(worst, "ok");
    }

    // ---- 规则 10：差值检查 ----

    #[test]
    fn delta_no_history_passes() {
        let conn = tmp_db();
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, product_model, declared_standards, pdf_path)
             VALUES ('r1','R-1','主变','SZ20','[]','')",
            [],
        )
        .unwrap();
        let (worst, _) = delta_features(&conn, "r1").unwrap();
        assert_eq!(worst, "ok");
    }

    #[test]
    fn delta_large_change_blocks() {
        let conn = tmp_db();
        // 历史报告
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, product_model, declared_standards, pdf_path)
             VALUES ('r0','R-0','主变','SZ20','[]','')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, measured_values)
             VALUES ('h1','r0','短路阻抗(%)','[{\"param\":\"短路阻抗\",\"unit\":\"%\",\"value\":\"16.0\"}]')",
            [],
        )
        .unwrap();
        // 当前报告（值变化 >20%）
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, product_model, declared_standards, pdf_path)
             VALUES ('r1','R-1','主变','SZ20','[]','')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, measured_values)
             VALUES ('c1','r1','短路阻抗(%)','[{\"param\":\"短路阻抗\",\"unit\":\"%\",\"value\":\"20.0\"}]')",
            [],
        )
        .unwrap();
        let (worst, detail) = delta_features(&conn, "r1").unwrap();
        assert_eq!(worst, "delta");
        assert!(detail.contains("偏差"));
        let (status, _) = run_rule_zen("delta", &worst).unwrap();
        assert_eq!(status, "block");
    }

    #[test]
    fn delta_small_change_passes() {
        let conn = tmp_db();
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, product_model, declared_standards, pdf_path)
             VALUES ('r0','R-0','主变','SZ20','[]','')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, measured_values)
             VALUES ('h1','r0','短路阻抗(%)','[{\"param\":\"短路阻抗\",\"unit\":\"%\",\"value\":\"16.0\"}]')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO reports (report_id, report_no, product_name, product_model, declared_standards, pdf_path)
             VALUES ('r1','R-1','主变','SZ20','[]','')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, measured_values)
             VALUES ('c1','r1','短路阻抗(%)','[{\"param\":\"短路阻抗\",\"unit\":\"%\",\"value\":\"16.5\"}]')",
            [],
        )
        .unwrap();
        let (worst, _) = delta_features(&conn, "r1").unwrap();
        assert_eq!(worst, "ok");
    }

    fn setup_domain_logic_test_db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE reports (report_id TEXT PRIMARY KEY, product_name TEXT, product_model TEXT,
             declared_standards TEXT, test_date TEXT, received_date TEXT, report_date TEXT, domain_id TEXT);
             CREATE TABLE report_items (item_id TEXT PRIMARY KEY, report_id TEXT, name TEXT,
             section_ref TEXT, page_no TEXT, test_method TEXT, item_conclusion TEXT,
             measured_values TEXT, table_data TEXT);
             CREATE TABLE domains (id TEXT PRIMARY KEY, name TEXT, description TEXT, created_at TEXT);
             CREATE TABLE domain_logic_rules (id TEXT PRIMARY KEY, domain_id TEXT, rule_name TEXT,
             description TEXT, check_type TEXT, check_config TEXT, severity TEXT, source TEXT,
             enabled INTEGER DEFAULT 1, created_at TEXT);
             INSERT INTO domains (id, name) VALUES ('d-power', '电力');
             INSERT INTO reports (report_id, product_name, domain_id) VALUES ('r1', '主变', 'd-power');",
        ).unwrap();
        conn
    }

    #[test]
    fn test_cross_indicator_ratio_pass() {
        let conn = setup_domain_logic_test_db();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, measured_values) VALUES
             ('i1','r1','高压侧绝缘电阻','[{\"param\":\"绝缘电阻(15s)\",\"value\":\"11.34\",\"unit\":\"GΩ\"},{\"param\":\"绝缘电阻(60s)\",\"value\":\"16.80\",\"unit\":\"GΩ\"},{\"param\":\"吸收比R60s/R15s\",\"value\":\"1.48\",\"unit\":null}]')",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO domain_logic_rules (id, domain_id, rule_name, check_type, check_config, enabled) VALUES
             ('t1','d-power','吸收比一致性','ratio_consistency',
              '{\"item_pattern\":\"*绝缘*\",\"numerator_param\":\"绝缘电阻(60s)\",\"denominator_param\":\"绝缘电阻(15s)\",\"ratio_param\":\"吸收比R60s/R15s\",\"tolerance\":0.05}', 1)",
            [],
        ).unwrap();
        let (worst, detail) = cross_indicator_features(&conn, "r1").unwrap();
        assert_eq!(worst, "ok", "应在容差内: {}", detail);
    }

    #[test]
    fn test_cross_indicator_ratio_violation() {
        let conn = setup_domain_logic_test_db();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, measured_values) VALUES
             ('i1','r1','高压侧绝缘电阻','[{\"param\":\"绝缘电阻(15s)\",\"value\":\"11.34\",\"unit\":\"GΩ\"},{\"param\":\"绝缘电阻(60s)\",\"value\":\"16.80\",\"unit\":\"GΩ\"},{\"param\":\"吸收比R60s/R15s\",\"value\":\"2.0\",\"unit\":null}]')",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO domain_logic_rules (id, domain_id, rule_name, check_type, check_config, enabled) VALUES
             ('t1','d-power','吸收比一致性','ratio_consistency',
              '{\"item_pattern\":\"*绝缘*\",\"numerator_param\":\"绝缘电阻(60s)\",\"denominator_param\":\"绝缘电阻(15s)\",\"ratio_param\":\"吸收比R60s/R15s\",\"tolerance\":0.05}', 1)",
            [],
        ).unwrap();
        let (worst, detail) = cross_indicator_features(&conn, "r1").unwrap();
        assert_eq!(worst, "violation", "应检出比值不一致: {}", detail);
    }

    #[test]
    fn test_cross_indicator_inequality_violation() {
        let conn = setup_domain_logic_test_db();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, measured_values) VALUES
             ('i1','r1','高压侧绝缘电阻','[{\"param\":\"绝缘电阻(15s)\",\"value\":\"16.80\",\"unit\":\"GΩ\"},{\"param\":\"绝缘电阻(60s)\",\"value\":\"11.34\",\"unit\":\"GΩ\"},{\"param\":\"吸收比R60s/R15s\",\"value\":\"0.8\",\"unit\":null}]')",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO domain_logic_rules (id, domain_id, rule_name, check_type, check_config, enabled) VALUES
             ('t1','d-power','吸收比下限','inequality',
              '{\"item_pattern\":\"*绝缘*\",\"param\":\"吸收比R60s/R15s\",\"operator\":\">=\",\"threshold\":1.0}', 1)",
            [],
        ).unwrap();
        let (worst, detail) = cross_indicator_features(&conn, "r1").unwrap();
        assert_eq!(worst, "violation", "吸收比<1应检出: {}", detail);
    }

    #[test]
    fn test_cross_indicator_balance_violation() {
        let conn = setup_domain_logic_test_db();
        conn.execute(
            "INSERT INTO report_items (item_id, report_id, name, measured_values) VALUES
             ('i1','r1','绕组直流电阻','[{\"param\":\"高压侧 1 A-0\",\"value\":\"0.3554\",\"unit\":\"Ω\"},{\"param\":\"高压侧 1 B-0\",\"value\":\"0.3533\",\"unit\":\"Ω\"},{\"param\":\"高压侧 1 C-0\",\"value\":\"0.3400\",\"unit\":\"Ω\"}]')",
            [],
        ).unwrap();
        conn.execute(
            "INSERT INTO domain_logic_rules (id, domain_id, rule_name, check_type, check_config, enabled) VALUES
             ('t1','d-power','三相平衡','balance',
              '{\"item_pattern\":\"*直流电阻*\",\"group_by\":\"phase\",\"threshold_pct\":2.0}', 1)",
            [],
        ).unwrap();
        let (worst, detail) = cross_indicator_features(&conn, "r1").unwrap();
        assert_eq!(worst, "violation", "三相偏差>2%应检出: {}", detail);
    }

    #[test]
    fn test_wildcard_match() {
        assert!(wildcard_match("*绝缘*", "高压对低压及地的绝缘电阻"));
        assert!(wildcard_match("*直流电阻*", "绕组连同套管的直流电阻"));
        assert!(!wildcard_match("*绝缘*", "绕组直流电阻"));
        assert!(wildcard_match("*", "任意文本"));
        assert!(wildcard_match("exact", "exact"));
        assert!(!wildcard_match("exact", "notexact"));
    }
}
