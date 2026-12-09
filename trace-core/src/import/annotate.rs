// ============================================================================
// 阶段① 标准条款标引（Rust 移植自 src/llm/graphs/standardIngestGraph.js）
// ----------------------------------------------------------------------------
// 流程：分批（8 条/批）→ LLM 结构化标引 → validate → 失败重试 ≤2 → finalize
// 批级 checkpoint：每批结果由调用方落库（get/save_batch_result），
// 断点续跑时已完成的批次直接复用，不重复调用 LLM。
// ============================================================================
use crate::import::llm::{self, LlmSettings};
use crate::prompt_guard::{head, untrusted};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Instant;

pub const BATCH_SIZE: usize = 8;
pub const MAX_RETRY: usize = 1;

fn chunk<T: Clone>(arr: Vec<T>, size: usize) -> Vec<Vec<T>> {
    let mut out = Vec::new();
    for item in arr.chunks(size) {
        out.push(item.to_vec());
    }
    out
}

/// 结构化输出 JSON schema（对应 JS clauseBatchAnnotationSchema）
pub fn batch_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "annotations": {
                "type": "array",
                "description": "与输入条款一一对应的标引结果",
                "items": {
                    "type": "object",
                    "properties": {
                        "clause_id": { "type": "string" },
                        "requirement_type": {
                            "type": "string",
                            "enum": ["mandatory", "conditional", "optional"],
                            "description": "mandatory=应/必须；conditional=当/若/视…而定；optional=可/宜"
                        },
                        "is_testable_item": {
                            "type": "boolean",
                            "description": "该条款是否定义了一个具体试验/检测/检查项目"
                        },
                        "trigger_condition": {
                            "type": ["string", "null"],
                            "description": "条件条款的触发条件原文，否则 null"
                        },
                        "test_requirement": {
                            "type": ["object", "null"],
                            "description": "可检测条款的试验要求，否则 null",
                            "properties": {
                                "item_name": { "type": "string", "description": "检测项目的规范名称" },
                                "item_aliases": {
                                    "type": "array",
                                    "items": { "type": "string" },
                                    "description": "常见别名/简称，2~5 个"
                                },
                                "test_method_ref": { "type": "string", "description": "试验方法或引用条款" },
                                "limits": {
                                    "type": "array",
                                    "description": "判定限值列表（无明确限值时为空数组）",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "apply_to": { "type": "string", "description": "该限值适用的对象/条件" },
                                            "type": { "type": "string", "enum": ["threshold", "qualitative"] },
                                            "accept_criteria": { "type": "string", "description": "判定口径，尽量引用标准原文" },
                                            "max_pct": { "type": ["number", "null"], "description": "可提取的数值百分比阈值，非百分比则为 null" }
                                        }
                                    }
                                },
                                "keywords": {
                                    "type": "array",
                                    "items": { "type": "string" },
                                    "description": "领域关键词，2~5 个"
                                }
                            }
                        },
                        "keywords": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "条款领域关键词，2~5 个"
                        },
                        "applies_to": {
                            "type": "object",
                            "description": "条款适用性标注",
                            "properties": {
                                "适用对象": {
                                    "type": ["string", "array"],
                                    "items": { "type": "string" },
                                    "description": "条款适用的对象/范围，多个用数组；通用条款填'通用'"
                                }
                            }
                        }
                    },
                    "required": ["clause_id", "requirement_type", "is_testable_item", "keywords", "applies_to"]
                }
            }
        },
        "required": ["annotations"]
    })
}

/// 标引 prompt（移植自 prompts.js stdAnnotatePrompt）
pub fn build_prompt(
    std_no: &str,
    std_name: &str,
    scope_note: Option<&str>,
    clauses: &[Value],
) -> String {
    let list: Vec<String> = clauses
        .iter()
        .map(|c| {
            let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
            let ch = c
                .get("chapter_title")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let title = c.get("title").and_then(|v| v.as_str()).unwrap_or("");
            let content = c
                .get("content")
                .and_then(|v| v.as_str())
                .unwrap_or("（无正文）");
            let cut = content
                .char_indices()
                .nth(800)
                .map(|(i, _)| i)
                .unwrap_or(content.len());
            format!(
                "- clause_id={}｜{}｜标题：{}\n  正文：{}",
                cid,
                ch,
                title,
                &content[..cut]
            )
        })
        .collect();
    let scope = scope_note
        .map(|s| format!("（{}）", untrusted(s)))
        .unwrap_or_default();
    format!(
        "{}标准：{}《{}》{}\n\n条款列表：\n{}\n\n标引规则：\n1. requirement_type：mandatory（含\"应/必须/不得/须\"）；conditional（含\"当/若/视…而定/以…为准\"）；optional（含\"可/宜\"）\n2. is_testable_item：条款定义了具体可验证/可检测/可检查的项目时为 true（总则、术语、引用标准、前言类为 false）\n3. trigger_condition：conditional 条款的触发条件原文，否则 null\n4. test_requirement（is_testable_item=true 时必填，否则 null）：\n   - item_name：检测/验证项目规范名称；item_aliases：常见别名/简称 2~5 个\n   - test_method_ref：试验/验证方法或引用条款\n   - limits：判定限值，每项 {{ apply_to: 适用对象/条件, type: threshold|qualitative, accept_criteria: 判定口径（引用原文）, max_pct: 数值百分比阈值（非百分比为 null） }}；无明确限值为空数组\n   - keywords：领域关键词 2~5 个\n5. keywords：条款领域关键词 2~5 个\n6. applies_to：维度名固定为「适用对象」，不得使用其他维度名（禁止「设备类型」「设备型式」等）。每条条款必须给出 applies_to，不得省略或填 null：标注该条款适用的对象/范围（每项 2~8 字，可多个）；通用条款填 {{ \"适用对象\": \"通用\" }}\n7. 只返回输入中给出的 clause_id，每条一个标引，不得遗漏、不得新增。",
        head("你是标准条款标引引擎。对下列标准条款逐条输出结构化标引。"),
        std_no,
        untrusted(std_name),
        scope,
        untrusted(&list.join("\n"))
    )
}

/// 取每个 clause_id 最后一条有效标引（重试产生的新结果覆盖旧的）
pub fn pick_valid(annotations: &[Value]) -> HashMap<String, Value> {
    let mut by_id = HashMap::new();
    for a in annotations {
        let cid = a.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
        if cid.is_empty() {
            continue;
        }
        let testable = a
            .get("is_testable_item")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let has_req = a
            .get("test_requirement")
            .map(|v| !v.is_null())
            .unwrap_or(false);
        if !testable || has_req {
            by_id.insert(cid.to_string(), a.clone());
        }
    }
    by_id
}

/// 校验：返回未通过校验的 clause_id 列表
pub fn validate(annotations: &[Value], clauses: &[Value]) -> Vec<String> {
    let by_id = pick_valid(annotations);
    clauses
        .iter()
        .filter_map(|c| {
            c.get("clause_id")
                .and_then(|v| v.as_str())
                .map(String::from)
        })
        .filter(|id| !by_id.contains_key(id))
        .collect()
}

/// 收尾：合并标引结果到条款（失败条款给默认值 + _annotation_status 标记）
pub fn finalize(clauses: &[Value], annotations: &[Value]) -> Vec<Value> {
    let by_id = pick_valid(annotations);
    clauses
        .iter()
        .map(|c| {
            let cid = c.get("clause_id").and_then(|v| v.as_str()).unwrap_or("");
            match by_id.get(cid) {
                None => {
                    let mut out = c.clone();
                    out["requirement_type"] = json!("conditional");
                    out["is_testable_item"] = json!(false);
                    out["trigger_condition"] = json!(null);
                    out["test_requirement"] = json!(null);
                    if !out.get("keywords").map(|k| k.is_array()).unwrap_or(false) {
                        out["keywords"] = json!([]);
                    }
                    out["applies_to"] = json!({ "适用对象": "通用" });
                    out["_annotation_status"] = json!("failed");
                    out
                }
                Some(a) => {
                    let mut out = c.clone();
                    if let Some(obj) = a.as_object() {
                        for (k, v) in obj {
                            if k != "clause_id" {
                                out[k.clone()] = v.clone();
                            }
                        }
                    }
                    out["_annotation_status"] = json!("ok");
                    out
                }
            }
        })
        .collect()
}

/// 执行阶段①标引（带批级 checkpoint + 取消检查）
/// - `get_batch_result(idx)`：读 checkpoint，返回该批已完成的标引数组（None 表示未完成）
/// - `save_batch_result(idx, anns)`：写 checkpoint
/// - `is_cancelled()`：取消检查（每批前调用）
/// - `on_batch(done, total, elapsed_secs)`：进度回调（含本批耗时秒数）
///
/// 返回全部标引结果（含重试补充）；取消时返回 Err("cancelled")
#[allow(clippy::too_many_arguments)]
pub fn run_annotate(
    s: &LlmSettings,
    std_no: &str,
    std_name: &str,
    scope_note: Option<&str>,
    clauses: &[Value],
    get_batch_result: impl Fn(usize) -> Option<Vec<Value>>,
    save_batch_result: impl Fn(usize, &Value),
    is_cancelled: impl Fn() -> bool,
    mut on_batch: impl FnMut(usize, usize, f64),
) -> Result<Vec<Value>, String> {
    let batches = chunk(clauses.to_vec(), BATCH_SIZE);
    let total = batches.len();
    let mut annotations: Vec<Value> = Vec::new();

    for (idx, batch) in batches.iter().enumerate() {
        if is_cancelled() {
            return Err("cancelled".into());
        }
        let t0 = Instant::now();
        let batch_anns = if let Some(saved) = get_batch_result(idx) {
            // 断点续跑：复用已完成批次
            saved
        } else {
            let prompt = build_prompt(std_no, std_name, scope_note, batch);
            let res = llm::structured_call(s, None, &prompt, &batch_schema())
                .map_err(|e| format!("标引批次 {} 失败: {}", idx + 1, e))?;
            let anns = res
                .get("annotations")
                .and_then(|a| a.as_array())
                .cloned()
                .unwrap_or_default();
            save_batch_result(idx, &json!(anns));
            anns
        };
        let elapsed = t0.elapsed().as_secs_f64();
        eprintln!(
            "[import] 标引批次 {}/{} 完成，耗时 {:.1}s",
            idx + 1,
            total,
            elapsed
        );
        annotations.extend(batch_anns);
        on_batch(idx + 1, total, elapsed);
    }

    // validate + 重试（≤ MAX_RETRY；重试批不单独 checkpoint，续跑时重做）
    let mut retry_count = 0;
    let mut failed = validate(&annotations, clauses);
    while !failed.is_empty() && retry_count < MAX_RETRY {
        if is_cancelled() {
            return Err("cancelled".into());
        }
        retry_count += 1;
        let failed_clauses: Vec<Value> = clauses
            .iter()
            .filter(|c| {
                failed
                    .iter()
                    .any(|f| f == c.get("clause_id").and_then(|v| v.as_str()).unwrap_or(""))
            })
            .cloned()
            .collect();
        // 分批重试：逐轮减半批大小，让模型更专注于困难条款
        // 第 1 轮: 4 条/批，第 2 轮: 2 条/批
        let retry_batch_size = (BATCH_SIZE / (1 << retry_count)).max(1);
        let retry_batches = chunk(failed_clauses, retry_batch_size);
        eprintln!(
            "[import] 标引校验发现 {} 条失败，分 {} 批重试（第 {} 次，{} 条/批）",
            failed.len(),
            retry_batches.len(),
            retry_count,
            retry_batch_size
        );
        for (r_idx, r_batch) in retry_batches.iter().enumerate() {
            if is_cancelled() {
                return Err("cancelled".into());
            }
            let t0 = Instant::now();
            let prompt = build_prompt(std_no, std_name, scope_note, r_batch);
            match llm::structured_call(s, None, &prompt, &batch_schema()) {
                Ok(res) => {
                    let elapsed = t0.elapsed().as_secs_f64();
                    let anns = res
                        .get("annotations")
                        .and_then(|a| a.as_array())
                        .cloned()
                        .unwrap_or_default();
                    eprintln!(
                        "[import] 重试标引批次 {}/{} 完成（第 {} 次），耗时 {:.1}s",
                        r_idx + 1,
                        retry_batches.len(),
                        retry_count,
                        elapsed
                    );
                    annotations.extend(anns);
                }
                Err(e) => {
                    let elapsed = t0.elapsed().as_secs_f64();
                    eprintln!(
                        "[import] 重试标引批次 {}/{} 失败（第 {} 次，{:.1}s）: {}",
                        r_idx + 1,
                        retry_batches.len(),
                        retry_count,
                        elapsed,
                        e
                    );
                }
            }
            // 更新进度：done 从主批次总数继续累加
            let elapsed = t0.elapsed().as_secs_f64();
            on_batch(total + r_idx + 1, total + retry_batches.len(), elapsed);
        }
        failed = validate(&annotations, clauses);
    }
    Ok(annotations)
}
