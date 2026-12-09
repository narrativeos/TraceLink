// ============================================================================
// 检查点认证修正（CHECKPOINT_PANEL_DESIGN 切片 4）
// ----------------------------------------------------------------------------
// 人工修正过的检查点条目存放在 checkpoints 表（checkpoint_ns="check_plan_edits"，
// thread_id=标准号，checkpoint_id="{clause_id}#{check_id}"，免迁移）。
// 实例化语义：verification 阶段每个 plan（模板 / LLM 解读）组装完成后叠加
// 认证条目——**已认证条目优先于模板与 LLM 解读**；解读错误从「每次对齐重新犯」
// 变成「一次人工修正、长期生效」。
// 写入路径（含 audit_log 埋点）见 db/check_plan_edits.rs。
// ============================================================================
use std::collections::HashMap;

use rusqlite::Connection;
use serde_json::{json, Value};

pub const EDITS_NS: &str = "check_plan_edits";

/// 某标准的认证修正表："{clause_id}#{check_id}" → edit JSON
pub fn load_edits(conn: &Connection, standard_no: &str) -> HashMap<String, Value> {
    let mut out = HashMap::new();
    if standard_no.is_empty() {
        return out;
    }
    let mut stmt = match conn.prepare(
        "SELECT checkpoint_id, \"values\" FROM checkpoints WHERE checkpoint_ns = ?1 AND thread_id = ?2",
    ) {
        Ok(s) => s,
        Err(_) => return out,
    };
    let rows = stmt.query_map(rusqlite::params![EDITS_NS, standard_no], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    });
    if let Ok(rows) = rows {
        for row in rows.flatten() {
            if let Ok(v) = serde_json::from_str::<Value>(&row.1) {
                out.insert(row.0, v);
            }
        }
    }
    out
}

/// plan 的 standard_ref（"{standard_no} {clause_id}"）→ clause_id（去前缀，兜底取尾段）
fn clause_id_from_ref(standard_no: &str, standard_ref: &str) -> String {
    let rest = standard_ref
        .strip_prefix(standard_no)
        .map(str::trim)
        .unwrap_or(standard_ref);
    if !rest.is_empty() && rest != standard_ref {
        return rest.to_string();
    }
    standard_ref
        .split_whitespace()
        .next_back()
        .unwrap_or("")
        .to_string()
}

/// 把该标准的认证条目叠加到实例化 plan（就地覆盖对应 checks 条目）。
/// 仅按 edit 中**存在的键**覆盖（limit_text / spec / check_type），
/// 并给命中的 check 打上 certified / certified_at；返回应用的条目数。
pub fn apply_edits(conn: &Connection, standard: &Value, plan: &mut Value) -> usize {
    let standard_no = standard
        .get("standard_no")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let edits = load_edits(conn, &standard_no);
    if edits.is_empty() {
        return 0;
    }
    let clause_id = plan
        .get("standard_ref")
        .and_then(|v| v.as_str())
        .map(|r| clause_id_from_ref(&standard_no, r))
        .unwrap_or_default();
    if clause_id.is_empty() {
        return 0;
    }
    let mut applied = 0usize;
    if let Some(checks) = plan.get_mut("checks").and_then(|v| v.as_array_mut()) {
        for c in checks.iter_mut() {
            let cid = c.get("id").and_then(|v| v.as_str()).unwrap_or("");
            if cid.is_empty() {
                continue;
            }
            let Some(ed) = edits.get(&format!("{clause_id}#{cid}")) else {
                continue;
            };
            let Some(edo) = ed.as_object() else { continue };
            let Some(obj) = c.as_object_mut() else {
                continue;
            };
            for k in ["limit_text", "spec", "check_type"] {
                if let Some(v) = edo.get(k) {
                    obj.insert(k.to_string(), v.clone());
                }
            }
            obj.insert("certified".into(), json!(true));
            if let Some(t) = edo.get("certified_at") {
                obj.insert("certified_at".into(), t.clone());
            }
            applied += 1;
        }
    }
    if applied > 0 {
        if let Some(obj) = plan.as_object_mut() {
            obj.insert("_certified_applied".into(), json!(applied));
        }
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn conn_with(standard_no: &str, checkpoint_id: &str, values: &Value) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE checkpoints (
                thread_id TEXT NOT NULL,
                checkpoint_ns TEXT NOT NULL DEFAULT '',
                checkpoint_id TEXT NOT NULL,
                parent_id TEXT,
                \"values\" TEXT NOT NULL,
                pending_writes TEXT,
                metadata TEXT,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                PRIMARY KEY (thread_id, checkpoint_ns, checkpoint_id)
            )",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO checkpoints (thread_id, checkpoint_ns, checkpoint_id, \"values\") VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![standard_no, EDITS_NS, checkpoint_id, values.to_string()],
        )
        .unwrap();
        conn
    }

    fn std1() -> Value {
        json!({ "standard_no": "GB1" })
    }

    fn plan1() -> Value {
        json!({
            "mapping_key": "s1#8.0.1",
            "standard_ref": "GB1 8.0.1",
            "plan_confidence": "medium",
            "checks": [
                { "id": "CK-01", "check_type": "限值比对", "limit_text": "不应小于100MΩ",
                  "spec": { "op": "ge", "value": 100, "unit": "MΩ" }, "executor": "code" },
                { "id": "CK-02", "check_type": "方法检查", "limit_text": "应使用电桥法",
                  "spec": null, "executor": "llm" }
            ]
        })
    }

    #[test]
    fn certified_edit_overrides_llm_reading() {
        let conn = conn_with(
            "GB1",
            "8.0.1#CK-02",
            &json!({ "limit_text": "应使用双臂电桥法", "certified_at": "2026-12-01T00:00:00+00:00" }),
        );
        let mut plan = plan1();
        let n = apply_edits(&conn, &std1(), &mut plan);
        assert_eq!(n, 1);
        let c2 = &plan["checks"][1];
        assert_eq!(c2["limit_text"], "应使用双臂电桥法");
        assert_eq!(c2["certified"], true);
        assert_eq!(c2["certified_at"], "2026-12-01T00:00:00+00:00");
        // 未命中的条目原样
        assert_eq!(plan["checks"][0]["limit_text"], "不应小于100MΩ");
        assert_eq!(plan["_certified_applied"], 1);
    }

    #[test]
    fn edit_can_replace_spec() {
        let conn = conn_with(
            "GB1",
            "8.0.1#CK-01",
            &json!({ "spec": { "op": "ge", "value": 300, "unit": "MΩ" } }),
        );
        let mut plan = plan1();
        assert_eq!(apply_edits(&conn, &std1(), &mut plan), 1);
        assert_eq!(plan["checks"][0]["spec"]["value"], 300);
    }

    #[test]
    fn no_edits_leaves_plan_untouched() {
        let conn = conn_with("GB2", "9.9#CK-01", &json!({ "limit_text": "x" }));
        let mut plan = plan1();
        let before = plan.clone();
        assert_eq!(apply_edits(&conn, &std1(), &mut plan), 0);
        assert_eq!(plan, before);
    }

    #[test]
    fn clause_ref_without_prefix_falls_back_to_tail() {
        assert_eq!(clause_id_from_ref("GB1", "GB1 8.0.1"), "8.0.1");
        assert_eq!(clause_id_from_ref("GB1", "GB/T 1 8.0.2"), "8.0.2");
        assert_eq!(clause_id_from_ref("GB1", ""), "");
    }
}
