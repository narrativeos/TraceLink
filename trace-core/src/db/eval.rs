// ============================================================================
// P2 LLM 判定评测：ground truth 标注 + 判定质量指标
// ----------------------------------------------------------------------------
// eval_labels 表存人工标注（expected_status = 这条款应该是什么灯）。
// compute_eval_metrics 从「标注 vs 实际判定」计算 Precision/Recall/假红率，
// 度量 LLM 判定质量（现有 golden 只覆盖确定性预筛，不覆盖 LLM 判定）。
// 以「红」为阳性类：红 = 有问题需关注，假红（FP）= 不该红却判红。
// ============================================================================
use rusqlite::Connection;
use serde_json::{json, Value};

/// LLM 判定质量指标（以「红」为阳性类）。
#[derive(Debug, Clone, PartialEq)]
pub struct EvalMetrics {
    pub labeled: usize,
    pub true_positives: usize,  // 标注红 + 实际红
    pub false_positives: usize, // 标注非红 + 实际红（假红）
    pub false_negatives: usize, // 标注红 + 实际非红（漏红）
    pub true_negatives: usize,  // 标注非红 + 实际非红
    pub precision: f64,         // TP / (TP + FP)：判红的准确性
    pub recall: f64,            // TP / (TP + FN)：真红的召回
    pub false_red_rate: f64,    // FP / (FP + TN)：非红里被误判红的比例
}

impl EvalMetrics {
    pub fn to_json(&self) -> Value {
        json!({
            "labeled": self.labeled,
            "true_positives": self.true_positives,
            "false_positives": self.false_positives,
            "false_negatives": self.false_negatives,
            "true_negatives": self.true_negatives,
            "precision": self.precision,
            "recall": self.recall,
            "false_red_rate": self.false_red_rate,
        })
    }
}

/// 从「标注 vs 实际判定」三元组计算指标（纯函数，可单测）。
/// pairs: (clause_key, expected_status, actual_status)，status ∈ red/yellow/green/gray。
pub fn compute_eval_metrics(pairs: &[(String, &str, &str)]) -> EvalMetrics {
    let (mut tp, mut fp, mut fn_, mut tn) = (0usize, 0usize, 0usize, 0usize);
    for (_, expected, actual) in pairs {
        let exp_red = *expected == "red";
        let act_red = *actual == "red";
        if exp_red && act_red {
            tp += 1;
        } else if !exp_red && act_red {
            fp += 1;
        } else if exp_red && !act_red {
            fn_ += 1;
        } else {
            tn += 1;
        }
    }
    let precision = if tp + fp > 0 {
        tp as f64 / (tp + fp) as f64
    } else {
        0.0
    };
    let recall = if tp + fn_ > 0 {
        tp as f64 / (tp + fn_) as f64
    } else {
        0.0
    };
    let false_red_rate = if fp + tn > 0 {
        fp as f64 / (fp + tn) as f64
    } else {
        0.0
    };
    EvalMetrics {
        labeled: tp + fp + fn_ + tn,
        true_positives: tp,
        false_positives: fp,
        false_negatives: fn_,
        true_negatives: tn,
        precision,
        recall,
        false_red_rate,
    }
}

/// 从 matrix_rows.item 提取 clause_id。
///
/// ⚠️ 跨模块契约：依赖 `alignment/matrix.rs` 生成的 item 格式 `"{name} ({clause_id})"`
/// —— clause_id 恒在**末尾括号**内，故用 rfind 取最后一对括号（name 含括号也不影响）。
/// 若 matrix.rs 改动 item 格式（clause_id 不再在末尾），本函数会**静默**匹配不到
/// （不报错，只是评测对齐落空），须同步修改此处。
fn clause_id_from_item(item: &str) -> Option<&str> {
    let start = item.rfind('(')?;
    let end = item.rfind(')')?;
    if end > start {
        Some(&item[start + 1..end])
    } else {
        None
    }
}

/// 写入/更新一条标注（upsert，同 alignment+standard+clause 覆盖）。
#[allow(clippy::too_many_arguments)]
pub fn add_eval_label(
    conn: &Connection,
    alignment_id: &str,
    standard_no: &str,
    clause_id: &str,
    expected_status: Option<&str>,
    expected_match: Option<bool>,
    labeler: Option<&str>,
    note: Option<&str>,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO eval_labels (alignment_id, standard_no, clause_id, expected_status, expected_match, labeler, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(alignment_id, standard_no, clause_id) DO UPDATE SET
            expected_status = excluded.expected_status,
            expected_match = excluded.expected_match,
            labeler = excluded.labeler,
            note = excluded.note,
            labeled_at = datetime('now')",
        rusqlite::params![
            alignment_id,
            standard_no,
            clause_id,
            expected_status,
            expected_match.map(|b| b as i32),
            labeler,
            note,
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 列出某会话的全部标注。
pub fn list_eval_labels(conn: &Connection, alignment_id: &str) -> Result<Vec<Value>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT standard_no, clause_id, expected_status, expected_match, labeler, labeled_at, note
             FROM eval_labels WHERE alignment_id = ?1 ORDER BY standard_no, clause_id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![alignment_id], |r| {
            Ok(json!({
                "standard_no": r.get::<_, String>(0)?,
                "clause_id": r.get::<_, String>(1)?,
                "expected_status": r.get::<_, Option<String>>(2)?,
                "expected_match": r.get::<_, Option<i32>>(3)?.map(|v| v != 0),
                "labeler": r.get::<_, Option<String>>(4)?,
                "labeled_at": r.get::<_, String>(5)?,
                "note": r.get::<_, Option<String>>(6)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// 对齐 eval_labels + matrix_rows → 判定三元组 → 计算指标。
/// 只统计「有 expected_status 标注 且 matrix_rows 有对应 (standard, clause_id) 行」的条款。
pub fn compute_session_eval_metrics(
    conn: &Connection,
    alignment_id: &str,
) -> Result<EvalMetrics, String> {
    let labels = list_eval_labels(conn, alignment_id)?;
    let mut stmt = conn
        .prepare("SELECT standard, item, status FROM matrix_rows WHERE alignment_id = ?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![alignment_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let mut pairs: Vec<(String, &str, &str)> = Vec::new();
    for l in &labels {
        let expected = match l.get("expected_status").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => continue, // 未标注 expected_status 的跳过
        };
        let std_no = l["standard_no"].as_str().unwrap_or("");
        let clause_id = l["clause_id"].as_str().unwrap_or("");
        for (std, item, status) in &rows {
            if std == std_no && clause_id_from_item(item) == Some(clause_id) {
                pairs.push((format!("{std_no}#{clause_id}"), expected, status.as_str()));
                break;
            }
        }
    }
    Ok(compute_eval_metrics(&pairs))
}

// ============================================================================
// Tauri 命令包装（前端标注 + 读取指标）
// ============================================================================

/// 写入/更新一条 ground truth 标注。
/// 列出某会话的全部标注。
/// 计算某会话的 LLM 判定质量指标（对齐标注 + matrix_rows）。
// ---- WP-4 抽取（壳 desktop-app/src/commands/db/eval.rs → impl）----
#[allow(clippy::too_many_arguments)]
pub fn add_eval_label_cmd_impl(
    db: &crate::db::DbState,
    alignment_id: String,
    standard_no: String,
    clause_id: String,
    expected_status: Option<String>,
    expected_match: Option<bool>,
    labeler: Option<String>,
    note: Option<String>,
) -> Result<(), String> {
    let guard = db.lock();
    let conn: &Connection = &guard;
    add_eval_label(
        conn,
        &alignment_id,
        &standard_no,
        &clause_id,
        expected_status.as_deref(),
        expected_match,
        labeler.as_deref(),
        note.as_deref(),
    )
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/eval.rs → impl）----
pub fn list_eval_labels_cmd_impl(
    db: &crate::db::DbState,
    alignment_id: String,
) -> Result<Vec<Value>, String> {
    let guard = db.lock();
    let conn: &Connection = &guard;
    list_eval_labels(conn, &alignment_id)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/eval.rs → impl）----
pub fn compute_session_eval_metrics_cmd_impl(
    db: &crate::db::DbState,
    alignment_id: String,
) -> Result<Value, String> {
    let guard = db.lock();
    let conn: &Connection = &guard;
    let m = compute_session_eval_metrics(conn, &alignment_id)?;
    Ok(m.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::migrate;

    fn setup() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn
    }

    fn seed_session(conn: &Connection, alignment_id: &str) {
        conn.execute(
            "INSERT INTO reports (report_id, report_no) VALUES ('r1', 'RPT-1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status) VALUES (?1, 'r1', 'completed')",
            [alignment_id],
        )
        .unwrap();
    }

    #[test]
    fn metrics_all_correct() {
        let pairs = vec![
            ("a#1".to_string(), "red", "red"),
            ("a#2".to_string(), "red", "red"),
            ("a#3".to_string(), "green", "green"),
            ("a#4".to_string(), "green", "green"),
        ];
        let m = compute_eval_metrics(&pairs);
        assert_eq!(m.labeled, 4);
        assert_eq!(m.true_positives, 2);
        assert_eq!(m.true_negatives, 2);
        assert_eq!(m.precision, 1.0);
        assert_eq!(m.recall, 1.0);
        assert_eq!(m.false_red_rate, 0.0);
    }

    #[test]
    fn metrics_false_red_and_missed_red() {
        let pairs = vec![
            ("a#1".to_string(), "green", "red"),   // FP 假红
            ("a#2".to_string(), "red", "green"),   // FN 漏红
            ("a#3".to_string(), "red", "red"),     // TP
            ("a#4".to_string(), "green", "green"), // TN
        ];
        let m = compute_eval_metrics(&pairs);
        assert_eq!(m.true_positives, 1);
        assert_eq!(m.false_positives, 1);
        assert_eq!(m.false_negatives, 1);
        assert_eq!(m.true_negatives, 1);
        assert_eq!(m.precision, 0.5);
        assert_eq!(m.recall, 0.5);
        assert_eq!(m.false_red_rate, 0.5);
    }

    #[test]
    fn metrics_empty() {
        let m = compute_eval_metrics(&[]);
        assert_eq!(m.labeled, 0);
        assert_eq!(m.precision, 0.0);
        assert_eq!(m.recall, 0.0);
        assert_eq!(m.false_red_rate, 0.0);
    }

    #[test]
    fn clause_id_from_item_parses() {
        assert_eq!(clause_id_from_item("绝缘电阻 (15.0.4)"), Some("15.0.4"));
        assert_eq!(clause_id_from_item("封面 (A-01)"), Some("A-01"));
        assert_eq!(clause_id_from_item("无括号"), None);
    }

    #[test]
    fn seed_labels_end_to_end() {
        let conn = setup();
        seed_session(&conn, "a1");
        conn.execute(
            "INSERT INTO matrix_rows (alignment_id, row_index, standard, item, status)
             VALUES ('a1', 0, 'GB/T 1', '绝缘电阻 (15.0.4)', 'red'),
                    ('a1', 1, 'GB/T 1', '温度 (5.2)', 'green')",
            [],
        )
        .unwrap();
        add_eval_label(
            &conn,
            "a1",
            "GB/T 1",
            "15.0.4",
            Some("red"),
            Some(true),
            Some("seed"),
            None,
        )
        .unwrap();
        add_eval_label(
            &conn,
            "a1",
            "GB/T 1",
            "5.2",
            Some("green"),
            Some(true),
            Some("seed"),
            None,
        )
        .unwrap();
        let m = compute_session_eval_metrics(&conn, "a1").unwrap();
        assert_eq!(m.labeled, 2);
        assert_eq!(m.true_positives, 1);
        assert_eq!(m.true_negatives, 1);
        assert_eq!(m.precision, 1.0);
        assert_eq!(m.recall, 1.0);
        assert_eq!(m.false_red_rate, 0.0);

        // 改 5.2 标注为 red（实际绿）→ 变 FN（漏红），recall 降
        add_eval_label(
            &conn,
            "a1",
            "GB/T 1",
            "5.2",
            Some("red"),
            Some(true),
            Some("seed"),
            None,
        )
        .unwrap();
        let m = compute_session_eval_metrics(&conn, "a1").unwrap();
        assert_eq!(m.true_positives, 1);
        assert_eq!(m.false_negatives, 1);
        assert_eq!(m.recall, 0.5);
    }

    #[test]
    fn add_label_upsert() {
        let conn = setup();
        seed_session(&conn, "a1");
        add_eval_label(
            &conn,
            "a1",
            "GB/T 1",
            "5.2",
            Some("green"),
            None,
            Some("u1"),
            None,
        )
        .unwrap();
        add_eval_label(
            &conn,
            "a1",
            "GB/T 1",
            "5.2",
            Some("red"),
            None,
            Some("u2"),
            Some("改判"),
        )
        .unwrap();
        let labels = list_eval_labels(&conn, "a1").unwrap();
        assert_eq!(labels.len(), 1); // upsert 不重复
        assert_eq!(labels[0]["expected_status"], "red");
        assert_eq!(labels[0]["labeler"], "u2");
        assert_eq!(labels[0]["note"], "改判");
    }
}
