use super::*;
use serde::{Deserialize, Serialize};

/// 查询本体变更溯源历史（M4 P1）：按 target_type + target_ref 查，时间倒序
pub fn list_ontology_provenance_impl(
    conn: &rusqlite::Connection,
    target_type: &str,
    target_ref: &str,
) -> Result<Vec<OntologyProvenance>, String> {
    let mut stmt = conn
        .prepare("SELECT id, target_type, target_ref, action, actor, note, snapshot, created_at FROM ontology_provenance WHERE target_type = ?1 AND target_ref = ?2 ORDER BY created_at DESC, id DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![target_type, target_ref], |r| {
            Ok(OntologyProvenance {
                id: r.get(0)?,
                target_type: r.get(1)?,
                target_ref: r.get(2)?,
                action: r.get(3)?,
                actor: r.get(4)?,
                note: r.get(5)?,
                snapshot: r.get(6)?,
                created_at: Some(r.get(7)?),
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

// ---- 复核反馈沉淀（A2 方向1）：带溯源的概念关系边 + 独立溯源表 ----
// 设计原则（不合并概念）：不碰 ontology_concepts.aliases（无条件等价合并，"主变"会被永久焊死到"主变压器"）；
// 确认映射按标引现状分情况沉淀：A 已有共同概念 / B 建边（走粗 scope+置信度）/ C 补标引（走细）；驳回只记溯源（负样本）。

/// 复核反馈沉淀结果（前端 toast 提示用）
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ReviewFeedbackResult {
    pub provenance_id: String,
    /// already_linked / concept_link / item_onto / clause_onto / none
    pub action_taken: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_to: Option<String>,
    pub annotations: Vec<String>,
}

/// 复核反馈沉淀（A2 方向1）：确认/驳回映射时，沉淀带溯源的概念关系/标引。
/// 全程事务，保证建边/补标引/写溯源原子性。provenance_id 用 SQLite randomblob 生成（避免引入 uuid 依赖）。
#[allow(clippy::too_many_arguments)]
pub fn save_review_feedback_impl(
    conn: &mut rusqlite::Connection,
    alignment_id: &str,
    standard_id: &str,
    clause_id: &str,
    report_id: Option<&str>,
    item_id: &str,
    action: &str,
    reviewer: Option<&str>,
    note: Option<&str>,
) -> Result<ReviewFeedbackResult, String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let provenance_id: String = tx
        .query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;

    let mut action_taken = "none".to_string();
    let mut link_from: Option<String> = None;
    let mut link_to: Option<String> = None;
    let mut annotations: Vec<String> = Vec::new();

    if action == "confirm" {
        // 读条款标引概念集 C1（走细：standard_id + clause_id）
        let c1: Vec<String> = {
            let mut stmt = tx
                .prepare("SELECT concept_id FROM clause_ontology WHERE standard_id = ?1 AND clause_id = ?2")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(rusqlite::params![standard_id, clause_id], |r| {
                    r.get::<_, String>(0)
                })
                .map_err(|e| e.to_string())?;
            rows.filter_map(|r| r.ok()).collect()
        };
        // 读项标引概念集 C2（走细：item_id）
        let c2: Vec<String> = {
            let mut stmt = tx
                .prepare("SELECT concept_id FROM item_ontology WHERE item_id = ?1")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(rusqlite::params![item_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?;
            rows.filter_map(|r| r.ok()).collect()
        };

        // 情况 A：已有共同概念 → 无需沉淀（concept 路本就能命中）
        let has_common = c1.iter().any(|c| c2.iter().any(|x| x == c));
        if has_common {
            action_taken = "already_linked".to_string();
        } else if !c1.is_empty() && !c2.is_empty() {
            // 情况 B：两边标引不同概念 → 建边（走粗 scope，conf=1.0，不合并）
            // scope 升级（v2）：已有 global 边 / 已有其他标准确认 → 升级为 global（跨标准通用）
            let from = c1[0].clone();
            let to = c2[0].clone();
            let has_global: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM review_concept_links WHERE from_concept_id=?1 AND to_concept_id=?2 AND relation='related_to' AND scope='global'",
                    rusqlite::params![from, to], |r| r.get(0)
                )
                .map_err(|e| e.to_string())?;
            let has_other: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM review_concept_links WHERE from_concept_id=?1 AND to_concept_id=?2 AND relation='related_to' AND scope NOT IN ('global', ?3)",
                    rusqlite::params![from, to, standard_id], |r| r.get(0)
                )
                .map_err(|e| e.to_string())?;
            let scope: String = if has_global > 0 || has_other > 0 {
                "global".to_string()
            } else {
                standard_id.to_string()
            };
            if scope == "global" && has_global == 0 {
                // 升级为 global：删除所有非 global 边（当前 + 其他标准），统一为 global
                tx.execute(
                    "DELETE FROM review_concept_links WHERE from_concept_id=?1 AND to_concept_id=?2 AND relation='related_to' AND scope != 'global'",
                    rusqlite::params![from, to],
                )
                .map_err(|e| e.to_string())?;
            }
            tx.execute(
                "INSERT OR IGNORE INTO review_concept_links (from_concept_id, to_concept_id, relation, scope, confidence, provenance_id)
                 VALUES (?1, ?2, 'related_to', ?3, 1.0, ?4)",
                rusqlite::params![from, to, scope, provenance_id],
            )
            .map_err(|e| e.to_string())?;
            action_taken = if scope == "global" {
                "concept_link_global".to_string()
            } else {
                "concept_link".to_string()
            };
            link_from = Some(from.clone());
            link_to = Some(to.clone());
        } else if !c1.is_empty() && c2.is_empty() {
            // 情况 C：项未标引 → 补项标引到条款概念（走细 item_id 级）
            let c = c1[0].clone();
            tx.execute(
                "INSERT OR IGNORE INTO item_ontology (item_id, concept_id, property_id, relation) VALUES (?1, ?2, '', 'measures')",
                rusqlite::params![item_id, c],
            )
            .map_err(|e| e.to_string())?;
            action_taken = "item_onto".to_string();
            annotations.push(c);
        } else if c1.is_empty() && !c2.is_empty() {
            // 情况 C：条款未标引 → 补条款标引到项概念（走细 clause_id 级）
            let c = c2[0].clone();
            tx.execute(
                "INSERT OR IGNORE INTO clause_ontology (standard_id, clause_id, concept_id, property_id, relation) VALUES (?1, ?2, ?3, '', 'applies_to')",
                rusqlite::params![standard_id, clause_id, c],
            )
            .map_err(|e| e.to_string())?;
            action_taken = "clause_onto".to_string();
            annotations.push(c);
        }
        // 两边都空：action_taken 保持 "none"（无概念锚点，仅记溯源）
    }

    // 写溯源（confirm + reject 都写）
    let target_ref = match (&link_from, &link_to) {
        (Some(f), Some(t)) => format!("{}->{}", f, t),
        _ => annotations.first().cloned().unwrap_or_default(),
    };
    tx.execute(
        "INSERT INTO review_provenance (id, alignment_id, standard_id, clause_id, report_id, item_id, action, target_type, target_ref, reviewer, note, confidence)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        rusqlite::params![
            provenance_id, alignment_id, standard_id, clause_id, report_id, item_id,
            action, action_taken, target_ref, reviewer, note, 1.0
        ],
    )
    .map_err(|e| e.to_string())?;

    tx.commit().map_err(|e| e.to_string())?;

    Ok(ReviewFeedbackResult {
        provenance_id,
        action_taken,
        link_from,
        link_to,
        annotations,
    })
}

/// 复核沉淀的概念关系边（匹配时加载，scope 过滤：global + 当前 standard_id）
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ReviewConceptLink {
    pub from_concept_id: String,
    pub to_concept_id: String,
    pub relation: String,
    pub scope: String,
    pub confidence: f64,
}

/// 列出复核沉淀的概念关系边（scope IN ('global', standard_id)，供匹配时合并进概念索引）
pub fn list_review_concept_links_impl(
    conn: &rusqlite::Connection,
    standard_id: &str,
) -> Result<Vec<ReviewConceptLink>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT from_concept_id, to_concept_id, relation, scope, confidence
             FROM review_concept_links
             WHERE scope IN ('global', ?1)
             ORDER BY from_concept_id, to_concept_id, relation",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![standard_id], |r| {
            Ok(ReviewConceptLink {
                from_concept_id: r.get(0)?,
                to_concept_id: r.get(1)?,
                relation: r.get(2)?,
                scope: r.get(3)?,
                confidence: r.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

/// 复核驳回负例（匹配时加载，候选集排除用，抑制假阳性）
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ReviewNegative {
    pub clause_id: String,
    pub item_id: String,
}

/// 列出当前标准下被驳回的映射（clause_id, item_id），供匹配时从候选集排除
pub fn list_review_negatives_impl(
    conn: &rusqlite::Connection,
    standard_id: &str,
) -> Result<Vec<ReviewNegative>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT clause_id, item_id FROM review_provenance
             WHERE action = 'reject' AND standard_id = ?1 AND clause_id IS NOT NULL AND item_id IS NOT NULL
             ORDER BY clause_id, item_id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![standard_id], |r| {
            Ok(ReviewNegative {
                clause_id: r.get(0)?,
                item_id: r.get(1)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}
