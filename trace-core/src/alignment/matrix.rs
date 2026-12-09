// ============================================================================
// 红绿灯矩阵构建（P5-C2a，纯函数，无 LLM/DB 依赖）
// ----------------------------------------------------------------------------
// 移植自前端 utils/matrixBuilder.js buildMatrix + pipeline.js buildPartialMatrix
// （语义逐行对齐）。依赖仅 clause_order（纯模块）。
// WP-09d：JS 侧克隆件已删除，本文件是红绿灯矩阵的唯一实现；文末三条门禁禁止前端再长出副本。
// ============================================================================
use serde_json::{Map, Value};
use std::collections::HashMap;

use super::clause_order::sort_matrix_rows;

fn map_key(m: &Value) -> String {
    format!(
        "{}#{}",
        m["standard_ref"]["standard_id"].as_str().unwrap_or(""),
        m["standard_ref"]["clause_id"].as_str().unwrap_or("")
    )
}

/// 取第一个非空字符串（JS `a || b || c` 语义：空串视为 falsy）
fn first_nonempty<'a>(vals: impl IntoIterator<Item = Option<&'a str>>) -> Option<&'a str> {
    vals.into_iter().flatten().find(|s| !s.is_empty())
}

fn str_or<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(|x| x.as_str())
}

/// 纯代码红绿灯矩阵：映射行（按校验结果）+ 未匹配条款行（按 requirement_type）
/// done_keys：已完成 execute 的 mapping_key 集合；传入时未完成的映射行显示灰色「校验中…」
/// A2 人工复核闭环：
///   - rejected：该条款回到未匹配（mandatory 红灯 / conditional 黄 / optional 灰）
///   - pending：不计入已确认结论（合规降级为黄「待复核」；非合规保留原状态但标注「（待复核）」）
///   - confirmed / 无 review 字段：按校验结果展示（向后兼容旧数据）
pub fn build_matrix(
    standards: &[Value],
    report: &Value,
    mappings: &[Value],
    checks: &[Value],
    unmatched: &Value,
    done_keys: Option<&std::collections::HashSet<String>>,
) -> Vec<Value> {
    let std_by_id: HashMap<&str, &Value> = standards
        .iter()
        .filter_map(|s| {
            s.get("standard_id")
                .and_then(|v| v.as_str())
                .map(|id| (id, s))
        })
        .collect();
    let item_by_id: HashMap<&str, &Value> = report
        .get("test_items")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|t| t.get("item_id").and_then(|v| v.as_str()).map(|id| (id, t)))
                .collect()
        })
        .unwrap_or_default();
    // 条款查找表：stdId#clauseId → clause（含 v19 章节级虚拟条款 CH:<章号>）
    let mut clause_by_id: HashMap<String, Value> = HashMap::new();
    for s in standards {
        let Some(std_id) = s.get("standard_id").and_then(|v| v.as_str()) else {
            continue;
        };
        if let Some(clauses) = s.get("clauses").and_then(|v| v.as_array()) {
            for c in clauses {
                if let Some(cid) = c.get("clause_id").and_then(|v| v.as_str()) {
                    clause_by_id.insert(format!("{std_id}#{cid}"), c.clone());
                }
            }
        }
        if let Some(chapters) = s.get("chapters").and_then(|v| v.as_array()) {
            for ch in chapters {
                let Some(ch_id) = ch.get("chapterId").and_then(|v| v.as_str()) else {
                    continue;
                };
                let vcid = format!("CH:{ch_id}");
                let key = format!("{std_id}#{vcid}");
                clause_by_id.entry(key).or_insert_with(|| {
                    serde_json::json!({
                        "clause_id": vcid,
                        "title": ch.get("title").and_then(|v| v.as_str()).unwrap_or(ch_id),
                        "requirement_type": "mandatory",
                        "is_testable_item": 1,
                        "_isChapterVirtual": true
                    })
                });
            }
        }
    }
    let mut raw: Vec<Value> = Vec::new();
    let mut rejected_clauses: Vec<Value> = Vec::new();
    for m in mappings {
        let key = map_key(m);
        let Some(std) = std_by_id.get(m["standard_ref"]["standard_id"].as_str().unwrap_or(""))
        else {
            continue;
        };
        let Some(clause) = clause_by_id.get(&key) else {
            continue;
        };
        let Some(item) = item_by_id.get(m["report_ref"]["item_id"].as_str().unwrap_or("")) else {
            continue;
        };
        let _ = item; // 存在性校验（与 JS `if (!std || !clause || !item) continue` 一致）
                      // A2 人工复核闭环：驳回 → 该条款回到未匹配，不再按映射展示
        if m.get("review")
            .and_then(|r| r.get("status"))
            .and_then(|v| v.as_str())
            == Some("rejected")
        {
            let note = m["review"]
                .get("note")
                .and_then(|v| v.as_str())
                .unwrap_or("映射不成立");
            rejected_clauses.push(serde_json::json!({
                "standard_id": m["standard_ref"]["standard_id"],
                "clause_id": m["standard_ref"]["clause_id"],
                "reason": "人工驳回：".to_string() + note
            }));
            continue;
        }
        let chs: Vec<&Value> = checks
            .iter()
            .filter(|c| c.get("mapping_key").and_then(|v| v.as_str()) == Some(key.as_str()))
            .collect();
        let find_result = |r: &str| {
            chs.iter()
                .find(|c| c.get("result").and_then(|v| v.as_str()) == Some(r))
        };
        let fail = find_result("fail");
        let pend = find_result("pending");
        let border = find_result("borderline");
        let warn = chs.iter().find(|c| {
            c.get("numeric_warning")
                .map(|v| {
                    v.as_bool().unwrap_or(false)
                        || v.as_str().map(|s| !s.is_empty()).unwrap_or(false)
                })
                .unwrap_or(false)
        });
        // P0：category 是「为什么是这个灯」的结构化枚举（面向机器：评测/统计），
        // reason 保持中文自由文本（面向用户）。category 只编码代码生成的稳定前缀。
        let (mut status, mut reason, mut category) = if done_keys.is_some()
            && !done_keys.unwrap().contains(&key)
        {
            ("gray", "校验中…".to_string(), "verifying")
        } else if let Some(f) = fail {
            let is_anomaly = f.get("check_type").and_then(|v| v.as_str()) == Some("数据异常");
            let prefix = if is_anomaly {
                "数据异常："
            } else {
                "超标/方法错误："
            };
            let detail = first_nonempty([
                f.get("note").and_then(|v| v.as_str()),
                f.get("limit").and_then(|v| v.as_str()),
                Some("见校验明细"),
            ])
            .unwrap();
            (
                "red",
                prefix.to_string() + detail,
                if is_anomaly {
                    "data_anomaly"
                } else {
                    "over_limit"
                },
            )
        } else if let Some(p) = pend {
            let detail =
                first_nonempty([p.get("note").and_then(|v| v.as_str()), Some("数据另附")]).unwrap();
            ("yellow", "待核验：".to_string() + detail, "pending_verify")
        } else if let Some(b) = border {
            let is_anomaly = b.get("check_type").and_then(|v| v.as_str()) == Some("数据异常");
            let prefix = if is_anomaly {
                "数据异常："
            } else {
                "临界："
            };
            let detail = first_nonempty([
                b.get("note").and_then(|v| v.as_str()),
                b.get("limit").and_then(|v| v.as_str()),
                Some(""),
            ])
            .unwrap();
            (
                "yellow",
                prefix.to_string() + detail,
                if is_anomaly {
                    "data_anomaly"
                } else {
                    "borderline"
                },
            )
        } else if let Some(w) = warn {
            let detail = first_nonempty([
                w.get("note").and_then(|v| v.as_str()),
                Some("数值复核提示疑似超限"),
            ])
            .unwrap();
            ("yellow", "待复核：".to_string() + detail, "needs_review")
        } else {
            ("green", "已检且合规".to_string(), "compliant")
        };
        // A2 人工复核闭环：待复核（AI 初审，未人工确认）→ 不计入已确认结论
        // 仅当显式 review.status === "pending" 时降级；无 review 字段保持原状态（向后兼容）
        let is_done = done_keys.map(|k| k.contains(&key)).unwrap_or(true);
        if m.get("review")
            .and_then(|r| r.get("status"))
            .and_then(|v| v.as_str())
            == Some("pending")
            && is_done
        {
            if status == "green" {
                status = "yellow";
                reason = "待复核：AI 判定合规，待人工确认".to_string();
                category = "needs_review";
            } else {
                // 保留原判定类别（前端叠加「待复核」标记），不改 category
                reason.push_str("（待复核）");
            }
        }
        let name = first_nonempty([
            clause
                .get("test_requirement")
                .and_then(|t| t.get("item_name"))
                .and_then(|v| v.as_str()),
            str_or(clause, "title"),
        ])
        .unwrap_or("");
        let clause_id = str_or(clause, "clause_id").unwrap_or("");
        // ⚠️ item 格式契约：`"{name} ({clause_id})"` —— clause_id 必须在**末尾括号**内。
        // `db/eval.rs::clause_id_from_item` 靠 rfind 取末尾括号反解 clause_id 做评测对齐，
        // 改动此格式（clause_id 不再在末尾）须同步修改该函数，否则评测对齐静默失效。
        raw.push(serde_json::json!({
            "_key": key,
            "standard": std.get("standard_no").and_then(|v| v.as_str()).unwrap_or(""),
            "item": format!("{name} ({clause_id})"),
            "requirement_type": clause.get("requirement_type").cloned().unwrap_or(Value::Null),
            "status": status,
            "reason": reason,
            "category": category
        }));
    }
    // 未匹配条款行 + 驳回条款行 + 去重 + 排序
    push_unmatched_rows(&mut raw, &clause_by_id, &std_by_id, unmatched);
    for u in &rejected_clauses {
        push_unmatched_row(&mut raw, &clause_by_id, &std_by_id, u, false);
    }
    dedup_and_sort(raw, standards)
}

/// 未匹配条款行（buildMatrix 用）：引用覆盖/不适用 → gray；mandatory 红 / conditional 黄 / 其他灰
/// （contains 而非 indexOf===0：章节门控 reason 带「章节范围不适用(declared)」前缀）
fn push_unmatched_rows(
    raw: &mut Vec<Value>,
    clause_by_id: &HashMap<String, Value>,
    std_by_id: &HashMap<&str, &Value>,
    unmatched: &Value,
) {
    if let Some(list) = unmatched
        .get("standard_clauses_without_match")
        .and_then(|v| v.as_array())
    {
        for u in list {
            push_unmatched_row(raw, clause_by_id, std_by_id, u, true);
        }
    }
}

/// 单条未匹配/驳回条款 → 矩阵行（check_reason：是否按「不适用」判 gray，仅 unmatched 行启用）
fn push_unmatched_row(
    raw: &mut Vec<Value>,
    clause_by_id: &HashMap<String, Value>,
    std_by_id: &HashMap<&str, &Value>,
    u: &Value,
    check_reason: bool,
) {
    let std_id = str_or(u, "standard_id").unwrap_or("");
    let clause_id = str_or(u, "clause_id").unwrap_or("");
    let Some(clause) = clause_by_id.get(&format!("{std_id}#{clause_id}")) else {
        return;
    };
    let Some(std) = std_by_id.get(std_id) else {
        return;
    };
    let req = str_or(clause, "requirement_type").unwrap_or("");
    let reason = str_or(u, "reason").unwrap_or("");
    let covered = u
        .get("covered_by_reference")
        .map(|v| v.as_bool().unwrap_or(false) || v.as_str().map(|s| !s.is_empty()).unwrap_or(false))
        .unwrap_or(false);
    // P0：category 判断。人工驳回优先（reason 前缀「人工驳回：」是代码生成的稳定常量）；
    // 其次不适用/引用覆盖 → not_applicable；其余未匹配 → unmatched（红黄由 status 区分）。
    let (status, category) = if reason.contains("人工驳回") {
        let st = if req == "mandatory" {
            "red"
        } else if req == "conditional" {
            "yellow"
        } else {
            "gray"
        };
        (st, "rejected")
    } else if check_reason && (covered || reason.contains("不适用")) {
        ("gray", "not_applicable")
    } else if req == "mandatory" {
        ("red", "unmatched")
    } else if req == "conditional" {
        ("yellow", "unmatched")
    } else {
        ("gray", "unmatched")
    };
    raw.push(serde_json::json!({
        "_key": format!("{std_id}#{clause_id}"),
        "standard": std.get("standard_no").and_then(|v| v.as_str()).unwrap_or(""),
        "item": format!("{} ({clause_id})", str_or(clause, "title").unwrap_or("")),
        "requirement_type": clause.get("requirement_type").cloned().unwrap_or(Value::Null),
        "status": status,
        "reason": u.get("reason").cloned().unwrap_or(Value::Null),
        "category": category
    }));
}

/// 按条款去重（一条款映射到多个报告项时保留最严重状态，合并不同理由）+ 排序
/// SEV：red 3 > yellow 2 > green 1 > gray 0
fn dedup_and_sort(raw: Vec<Value>, standards: &[Value]) -> Vec<Value> {
    let sev = |s: &str| match s {
        "red" => 3,
        "yellow" => 2,
        "green" => 1,
        _ => 0,
    };
    let mut by_key: HashMap<String, Value> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for r in raw {
        let key = r["_key"].as_str().unwrap_or("").to_string();
        match by_key.get_mut(&key) {
            None => {
                order.push(key.clone());
                by_key.insert(key, r);
            }
            Some(prev) => {
                let rs = r["status"].as_str().unwrap_or("");
                let ps = prev["status"].as_str().unwrap_or("");
                let rr = r["reason"].as_str().unwrap_or("");
                let pr = prev["reason"].as_str().unwrap_or("");
                if sev(rs) > sev(ps) {
                    let mut new_reason = rr.to_string();
                    if !pr.is_empty() && !rr.is_empty() && pr != rr {
                        new_reason = format!("{rr}；{pr}");
                    }
                    prev["reason"] = Value::String(new_reason);
                    prev["status"] = Value::String(rs.to_string());
                    // P0：category 跟随最严重 status（与 reason/status 一致）
                    if let Some(cat) = r.get("category") {
                        prev["category"] = cat.clone();
                    }
                } else if !pr.is_empty() && !rr.is_empty() && pr != rr {
                    prev["reason"] = Value::String(format!("{pr}；{rr}"));
                }
            }
        }
    }
    // 按标准顺序 → 条款号自然序排序（mappings 来自并行节点完成顺序，不排序则矩阵行乱序）
    let rows: Vec<Value> = order
        .iter()
        .filter_map(|k| by_key.get(k))
        .map(|r| {
            let mut o = Map::new();
            for (k, v) in r.as_object().unwrap() {
                if k != "_key" {
                    o.insert(k.clone(), v.clone());
                }
            }
            Value::Object(o)
        })
        .collect();
    sort_matrix_rows(&rows, standards)
}

/// 部分矩阵：匹配完成后、验证未开始时，用映射 + 未匹配项构建「灰色灯」矩阵，
/// 让对齐页面在验证阶段前就能展示标准-报告关联（逐渐披露）
pub fn build_partial_matrix(
    mappings: &[Value],
    unmatched: &Value,
    standards: &[Value],
) -> Vec<Value> {
    let mut matrix: Vec<Value> = Vec::new();
    for m in mappings {
        let std_id = m["standard_ref"]["standard_id"].as_str().unwrap_or("");
        let clause_id = m["standard_ref"]["clause_id"].as_str().unwrap_or("");
        let std = standards
            .iter()
            .find(|s| s.get("standard_id").and_then(|v| v.as_str()) == Some(std_id));
        let clause = std
            .and_then(|s| s.get("clauses").and_then(|v| v.as_array()))
            .and_then(|arr| {
                arr.iter()
                    .find(|c| c.get("clause_id").and_then(|v| v.as_str()) == Some(clause_id))
            });
        let req = first_nonempty([clause.and_then(|c| str_or(c, "requirement_type"))])
            .unwrap_or("optional");
        let title = clause.and_then(|c| str_or(c, "title")).unwrap_or(clause_id);
        matrix.push(serde_json::json!({
            "standard": std.and_then(|s| str_or(s, "standard_no")).unwrap_or(std_id),
            "item": format!("{title} ({clause_id})"),
            "requirement_type": req,
            "status": "gray",
            "reason": "已匹配，待限值比对",
            "category": "verifying"
        }));
    }
    // 仅标准侧未匹配条款进矩阵；report_items_without_match 是报告侧项，不产生矩阵行
    if let Some(list) = unmatched
        .get("standard_clauses_without_match")
        .and_then(|v| v.as_array())
    {
        for u in list {
            // 未匹配条目结构：{ standard_id, clause_id, reason }（顶层字段，兼容 standard_ref 嵌套）
            let std_ref = u.get("standard_ref");
            let std_id = std_ref
                .and_then(|r| str_or(r, "standard_id"))
                .or_else(|| str_or(u, "standard_id"))
                .unwrap_or("");
            let clause_id = std_ref
                .and_then(|r| str_or(r, "clause_id"))
                .or_else(|| str_or(u, "clause_id"))
                .unwrap_or("");
            let std = standards
                .iter()
                .find(|s| s.get("standard_id").and_then(|v| v.as_str()) == Some(std_id));
            let clause = std
                .and_then(|s| s.get("clauses").and_then(|v| v.as_array()))
                .and_then(|arr| {
                    arr.iter()
                        .find(|c| c.get("clause_id").and_then(|v| v.as_str()) == Some(clause_id))
                });
            let req = first_nonempty([clause.and_then(|c| str_or(c, "requirement_type"))])
                .unwrap_or("optional");
            let is_mandatory = req == "mandatory";
            let title = clause.and_then(|c| str_or(c, "title")).unwrap_or(clause_id);
            matrix.push(serde_json::json!({
                "standard": std.and_then(|s| str_or(s, "standard_no")).unwrap_or(std_id),
                "item": format!("{title} ({clause_id})"),
                "requirement_type": req,
                "status": if is_mandatory { "red" } else { "gray" },
                "reason": if is_mandatory { "必检项缺失" } else { "未匹配 / 未触发" },
                "category": "unmatched"
            }));
        }
    }
    // 按标准顺序 → 条款号自然序排序（与 buildMatrix 一致，保证对齐页面矩阵行有序）
    sort_matrix_rows(&matrix, standards)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn std_fixture() -> Value {
        serde_json::json!({
            "standard_id": "std1",
            "standard_no": "GB/T 1234",
            "clauses": [
                {
                    "clause_id": "5.2",
                    "title": "温度",
                    "requirement_type": "mandatory",
                    "test_requirement": { "item_name": "温度测试" }
                },
                {
                    "clause_id": "6.1",
                    "title": "湿度",
                    "requirement_type": "conditional",
                    "test_requirement": { "item_name": "湿度测试" }
                }
            ]
        })
    }

    fn report_fixture() -> Value {
        serde_json::json!({
            "test_items": [
                { "item_id": "T1", "item_name": "温度测试" },
                { "item_id": "T2", "item_name": "湿度测试" }
            ]
        })
    }

    fn mapping(std_id: &str, clause_id: &str, item_id: &str) -> Value {
        serde_json::json!({
            "standard_ref": { "standard_id": std_id, "clause_id": clause_id },
            "report_ref": { "item_id": item_id }
        })
    }

    fn empty_unmatched() -> Value {
        serde_json::json!({ "standard_clauses_without_match": [] })
    }

    #[test]
    fn green_when_all_checks_pass() {
        let standards = vec![std_fixture()];
        let mappings = vec![mapping("std1", "5.2", "T1")];
        let checks = vec![serde_json::json!({ "mapping_key": "std1#5.2", "result": "pass" })];
        let unmatched = serde_json::json!({
            "standard_clauses_without_match": [
                { "standard_id": "std1", "clause_id": "6.1", "reason": "未匹配" }
            ]
        });
        let rows = build_matrix(
            &standards,
            &report_fixture(),
            &mappings,
            &checks,
            &unmatched,
            None,
        );
        assert_eq!(rows.len(), 2); // 1 映射行 + 1 未匹配（6.1 conditional → yellow）
        let m = rows
            .iter()
            .find(|r| r["item"].as_str().unwrap().contains("温度"))
            .unwrap();
        assert_eq!(m["status"], "green");
        assert_eq!(m["reason"], "已检且合规");
        assert_eq!(m["standard"], "GB/T 1234");
        assert_eq!(m["category"], "compliant");
        let u = rows
            .iter()
            .find(|r| r["item"].as_str().unwrap().contains("湿度"))
            .unwrap();
        assert_eq!(u["status"], "yellow");
        assert_eq!(u["category"], "unmatched");
    }

    #[test]
    fn red_on_fail_and_unmatched_mandatory() {
        let standards = vec![std_fixture()];
        let unmatched = serde_json::json!({
            "standard_clauses_without_match": [
                { "standard_id": "std1", "clause_id": "5.2", "reason": "未匹配" },
                { "standard_id": "std1", "clause_id": "6.1", "reason": "不适用" }
            ]
        });
        let rows = build_matrix(&standards, &report_fixture(), &[], &[], &unmatched, None);
        let m = rows
            .iter()
            .find(|r| r["item"].as_str().unwrap().contains("温度"))
            .unwrap();
        assert_eq!(m["status"], "red"); // mandatory 未匹配
        assert_eq!(m["category"], "unmatched");
        let u = rows
            .iter()
            .find(|r| r["item"].as_str().unwrap().contains("湿度"))
            .unwrap();
        assert_eq!(u["status"], "gray"); // reason 含「不适用」→ gray
        assert_eq!(u["category"], "not_applicable");
    }
    #[test]
    fn gray_while_check_in_progress() {
        let standards = vec![std_fixture()];
        let mappings = vec![mapping("std1", "5.2", "T1")];
        let done: std::collections::HashSet<String> = std::collections::HashSet::new();
        let rows = build_matrix(
            &standards,
            &report_fixture(),
            &mappings,
            &[],
            &empty_unmatched(),
            Some(&done),
        );
        let m = rows
            .iter()
            .find(|r| r["item"].as_str().unwrap().contains("温度"))
            .unwrap();
        assert_eq!(m["status"], "gray");
        assert_eq!(m["reason"], "校验中…");
        assert_eq!(m["category"], "verifying");
    }

    #[test]
    fn rejected_mapping_becomes_unmatched_row() {
        let standards = vec![std_fixture()];
        let mut m = mapping("std1", "5.2", "T1");
        m["review"] = serde_json::json!({ "status": "rejected", "note": "对象不同" });
        let rows = build_matrix(
            &standards,
            &report_fixture(),
            &[m],
            &[],
            &empty_unmatched(),
            None,
        );
        let m = rows
            .iter()
            .find(|r| r["item"].as_str().unwrap().contains("温度"))
            .unwrap();
        assert_eq!(m["status"], "red"); // mandatory 回到未匹配
        assert_eq!(m["reason"], "人工驳回：对象不同");
        assert_eq!(m["category"], "rejected");
    }

    #[test]
    fn pending_review_downgrades_green() {
        let standards = vec![std_fixture()];
        let mut m = mapping("std1", "5.2", "T1");
        m["review"] = serde_json::json!({ "status": "pending" });
        let checks = vec![serde_json::json!({ "mapping_key": "std1#5.2", "result": "pass" })];
        let rows = build_matrix(
            &standards,
            &report_fixture(),
            &[m],
            &checks,
            &empty_unmatched(),
            None,
        );
        let m = rows
            .iter()
            .find(|r| r["item"].as_str().unwrap().contains("温度"))
            .unwrap();
        assert_eq!(m["status"], "yellow");
        assert_eq!(m["reason"], "待复核：AI 判定合规，待人工确认");
        assert_eq!(m["category"], "needs_review");
    }

    #[test]
    fn dedup_keeps_most_severe_status() {
        let standards = vec![std_fixture()];
        let m1 = mapping("std1", "5.2", "T1");
        let m2 = mapping("std1", "5.2", "T1");
        let checks = vec![
            serde_json::json!({ "mapping_key": "std1#5.2", "result": "pass" }),
            serde_json::json!({ "mapping_key": "std1#5.2", "result": "fail", "note": "超限" }),
        ];
        let rows = build_matrix(
            &standards,
            &report_fixture(),
            &[m1, m2],
            &checks,
            &empty_unmatched(),
            None,
        );
        let temps: Vec<&Value> = rows
            .iter()
            .filter(|r| r["item"].as_str().unwrap().contains("温度"))
            .collect();
        assert_eq!(temps.len(), 1); // 去重
        assert_eq!(temps[0]["status"], "red");
        assert_eq!(temps[0]["category"], "over_limit"); // fail 非数据异常 → over_limit
    }

    #[test]
    fn partial_matrix_marks_mandatory_missing_red() {
        let standards = vec![std_fixture()];
        let mappings = vec![mapping("std1", "6.1", "T2")];
        let unmatched = serde_json::json!({
            "standard_clauses_without_match": [
                { "standard_id": "std1", "clause_id": "5.2", "reason": "未匹配" }
            ]
        });
        let rows = build_partial_matrix(&mappings, &unmatched, &standards);
        assert_eq!(rows.len(), 2);
        let m = rows
            .iter()
            .find(|r| r["item"].as_str().unwrap().contains("湿度"))
            .unwrap();
        assert_eq!(m["status"], "gray");
        assert_eq!(m["reason"], "已匹配，待限值比对");
        let u = rows
            .iter()
            .find(|r| r["item"].as_str().unwrap().contains("温度"))
            .unwrap();
        assert_eq!(u["status"], "red");
        assert_eq!(u["reason"], "必检项缺失");
    }

    // ---- WP-09d：以下 5 条是从前端 tests/test-buildmatrix.mjs 的 15 条断言里**逐条点数**后
    // 补进来的（其余 10 条上面已有等价断言）。删克隆的前提是「Rust 侧覆盖不减」，
    // 不是「Rust 侧大概一样」—— 点数结果记在 REMEDIATION_PLAN.md §3.1 WP-09 记录里。

    /// 数值复核提示（代码复核判 pass 但实测疑似超限）→ 黄灯「待复核：…」，不得直接绿
    #[test]
    fn numeric_warning_downgrades_green_to_yellow() {
        let standards = vec![std_fixture()];
        let checks = vec![serde_json::json!({
            "mapping_key": "std1#5.2", "check_type": "限值比对", "result": "pass",
            "numeric_warning": true, "note": "代码复核：实测 2.5% vs 限值「不应大于 2%」，疑似超限"
        })];
        let rows = build_matrix(
            &standards,
            &report_fixture(),
            &[mapping("std1", "5.2", "T1")],
            &checks,
            &empty_unmatched(),
            None,
        );
        assert_eq!(rows[0]["status"], "yellow");
        assert!(
            rows[0]["reason"].as_str().unwrap().starts_with("待复核："),
            "数值复核提示必须写成待复核，实际：{}",
            rows[0]["reason"]
        );
    }

    /// 待复核 + 已超标 ⇒ 保留红灯（复核不改判超标），但必须标注「（待复核）」
    #[test]
    fn pending_review_keeps_red_and_marks_it() {
        let standards = vec![std_fixture()];
        let mut m = mapping("std1", "5.2", "T1");
        m["review"] = serde_json::json!({ "status": "pending" });
        let checks = vec![serde_json::json!({
            "mapping_key": "std1#5.2", "check_type": "限值比对", "result": "fail", "note": "实测超限"
        })];
        let rows = build_matrix(
            &standards,
            &report_fixture(),
            &[m],
            &checks,
            &empty_unmatched(),
            None,
        );
        assert_eq!(rows[0]["status"], "red", "超标的待复核行不许被降级成黄");
        assert!(
            rows[0]["reason"].as_str().unwrap().contains("（待复核）"),
            "实际：{}",
            rows[0]["reason"]
        );
    }

    /// 已人工确认 + 合规 ⇒ 绿灯，显示真实校验结果（不再挂「待复核」）
    #[test]
    fn confirmed_review_shows_real_result_green() {
        let standards = vec![std_fixture()];
        let mut m = mapping("std1", "5.2", "T1");
        m["review"] = serde_json::json!({ "status": "confirmed", "reviewer": "人工" });
        let checks = vec![serde_json::json!({ "mapping_key": "std1#5.2", "result": "pass" })];
        let rows = build_matrix(
            &standards,
            &report_fixture(),
            &[m],
            &checks,
            &empty_unmatched(),
            None,
        );
        assert_eq!(rows[0]["status"], "green");
        assert_eq!(rows[0]["reason"], "已检且合规");
    }

    /// 端到端行序：标准顺序 → 条款号自然序（映射行与未匹配行混排后仍有序）
    #[test]
    fn rows_sorted_by_clause_number_end_to_end() {
        let (standards, report, mappings, checks, unmatched) = gb_fixture();
        let rows = build_matrix(&standards, &report, &mappings, &checks, &unmatched, None);
        assert_eq!(
            rows.iter()
                .map(|r| r["item"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec![
                "绕组直流电阻 (8.0.4)",
                "变压器油试验 (8.0.15)",
                "未匹配必检 (9.0.1)",
                "绝缘电阻 (15.0.4)",
            ],
            "行序须与前端克隆一致：mappings 的完成顺序不代表矩阵顺序"
        );
        assert_eq!(rows[1]["status"], "yellow", "numeric_warning 行黄灯");
        assert_eq!(rows[2]["status"], "red", "必检缺失红灯");
        assert_eq!(rows[3]["status"], "green");
    }

    /// 逐条实时披露（done_keys）只改灯色，不改行序
    #[test]
    fn done_keys_keep_row_order() {
        let (standards, report, mappings, _checks, unmatched) = gb_fixture();
        let mut done: std::collections::HashSet<String> = std::collections::HashSet::new();
        done.insert("STD-GB#15.0.4".to_string());
        let rows = build_matrix(&standards, &report, &mappings, &[], &unmatched, Some(&done));
        assert_eq!(
            rows.iter()
                .map(|r| r["item"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec![
                "绕组直流电阻 (8.0.4)",
                "变压器油试验 (8.0.15)",
                "未匹配必检 (9.0.1)",
                "绝缘电阻 (15.0.4)",
            ],
            "实时形态的行序必须与最终形态一致（否则页面会跳动）"
        );
        assert_eq!(rows[0]["status"], "gray");
        assert_eq!(rows[3]["status"], "green", "已完成的那行按校验结果显示");
    }

    /// GB 50150 风格的最小场景：三条映射（其中一条带数值复核提示）+ 一条必检未匹配
    fn gb_fixture() -> (Vec<Value>, Value, Vec<Value>, Vec<Value>, Value) {
        let standards = vec![serde_json::json!({
            "standard_id": "STD-GB", "standard_no": "GB 50150-2016",
            "clauses": [
                {"clause_id": "15.0.4", "title": "绝缘电阻", "requirement_type": "mandatory",
                 "test_requirement": {"item_name": "绝缘电阻"}},
                {"clause_id": "8.0.15", "title": "变压器油", "requirement_type": "mandatory",
                 "test_requirement": {"item_name": "变压器油试验"}},
                {"clause_id": "8.0.4", "title": "绕组直流电阻", "requirement_type": "mandatory",
                 "test_requirement": {"item_name": "绕组直流电阻"}},
                {"clause_id": "9.0.1", "title": "未匹配必检", "requirement_type": "mandatory"}
            ]
        })];
        let report = serde_json::json!({
            "test_items": [
                {"item_id": "IT-1", "name": "绝缘电阻测量"},
                {"item_id": "IT-2", "name": "油色谱"},
                {"item_id": "IT-3", "name": "直流电阻"}
            ]
        });
        let mappings = vec![
            mapping("STD-GB", "15.0.4", "IT-1"),
            mapping("STD-GB", "8.0.15", "IT-2"),
            mapping("STD-GB", "8.0.4", "IT-3"),
        ];
        let checks = vec![
            serde_json::json!({"mapping_key": "STD-GB#15.0.4", "check_type": "限值比对", "result": "pass", "note": "合规"}),
            serde_json::json!({"mapping_key": "STD-GB#8.0.15", "check_type": "限值比对", "result": "pass",
                                "numeric_warning": true, "note": "代码复核：实测 2.5% vs 限值「不应大于 2%」，疑似超限"}),
            serde_json::json!({"mapping_key": "STD-GB#8.0.4", "check_type": "限值比对", "result": "pass", "note": "合规"}),
        ];
        let unmatched = serde_json::json!({
            "standard_clauses_without_match": [
                {"standard_id": "STD-GB", "clause_id": "9.0.1", "reason": "必检项缺失：报告未检出"}
            ]
        });
        (standards, report, mappings, checks, unmatched)
    }

    // ------------------------------------------------------------------------
    // 反克隆门禁（WP-09d）：删克隆件之后，必须有门禁让它在结构上长不回来。
    // 先写这三条并看它红，再删 src/utils/matrixBuilder.js。
    // ------------------------------------------------------------------------

    fn project_root() -> std::path::PathBuf {
        // matrix.rs 位于 <root>/trace-core/src/alignment/
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../web-ui")
            .to_path_buf()
    }

    /// 递归收集 src/ 下的 .js/.jsx/.mjs（跳过 node_modules/dist/隐藏目录）。
    fn frontend_sources() -> Vec<std::path::PathBuf> {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for e in entries.flatten() {
                let path = e.path();
                if path.is_dir() {
                    let name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string();
                    if name == "node_modules" || name == "dist" || name.starts_with('.') {
                        continue;
                    }
                    walk(&path, out);
                } else if matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some("js") | Some("jsx") | Some("mjs")
                ) {
                    out.push(path);
                }
            }
        }
        let mut out = Vec::new();
        walk(&project_root().join("src"), &mut out);
        out.sort();
        out
    }

    /// 克隆件与它的测试都不许存在：只要还在，复核结论就有第二个产出口。
    #[test]
    fn frontend_matrix_clone_is_deleted() {
        let root = project_root();
        let clone = root.join("src/utils/matrixBuilder.js");
        assert!(
            !clone.exists(),
            "src/utils/matrixBuilder.js 仍存在：复核矩阵有两个产出口，审计链不完整"
        );
        let js_test = root.join("tests/test-buildmatrix.mjs");
        assert!(
            !js_test.exists(),
            "tests/test-buildmatrix.mjs 仍存在：它测的是已退役的克隆件，属于错对象测试（R-I1：退役而非保留）"
        );
    }

    /// 前端源码里不得再出现 buildMatrix / matrixBuilder —— 名字残留意味着仍有调用方。
    #[test]
    fn no_frontend_file_references_the_clone() {
        let files = frontend_sources();
        assert!(files.len() > 50, "扫描器没找到足够前端源文件：门禁在空转");
        let offenders: Vec<String> = files
            .iter()
            .filter_map(|p| std::fs::read_to_string(p).ok().map(|s| (p, s)))
            .filter(|(_, s)| s.contains("buildMatrix") || s.contains("matrixBuilder"))
            .map(|(p, _)| p.display().to_string())
            .collect();
        assert!(
            offenders.is_empty(),
            "前端仍在引用克隆矩阵算法: {offenders:?}"
        );
    }

    /// 复核组件必须渲染后端返回的矩阵，而不是自己算一份。
    #[test]
    fn review_controls_render_the_backend_matrix() {
        let src = std::fs::read_to_string(project_root().join("src/components/ReviewControls.jsx"))
            .expect("ReviewControls.jsx 不存在");
        assert!(
            src.contains("updateMappingReview"),
            "复核组件不再走后端命令，结论重算链已断"
        );
        assert!(
            src.contains("res.matrix"),
            "复核组件没有使用后端的返回值重绘矩阵（可能又自建了算法）"
        );
    }
}
