//! WP-05 整跑确定性核验 —— 同输入连跑 N 次，`matrix_rows` 逐行一致。
//!
//! 背景（`REMEDIATION_PLAN.md` §3.1 WP-05 ⑨）：节点级确定性已达标（temp=0 判定
//! 调用三次逐字节一致），但**整跑**（完整对齐流水线跑 3 次）需 Tauri 真机 + 真实
//! 报告，无法自动化。本模块提供**对比工具**：给定 N 个 alignment_id（同一输入跑
//! N 次产生），对比它们的 `matrix_rows` 是否逐行一致，把「肉眼对比 3 次矩阵」
//! 变成确定性核验。
//!
//! 诚实声明（红线 R-I8）：本工具只对比**已落库**的 matrix_rows，**不触发对齐**
//! （触发需 Tauri 命令 + 真实报告，见手工清单）。若 N 次不一致，WP-39 哈希链上线
//! 仍须继续等。`consistent=true` 表示「这 N 次落库的矩阵逐行一致」，是整跑核验的
//! **对比步骤**，不是「结论可复现」的自动证明。

use rusqlite::params;
use serde::Serialize;

/// 单行矩阵的对比值（与 `matrix_rows` 列一一对应）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MatrixRow {
    pub row_index: i64,
    pub standard: String,
    pub item: String,
    pub requirement_type: Option<String>,
    pub status: String,
    pub reason: Option<String>,
}

/// 单个 alignment 的矩阵（按 row_index 排序）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AlignmentMatrix {
    pub alignment_id: String,
    pub rows: Vec<MatrixRow>,
}

/// 某一行在各 alignment 间的差异（`values[i]` 对应 `matrices[i]`，None = 该 alignment 无此行）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RowDiff {
    /// 行位置（0 起；行数不一致时，多出的行也在此列出）
    pub row_index: i64,
    pub values: Vec<Option<MatrixRow>>,
}

/// 确定性核验报告。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeterminismReport {
    /// 参与对比的 alignment 及其矩阵（输入顺序）
    pub matrices: Vec<AlignmentMatrix>,
    /// 所有 alignment 行数是否相同
    pub same_row_count: bool,
    /// 逐行是否全部一致（行数相同 且 无字段差异）
    pub consistent: bool,
    /// 不一致的行（行数不同或某行字段不同）
    pub differences: Vec<RowDiff>,
}

/// 读单个 alignment 的 matrix_rows（按 row_index 排序）。
fn read_matrix(conn: &rusqlite::Connection, alignment_id: &str) -> Result<Vec<MatrixRow>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT row_index, standard, item, requirement_type, status, reason
             FROM matrix_rows WHERE alignment_id = ?1 ORDER BY row_index",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![alignment_id], |r| {
            Ok(MatrixRow {
                row_index: r.get::<_, i64>(0)?,
                standard: r.get::<_, String>(1)?,
                item: r.get::<_, String>(2)?,
                requirement_type: r.get::<_, Option<String>>(3)?,
                status: r.get::<_, String>(4)?,
                reason: r.get::<_, Option<String>>(5)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows)
}

/// 对比 N 个 alignment 的 matrix_rows 是否逐行一致。
pub fn compare_matrix_determinism_impl(
    conn: &rusqlite::Connection,
    alignment_ids: &[String],
) -> Result<DeterminismReport, String> {
    if alignment_ids.len() < 2 {
        return Err("至少需要 2 个 alignment_id 才能对比确定性".into());
    }

    let matrices: Vec<AlignmentMatrix> = alignment_ids
        .iter()
        .map(|id| {
            Ok(AlignmentMatrix {
                alignment_id: id.clone(),
                rows: read_matrix(conn, id)?,
            })
        })
        .collect::<Result<Vec<AlignmentMatrix>, String>>()
        .map_err(|e| e.to_string())?;

    // 行数是否相同
    let first_count = matrices[0].rows.len();
    let same_row_count = matrices.iter().all(|m| m.rows.len() == first_count);

    // 逐行对比（按位置对齐；行数不同时，多出的行 values 含 None，判为差异）
    let max_len = matrices.iter().map(|m| m.rows.len()).max().unwrap_or(0);
    let mut differences = Vec::new();
    for i in 0..max_len {
        let values: Vec<Option<MatrixRow>> =
            matrices.iter().map(|m| m.rows.get(i).cloned()).collect();
        let all_same = values.windows(2).all(|w| w[0] == w[1]);
        if !all_same {
            differences.push(RowDiff {
                row_index: i as i64,
                values,
            });
        }
    }

    let consistent = same_row_count && differences.is_empty();
    Ok(DeterminismReport {
        matrices,
        same_row_count,
        consistent,
        differences,
    })
}

/// WP-05 整跑确定性核验命令：对比 N 个 alignment 的 matrix_rows 是否逐行一致。
///
/// 诚实声明（R-I8）：只对比已落库矩阵，不触发对齐；`consistent=true` 是整跑核验的
/// **对比步骤**，不是「结论可复现」的自动证明。
#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::migrate;
    use rusqlite::Connection;

    fn setup() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();
        conn
    }

    /// 建最小会话 + 指定矩阵行（FK：reports → sessions → matrix_rows）。
    fn seed(conn: &Connection, alignment_id: &str, rows: &[(i64, &str, &str, &str)]) {
        conn.execute(
            "INSERT OR IGNORE INTO reports (report_id, report_no) VALUES ('r1', 'RPT-1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (alignment_id, report_id, status) VALUES (?1, 'r1', 'completed')",
            [alignment_id],
        )
        .unwrap();
        for &(row_index, standard, item, status) in rows {
            conn.execute(
                "INSERT INTO matrix_rows (alignment_id, row_index, standard, item, status)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![alignment_id, row_index, standard, item, status],
            )
            .unwrap();
        }
    }

    #[test]
    fn identical_matrices_are_consistent() {
        let conn = setup();
        let rows = [
            (0i64, "GB/T 1", "绝缘电阻", "pass"),
            (1, "GB/T 1", "直流电阻", "fail"),
        ];
        seed(&conn, "a1", &rows);
        seed(&conn, "a2", &rows);
        seed(&conn, "a3", &rows);
        let report =
            compare_matrix_determinism_impl(&conn, &["a1".into(), "a2".into(), "a3".into()])
                .unwrap();
        assert!(report.same_row_count);
        assert!(report.consistent);
        assert!(report.differences.is_empty());
    }

    #[test]
    fn differing_status_is_detected() {
        let conn = setup();
        seed(&conn, "a1", &[(0, "GB/T 1", "绝缘电阻", "pass")]);
        seed(&conn, "a2", &[(0, "GB/T 1", "绝缘电阻", "fail")]);
        let report = compare_matrix_determinism_impl(&conn, &["a1".into(), "a2".into()]).unwrap();
        assert!(!report.consistent);
        assert_eq!(report.differences.len(), 1);
        assert_eq!(report.differences[0].row_index, 0);
    }

    #[test]
    fn differing_row_count_is_detected() {
        let conn = setup();
        seed(&conn, "a1", &[(0, "GB/T 1", "绝缘电阻", "pass")]);
        seed(
            &conn,
            "a2",
            &[
                (0, "GB/T 1", "绝缘电阻", "pass"),
                (1, "GB/T 1", "直流电阻", "pass"),
            ],
        );
        let report = compare_matrix_determinism_impl(&conn, &["a1".into(), "a2".into()]).unwrap();
        assert!(!report.same_row_count);
        assert!(!report.consistent);
        assert_eq!(report.differences.len(), 1);
        assert_eq!(report.differences[0].row_index, 1);
        assert!(report.differences[0].values[0].is_none());
        assert!(report.differences[0].values[1].is_some());
    }

    #[test]
    fn missing_alignment_counts_as_empty() {
        let conn = setup();
        seed(&conn, "a1", &[(0, "GB/T 1", "绝缘电阻", "pass")]);
        let report = compare_matrix_determinism_impl(&conn, &["a1".into(), "a2".into()]).unwrap();
        assert!(!report.same_row_count);
        assert!(!report.consistent);
    }

    #[test]
    fn fewer_than_two_ids_is_error() {
        let conn = setup();
        assert!(compare_matrix_determinism_impl(&conn, &["a1".into()]).is_err());
        assert!(compare_matrix_determinism_impl(&conn, &[]).is_err());
    }
}
