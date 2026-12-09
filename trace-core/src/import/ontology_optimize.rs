// ============================================================================
// 本体闭环优化（不依赖重新导入，在现有图数据上迭代改进）
// ----------------------------------------------------------------------------
// 借鉴 Cognee memify 管线设计：
//   - cross_connect_entities → 关系补全（发现缺失语义边）
//   - consolidate_entity_descriptions → 描述回填（用邻居上下文生成）
//   - consolidate_entities → 实体合并（近重复检测）
//   - apply_feedback_weights → 关系升级（related_to → 具体类型）
//
// 四个 Pass 独立运行，任一失败不影响其他：
//   1. upgrade_relations: related_to → 具体关系类型（LLM 推断）
//   2. reparent_orphans: 无 parent 的概念找父（LLM 推断）
//   3. backfill_descriptions: 无 description 的概念用邻居生成（LLM）
//   4. discover_relations: 发现缺失的语义边（LLM 推断）
//
// 运行模式：后台持续任务（启停控制），有改进时 emit 事件推送前端。
// ============================================================================
use serde_json::json;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// 优化结果摘要（emit 事件 payload）
#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OptimizeResult {
    pub upgraded_relations: usize,
    pub reparented_orphans: usize,
    pub backfilled_descriptions: usize,
    pub discovered_relations: usize,
    pub errors: Vec<String>,
}

impl OptimizeResult {
    pub fn total(&self) -> usize {
        self.upgraded_relations
            + self.reparented_orphans
            + self.backfilled_descriptions
            + self.discovered_relations
    }
}

/// 优化任务状态（全局单例，manage 到 Tauri state；Arc 化供 worker 克隆注入）
#[derive(Clone)]
pub struct OptimizeTask {
    pub running: Arc<AtomicBool>,
    /// 导入期间自动暂停（导入任务开始时置 true，结束时置 false）
    pub paused: Arc<AtomicBool>,
}

impl OptimizeTask {
    pub fn new() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            paused: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Default for OptimizeTask {
    fn default() -> Self {
        Self::new()
    }
}

/// 优化结果事件名（前端监听此事件显示改进摘要）
pub const OPTIMIZE_EVENT: &str = "ontology://optimize-result";
/// 循环间隔（秒）：有改进时 20s，无改进时 60s
pub const CYCLE_ACTIVE_SECS: u64 = 20;
pub const CYCLE_IDLE_SECS: u64 = 60;

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/ontology_optimize.rs → impl）----
pub fn start_optimize_impl(
    db: &crate::db::DbState,
    task: std::sync::Arc<crate::import::ontology_optimize::OptimizeTask>,
    sink: std::sync::Arc<dyn crate::events::EventSink>,
) -> Result<(), String> {
    if task.running.swap(true, Ordering::SeqCst) {
        return Err("优化任务已在运行中".into());
    }
    let t2 = task;
    let s2 = sink;
    let db2 = db.clone();
    std::thread::Builder::new()
        .name("ontology-optimize".into())
        .spawn(move || {
            optimize_loop_core(&db2, &t2, &*s2);
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/ontology_optimize.rs → impl）----
pub fn stop_optimize_impl(_db: &crate::db::DbState, task: &OptimizeTask) -> Result<(), String> {
    task.running.store(false, Ordering::SeqCst);
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/ontology_optimize.rs → impl）----
pub fn get_optimize_status_impl(_db: &crate::db::DbState, task: &OptimizeTask) -> bool {
    task.running.load(Ordering::SeqCst)
}

// ---- WP-4 移植（壳 desktop-app → core，去 AppHandle 化）----
/// 优化主循环：task 控制启停，sink 推事件
pub fn optimize_loop_core(
    db: &crate::db::DbState,
    task: &OptimizeTask,
    sink: &dyn crate::events::EventSink,
) {
    // 加载 LLM 设置
    let settings_result = {
        let conn = db.lock();
        crate::import::llm::load_settings(&conn)
    };
    let s = match settings_result {
        Ok(s) => s,
        Err(e) => {
            sink.emit(
                OPTIMIZE_EVENT,
                json!({ "errors": [format!("LLM 设置加载失败: {}", e)], "hasImprovements": false }),
            );
            task.running.store(false, Ordering::SeqCst);
            return;
        }
    };

    let mut cycle: u64 = 0;
    while task.running.load(Ordering::SeqCst) {
        // ★ 导入期间暂停：短 sleep 等待导入完成
        if task.paused.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_secs(2));
            continue;
        }
        cycle += 1;
        let mut result = OptimizeResult {
            upgraded_relations: 0,
            reparented_orphans: 0,
            backfilled_descriptions: 0,
            discovered_relations: 0,
            errors: Vec::new(),
        };
        let mut all_changed_nodes: Vec<String> = Vec::new();

        // Pass 1: 关系升级
        match upgrade_relations(db, &s) {
            Ok((n, nodes)) => {
                result.upgraded_relations = n;
                all_changed_nodes.extend(nodes);
            }
            Err(e) => result.errors.push(format!("upgrade_relations: {}", e)),
        }

        // Pass 2: 孤立节点挂载
        match reparent_orphans(db, &s) {
            Ok((n, nodes)) => {
                result.reparented_orphans = n;
                all_changed_nodes.extend(nodes);
            }
            Err(e) => result.errors.push(format!("reparent_orphans: {}", e)),
        }

        // Pass 3: 描述回填
        match backfill_descriptions(db, &s) {
            Ok((n, nodes)) => {
                result.backfilled_descriptions = n;
                all_changed_nodes.extend(nodes);
            }
            Err(e) => result.errors.push(format!("backfill_descriptions: {}", e)),
        }

        // Pass 4: 关系补全
        match discover_relations(db, &s) {
            Ok((n, nodes)) => {
                result.discovered_relations = n;
                all_changed_nodes.extend(nodes);
            }
            Err(e) => result.errors.push(format!("discover_relations: {}", e)),
        }

        let total = result.total();
        let has_improvements = total > 0;

        // 去重
        all_changed_nodes.sort();
        all_changed_nodes.dedup();

        // 每轮都推送状态（前端据此保持对后端的感知）
        let payload = json!({
            "cycle": cycle,
            "hasImprovements": has_improvements,
            "upgradedRelations": result.upgraded_relations,
            "reparentedOrphans": result.reparented_orphans,
            "backfilledDescriptions": result.backfilled_descriptions,
            "discoveredRelations": result.discovered_relations,
            "changedNodeIds": all_changed_nodes,
            "errors": result.errors,
        });
        sink.emit(OPTIMIZE_EVENT, payload);

        if has_improvements {
            // ★ 统一事件：有改进时通过统一总线通知前端（精准动效 + refetch）
            let summary = format!(
                "优化: 升级{} 挂载{} 描述{} 发现{}",
                result.upgraded_relations,
                result.reparented_orphans,
                result.backfilled_descriptions,
                result.discovered_relations
            );
            crate::import::ontology_event::emit_ontology_change(
                sink,
                "optimize",
                all_changed_nodes.clone(),
                total,
                &summary,
            );
        }

        // 等待下一轮（分段 sleep 以便快速响应停止）
        let interval = if has_improvements {
            CYCLE_ACTIVE_SECS
        } else {
            CYCLE_IDLE_SECS
        };
        let mut elapsed = 0u64;
        while elapsed < interval && task.running.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_secs(1));
            elapsed += 1;
        }
    }

    task.running.store(false, Ordering::SeqCst);
}

pub fn upgrade_relations(
    state: &crate::db::DbState,
    s: &crate::import::llm::LlmSettings,
) -> Result<(usize, Vec<String>), String> {
    let edges: Vec<(String, String, String, String)> = {
        let conn = state.lock();
        let mut stmt = conn
            .prepare(
                "SELECT r.from_concept_id, r.to_concept_id, c1.name, c2.name
                 FROM concept_relations r
                 JOIN ontology_concepts c1 ON r.from_concept_id = c1.id
                 JOIN ontology_concepts c2 ON r.to_concept_id = c2.id
                 WHERE r.relation = 'related_to' AND r.confidence < 0.7
                 LIMIT 50",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };

    if edges.is_empty() {
        return Ok((0, Vec::new()));
    }

    let edges_desc: Vec<String> = edges
        .iter()
        .enumerate()
        .map(|(i, (_, _, from, to))| format!("[{}] {} → {}", i, from, to))
        .collect();
    let prompt = format!(
        "你是知识图谱关系分类器。给定以下概念对，判断每对之间是否存在比 related_to 更具体的关系。\n\n关系类型：part_of（部件）、measures（测量）、tested_by（被检测）、uses（使用仪器）、applies_to（适用）、located_in（位于）、produces（产出）、requires（前置）。\n\n规则：\n- 仅当关系明确时才升级，不确定保持 related_to\n- 输出 JSON 数组，每项 {{\"index\": 编号, \"relation\": \"具体类型\"或\"related_to\"}}\n\n概念对：\n{}",
        edges_desc.join("\n")
    );
    let schema = json!({
        "type": "object",
        "properties": {
            "results": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "index": { "type": "integer" },
                        "relation": { "type": "string" }
                    },
                    "required": ["index", "relation"]
                }
            }
        },
        "required": ["results"]
    });

    let r = match crate::import::llm::structured_call(s, None, &prompt, &schema) {
        Ok(v) => v,
        Err(_) => return Ok((0, Vec::new())),
    };

    let valid: std::collections::HashSet<&str> = [
        "part_of",
        "measures",
        "tested_by",
        "uses",
        "applies_to",
        "located_in",
        "produces",
        "requires",
    ]
    .iter()
    .copied()
    .collect();

    let mut upgraded = 0;
    let mut changed_nodes: Vec<String> = Vec::new();
    let results = r
        .get("results")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for item in &results {
        let idx = item
            .get("index")
            .and_then(|v| v.as_u64())
            .unwrap_or(u64::MAX) as usize;
        let rel = item
            .get("relation")
            .and_then(|v| v.as_str())
            .unwrap_or("related_to");
        if idx >= edges.len() || !valid.contains(rel) {
            continue;
        }
        let (from_id, to_id, _, _) = &edges[idx];
        let conn = state.lock();
        let _ = conn.execute(
            "DELETE FROM concept_relations WHERE from_concept_id=?1 AND to_concept_id=?2 AND relation='related_to'",
            rusqlite::params![from_id, to_id],
        );
        // WP-20：LLM 优化升级的边是自动来源（单源），默认 pending 待复核，不直接进召回
        let _ = conn.execute(
            "INSERT OR IGNORE INTO concept_relations (from_concept_id, to_concept_id, relation, confidence, source, status) VALUES (?1, ?2, ?3, 0.75, 'llm_optimize', 'pending')",
            rusqlite::params![from_id, to_id, rel],
        );
        upgraded += 1;
        changed_nodes.push(from_id.clone());
        changed_nodes.push(to_id.clone());
    }

    Ok((upgraded, changed_nodes))
}

pub fn reparent_orphans(
    state: &crate::db::DbState,
    s: &crate::import::llm::LlmSettings,
) -> Result<(usize, Vec<String>), String> {
    let orphans: Vec<(String, String, String)> = {
        let conn = state.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, name, COALESCE(kind, 'equipment') FROM ontology_concepts
                 WHERE parent_id IS NULL AND kind != 'generic'
                 ORDER BY name LIMIT 30",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };

    if orphans.is_empty() {
        return Ok((0, Vec::new()));
    }

    let candidates: Vec<(String, String)> = {
        let conn = state.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, name FROM ontology_concepts WHERE parent_id IS NOT NULL OR kind = 'generic' LIMIT 50",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };

    if candidates.is_empty() {
        return Ok((0, Vec::new()));
    }

    let candidate_list: Vec<String> = candidates.iter().map(|(_, n)| n.to_string()).collect();
    let orphan_list: Vec<String> = orphans
        .iter()
        .map(|(_, n, k)| format!("{} ({})", n, k))
        .collect();

    let prompt = format!(
        "你是知识图谱层级修复器。以下概念缺少父节点，请从候选父节点中为每个选择最合适的父。\n\n候选父节点：{}\n\n需要挂载的概念：{}\n\n规则：\n- 部件的父必须是所属设备\n- 子试验的父必须是父试验\n- 材料/介质的父可以是所属设备或系统\n- 如果候选中没有合适的父，填 null\n- 输出 JSON 数组，每项 {{\"name\": \"概念名\", \"parent\": \"父概念名\"或null}}",
        candidate_list.join("、"),
        orphan_list.join("、")
    );
    let schema = json!({
        "type": "object",
        "properties": {
            "results": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string" },
                        "parent": { "type": ["string", "null"] }
                    },
                    "required": ["name", "parent"]
                }
            }
        },
        "required": ["results"]
    });

    let r = match crate::import::llm::structured_call(s, None, &prompt, &schema) {
        Ok(v) => v,
        Err(_) => return Ok((0, Vec::new())),
    };

    let name_to_id: std::collections::HashMap<&str, &str> = candidates
        .iter()
        .map(|(id, name)| (name.as_str(), id.as_str()))
        .collect();

    let mut reparented = 0;
    let mut changed_nodes: Vec<String> = Vec::new();
    let results = r
        .get("results")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for item in &results {
        let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let parent = item.get("parent").and_then(|v| v.as_str());
        if name.is_empty() {
            continue;
        }
        let orphan_id = orphans
            .iter()
            .find(|(_, n, _)| n == name)
            .map(|(id, _, _)| id.clone());
        let parent_id = parent.and_then(|p| name_to_id.get(p).map(|s| s.to_string()));
        if let (Some(oid), Some(pid)) = (orphan_id, parent_id) {
            let conn = state.lock();
            let _ = conn.execute(
                "UPDATE ontology_concepts SET parent_id = ?2, updated_at = datetime('now') WHERE id = ?1 AND parent_id IS NULL",
                rusqlite::params![oid, pid],
            );
            reparented += 1;
            changed_nodes.push(oid);
            changed_nodes.push(pid);
        }
    }

    Ok((reparented, changed_nodes))
}

pub fn backfill_descriptions(
    state: &crate::db::DbState,
    s: &crate::import::llm::LlmSettings,
) -> Result<(usize, Vec<String>), String> {
    let targets: Vec<(String, String, String, String)> = {
        let conn = state.lock();
        let mut stmt = conn
            .prepare(
                "SELECT c.id, c.name, COALESCE(c.kind, 'equipment'),
                 COALESCE(p.name, '')
                 FROM ontology_concepts c
                 LEFT JOIN ontology_concepts p ON c.parent_id = p.id
                 WHERE c.description IS NULL OR c.description = ''
                 ORDER BY c.name LIMIT 30",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };

    if targets.is_empty() {
        return Ok((0, Vec::new()));
    }

    let mut backfilled = 0;
    let mut changed_nodes: Vec<String> = Vec::new();
    for (id, name, kind, parent_name) in &targets {
        let neighbors: Vec<String> = {
            let conn = state.lock();
            let stmt = conn
                .prepare(
                    "SELECT c.name FROM concept_relations r
                     JOIN ontology_concepts c ON (c.id = r.to_concept_id OR c.id = r.from_concept_id)
                     WHERE (r.from_concept_id = ?1 OR r.to_concept_id = ?1)
                     LIMIT 5",
                )
                .ok();
            if let Some(mut st) = stmt {
                let rows = st
                    .query_map(rusqlite::params![id], |row| row.get::<_, String>(0))
                    .ok();
                if let Some(rows) = rows {
                    rows.filter_map(|r| r.ok()).collect()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            }
        };

        let neighbor_str = if neighbors.is_empty() {
            "（无）".to_string()
        } else {
            neighbors.join("、")
        };

        let prompt = format!(
            "用一句话（≤30字）定义以下概念。概念名：{}，类型：{}，父概念：{}，关联概念：{}。",
            name,
            kind,
            if parent_name.is_empty() {
                "（无）"
            } else {
                parent_name.as_str()
            },
            neighbor_str
        );
        let desc_schema = json!({
            "type": "object",
            "properties": {
                "description": { "type": "string", "description": "一句话定义（≤30字）" }
            },
            "required": ["description"]
        });
        let desc = match crate::import::llm::structured_call(s, None, &prompt, &desc_schema) {
            Ok(v) => v
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or("")
                .trim()
                .to_string(),
            Err(_) => continue,
        };
        if desc.is_empty() || desc.len() > 60 {
            continue;
        }

        let conn = state.lock();
        let _ = conn.execute(
            "UPDATE ontology_concepts SET description = ?2, updated_at = datetime('now') WHERE id = ?1 AND (description IS NULL OR description = '')",
            rusqlite::params![id, desc],
        );
        backfilled += 1;
        changed_nodes.push(id.clone());
    }

    Ok((backfilled, changed_nodes))
}

pub fn discover_relations(
    state: &crate::db::DbState,
    s: &crate::import::llm::LlmSettings,
) -> Result<(usize, Vec<String>), String> {
    let sibling_pairs: Vec<(String, String, String, String)> = {
        let conn = state.lock();
        let mut stmt = conn
            .prepare(
                "SELECT a.id, a.name, b.id, b.name
                 FROM ontology_concepts a
                 JOIN ontology_concepts b ON a.parent_id = b.parent_id AND a.id < b.id
                 WHERE a.parent_id IS NOT NULL
                 AND NOT EXISTS (
                     SELECT 1 FROM concept_relations r
                     WHERE (r.from_concept_id = a.id AND r.to_concept_id = b.id)
                        OR (r.from_concept_id = b.id AND r.to_concept_id = a.id)
                 )
                 LIMIT 30",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };

    if sibling_pairs.is_empty() {
        return Ok((0, Vec::new()));
    }

    let pairs_desc: Vec<String> = sibling_pairs
        .iter()
        .enumerate()
        .map(|(i, (_, a, _, b))| format!("[{}] {} ↔ {}", i, a, b))
        .collect();
    let prompt = format!(
        "你是知识图谱关系发现器。以下概念对共享同一父节点但尚无直接关系边。判断每对之间是否存在语义关系。\n\n关系类型：part_of、measures、tested_by、uses、applies_to、located_in、produces、requires、related_to、equal。\n\n规则：\n- 仅当关系明确时才输出，不确定则不输出该对\n- 输出 JSON 数组，每项 {{\"index\": 编号, \"from\": \"起点名\", \"to\": \"终点名\", \"relation\": \"类型\"}}\n- 无关系则返回空数组\n\n概念对：\n{}",
        pairs_desc.join("\n")
    );
    let schema = json!({
        "type": "object",
        "properties": {
            "relations": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "index": { "type": "integer" },
                        "from": { "type": "string" },
                        "to": { "type": "string" },
                        "relation": { "type": "string" }
                    },
                    "required": ["index", "from", "to", "relation"]
                }
            }
        },
        "required": ["relations"]
    });

    let r = match crate::import::llm::structured_call(s, None, &prompt, &schema) {
        Ok(v) => v,
        Err(_) => return Ok((0, Vec::new())),
    };

    let valid: std::collections::HashSet<&str> = [
        "part_of",
        "measures",
        "tested_by",
        "uses",
        "applies_to",
        "located_in",
        "produces",
        "requires",
        "related_to",
        "equal",
    ]
    .iter()
    .copied()
    .collect();

    let mut discovered = 0;
    let mut changed_nodes: Vec<String> = Vec::new();
    let results = r
        .get("relations")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for item in &results {
        let idx = item
            .get("index")
            .and_then(|v| v.as_u64())
            .unwrap_or(u64::MAX) as usize;
        let rel = item.get("relation").and_then(|v| v.as_str()).unwrap_or("");
        if idx >= sibling_pairs.len() || !valid.contains(rel) {
            continue;
        }
        let (a_id, _, b_id, _) = &sibling_pairs[idx];
        let conn = state.lock();
        // WP-20：LLM 优化发现的边是自动来源（单源），默认 pending 待复核，不直接进召回
        let _ = conn.execute(
            "INSERT OR IGNORE INTO concept_relations (from_concept_id, to_concept_id, relation, confidence, source, status) VALUES (?1, ?2, ?3, 0.6, 'llm_optimize', 'pending')",
            rusqlite::params![a_id, b_id, rel],
        );
        discovered += 1;
        changed_nodes.push(a_id.clone());
        changed_nodes.push(b_id.clone());
    }

    Ok((discovered, changed_nodes))
}
