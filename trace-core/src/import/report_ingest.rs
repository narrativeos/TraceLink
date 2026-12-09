// ============================================================================
// 阶段② 报告标引（Rust 移植自 src/llm/graphs/reportIngestGraph.js）
// ----------------------------------------------------------------------------
// 输入：带 [P{n}] 页码标记的报告全文 + 章节结构（popo tree）
// 五阶段流水线（jobs.rs 编排，本模块提供 LLM 调用与分片）：
//   ① meta（首 4000 字，LLM）→ ② toc（章节结构，parse 阶段已产出）
//   → ③ toc_check（规则式校验 + 自动调整）→ ④ items（按章节逐批 LLM 提取）
//   → ⑤ 入库（dedup 按名称去重合并 measured_values → finalize RI-XXX 编号）
// 分片策略（章节为原子单位）：每章节一次 LLM 调用（标题与数据表同片），
//   单章节超限时才在章节内部回退表格感知字符切分——避免硬切把章节/表格
//   拦腰切断，导致 LLM 提取出「有名称无实测值」的空壳项 + 孤立子指标项。
// 批级 checkpoint：每批结果由调用方落库（get/save_batch_result，v2 格式），
// 断点续跑时已完成的批次直接复用，不重复调用 LLM。
// ============================================================================
use crate::import::llm::{self, LlmSettings};
use crate::import::traceview::ReportSection;
use crate::prompt_guard::{head, untrusted};
use serde_json::{json, Value};

/// 检测项提取分片大小（字符数，与 JS CHUNK_SIZE 一致）
pub const CHUNK_SIZE: usize = 5000;
/// 元数据提取使用的文本节选长度（与 JS extractMeta 一致）
pub const META_TEXT_LEN: usize = 4000;

/// 文本分片（按字符数切分；表格感知：边界落在 `<table>...</table>` 内部时，
/// 将本分片扩展到表格闭合处，避免表格被拦腰切断——切断后 LLM 在两个分片里
/// 各看到半张表，会提取出「有名称无实测值」的空壳项 + 孤立的子指标项）
pub fn chunk_text(text: &str, size: usize) -> Vec<String> {
    let n_chars = text.chars().count();
    if n_chars == 0 {
        return vec![String::new()];
    }
    // 字符下标 → 字节下标（含末尾 text.len()），避免每轮重复遍历
    let byte_at: Vec<usize> = text
        .char_indices()
        .map(|(b, _)| b)
        .chain(std::iter::once(text.len()))
        .collect();
    let mut out = Vec::new();
    let mut i = 0usize; // 当前分片起始（字符下标）
    while i < n_chars {
        let end_chars = (i + size).min(n_chars);
        let start_byte = byte_at[i];
        let mut end_byte = byte_at[end_chars];
        if end_byte < text.len() {
            let seg = &text[start_byte..end_byte];
            // 最后一个表格标记（<table 开 / </table> 闭；开标签可能被边界切断，
            // 从最后一个 '<' 起逐位对照全文判断）
            let mut last_marker: Option<(usize, bool)> = None; // (绝对位置, 是否开标签)
            let mut p = seg.rfind('<');
            while let Some(pos) = p {
                let abs = start_byte + pos;
                if text[abs..].starts_with("</table>") {
                    last_marker = Some((abs, false));
                    break;
                }
                if text[abs..].starts_with("<table") {
                    last_marker = Some((abs, true));
                    break;
                }
                p = seg[..pos].rfind('<');
            }
            // 最后一个表格标记是未闭合的 <table → 表格被切断，扩到全文中该表格的闭合处
            let unclosed = matches!(last_marker, Some((_, true)));
            if unclosed {
                if let Some(rel_close) = text[end_byte..].find("</table>") {
                    end_byte = (end_byte + rel_close + "</table>".len()).min(text.len());
                }
            }
        }
        out.push(text[start_byte..end_byte].to_string());
        i = text[..end_byte].chars().count();
    }
    out
}

/// 报告元数据 JSON schema（对应 JS reportMetaSchema）
pub fn meta_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "product_name": { "type": ["string", "null"] },
            "product_model": { "type": ["string", "null"] },
            "voltage_class": { "type": ["string", "null"] },
            "capacity": { "type": ["string", "null"] },
            "connection_group": { "type": ["string", "null"] },
            "tap_type": { "type": ["string", "null"] },
            "installation": { "type": ["string", "null"], "description": "安装场合，如『变电站主变』" },
            "manufacturer": { "type": ["string", "null"] },
            "test_date": { "type": ["string", "null"] },
            "received_date": { "type": ["string", "null"], "description": "接收日期（报告接收/送检日期）" },
            "report_date": { "type": ["string", "null"], "description": "报告日期（报告出具/签发日期）" },
            "test_env": { "type": ["string", "null"], "description": "试验环境，如『温度 18℃』" },
            "declared_standards": {
                "type": "array",
                "items": { "type": "string" },
                "description": "报告声明执行的标准编号列表"
            },
            "front_conclusion": { "type": ["string", "null"], "description": "报告给出的总体结论" },
            "domain": { "type": ["string", "null"], "description": "报告所属领域（如 电力、出版）；无法识别为 null" },
            "subject": {
                "type": "object",
                "description": "报告主题（用于标准适用性匹配）",
                "properties": {
                    "适用对象": {
                        "type": ["string", "array"],
                        "items": { "type": "string" },
                        "description": "报告涉及的对象/设备/材料类型，多个用数组"
                    }
                }
            }
        },
        "required": ["declared_standards", "subject"]
    })
}

/// 检测项 JSON schema（对应 JS reportItemsSchema）
pub fn items_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "test_items": {
                "type": "array",
                "description": "本片段中的检测项列表（无则为空数组）",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "检测项目名称" },
                        "section_ref": { "type": ["string", "null"], "description": "所属章节号，如『3』" },
                        "page_no": { "type": ["number", "null"], "description": "页码（可识别时）" },
                        "test_method": { "type": ["string", "null"], "description": "试验方法" },
                        "item_conclusion": { "type": ["string", "null"], "description": "单项结论，如『合格』" },
                        "measured_values": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "param": { "type": "string", "description": "参数名" },
                                    "value": { "type": "string", "description": "值（保留原文，含范围/三相值）" },
                                    "unit": { "type": ["string", "null"], "description": "单位（无则 null）" }
                                }
                            }
                        }
                    },
                    "required": ["name", "measured_values"]
                }
            }
        },
        "required": ["test_items"]
    })
}

/// 本体标引 JSON schema（concepts + properties，与标准侧 scope_schema 同构，无 scope_text）
pub fn ontology_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "concepts": {
                "type": "array",
                "description": "报告涉及的概念（设备/系统/材料），带上下级关系",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "概念规范名（2~8 字，具体设备/系统/材料）" },
                        "description": { "type": ["string", "null"], "description": "一句话定义（≤30字，说明该概念是什么）；无则 null" },
                        "parent": { "type": ["string", "null"], "description": "父概念名（表达上下级，如 变压器 的父是 电力）；无则 null" },
                        "kind": { "type": "string", "enum": ["equipment", "material", "system", "process", "generic"], "description": "概念类型" },
                        "aliases": { "type": "array", "items": { "type": "string" }, "description": "别名（如 主变）；无则 []" }
                    },
                    "required": ["name", "kind"]
                }
            },
            "properties": {
                "type": "array",
                "description": "被试设备的属性实测值（如 电压等级=110kV）；无则 []",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "属性名（如 电压等级）" },
                        "value": { "type": "string", "description": "属性值（如 110kV，保留原文）" },
                        "valueType": { "type": "string", "enum": ["enum", "ordered_enum", "range", "text"], "description": "值类型" },
                        "unit": { "type": ["string", "null"], "description": "单位（如 kV）；无则 null" }
                    },
                    "required": ["name", "value", "valueType"]
                }
            },
            "item_concepts": {
                "type": "array",
                "description": "检测项 → 所测概念（measures 边）；无则 []",
                "items": {
                    "type": "object",
                    "properties": {
                        "item": { "type": "string", "description": "检测项名称（必须与输入检测项名称一致）" },
                        "concept": { "type": "string", "description": "所测概念（来自概念清单）" },
                        "property": { "type": ["string", "null"], "description": "所测属性名（如 绝缘电阻）；无则 null" }
                    },
                    "required": ["item", "concept"]
                }
            }
        },
        "required": ["concepts", "properties", "item_concepts"]
    })
}

/// 元数据字段 → 中文标签（与 meta_schema 字段对齐）
/// 关键：prompt 里以「中文标签：值」行呈现，而非原始 JSON——
/// 原始 JSON 会让 LLM 把字段名（product_name/voltage_class）抄成属性名，
/// 与标准侧中文属性名（电压等级/额定容量）不一致，破坏属性级对齐。
fn meta_label(key: &str) -> &str {
    match key {
        "product_name" => "设备名称",
        "product_model" => "型号",
        "voltage_class" => "电压等级",
        "capacity" => "额定容量",
        "connection_group" => "接线组别",
        "tap_type" => "调压方式",
        "installation" => "安装场合",
        "manufacturer" => "制造厂",
        "test_date" => "试验日期",
        "test_env" => "试验环境",
        "declared_standards" => "声明标准",
        "front_conclusion" => "总体结论",
        "domain" => "领域",
        "subject" => "适用对象",
        _ => key,
    }
}

/// 元数据 → 可读键值行（「中文标签：值」，跳过 null/空值；数组用「、」连接）
pub fn format_meta_lines(meta: &Value) -> String {
    let obj = match meta.as_object() {
        Some(o) => o,
        None => return String::new(),
    };
    let mut lines: Vec<String> = Vec::new();
    for (key, val) in obj {
        if key == "report_no" || key == "domain_id" {
            continue; // 报告编号单独展示；domain_id 是内部 id
        }
        let text = match val {
            Value::String(s) => s.trim().to_string(),
            Value::Array(a) => a
                .iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("、"),
            Value::Object(o) => o
                .iter()
                .filter_map(|(k, v)| match v {
                    Value::String(s) => Some(format!("{}：{}", k, s.trim())),
                    Value::Array(a) => Some(format!(
                        "{}：{}",
                        k,
                        a.iter()
                            .filter_map(|x| x.as_str())
                            .collect::<Vec<_>>()
                            .join("、")
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("；"),
            _ => continue, // null / number 等跳过
        };
        if text.is_empty() {
            continue;
        }
        lines.push(format!("{}：{}", meta_label(key), text));
    }
    lines.join("\n")
}

/// 实体抽取 prompt 的「抽取规则」段（拼在 format! 字面量之后，避免单条超长字面量）
const ONTOLOGY_RULES: &str = "抽取规则：\n\
         - concepts：报告涉及的设备/系统/材料（被试设备及其主要部件/关联设备），每项含 name（2~8 字规范词）、description（一句话定义≤30字，必须填写，说明该概念是什么/做什么用）、parent（父概念名，表达上下级，如 变压器 的父是 电力）、kind、aliases（别名）。\
         若概念已在「当前本体」中，name 必须与之一致（复用）。parent 规则（强制）：每个概念必须有 parent（除非是顶级分类）；优先挂到已有概念下；部件的 parent 必须是所属设备；子试验的 parent 必须是父试验。\
         检测项名称可辅助判断涉及的设备部件（如「绕组直流电阻」提示 绕组）。\n\
         - properties：被试设备的属性值（如 电压等级=110kV、额定容量=31500kVA、制造厂=XX），取自元数据或正文中的铭牌/参数表，value 保留原文；name 用中文规范属性名（与元数据标签一致，如 电压等级/额定容量/制造厂，不要用英文字段名）；每项含 name、value、valueType（enum/ordered_enum/range/text）、unit。无则 []。\n\
         - item_concepts：每个检测项所测的概念（measures 边）。item 必须与「检测项名称」中的原文一致；concept 来自概念清单（如「绕组直流电阻」→ concept=绕组、property=直流电阻）；无法判断的检测项跳过。无则 []。\n\
         - 不得臆造：文本中未出现的填 []。";

/// 实体抽取 prompt：报告元数据（设备参数/主题）+ 检测项名称 + 开头正文，对齐已有本体
pub fn ontology_prompt(
    report_no: &str,
    meta: &Value,
    item_names: &[String],
    text: &str,
    existing_digest: &str,
) -> String {
    // 「（无）」是本引擎写的占位，不是文档内容 → 留在指令区；只有真有内容才进边界
    let items_line = if item_names.is_empty() {
        "（无）".to_string()
    } else {
        untrusted(&item_names.join("、"))
    };
    let meta_lines = format_meta_lines(meta);
    let meta_block = if meta_lines.is_empty() {
        "（无）".to_string()
    } else {
        untrusted(&meta_lines)
    };
    format!(
        "{}\
         报告编号：{}\n\
         报告元数据（设备参数/主题/结论）：\n{}\n\
         检测项名称：{}\n\
         报告开头正文：\n{}\n\n\
         当前本体概念（优先复用，避免重复创建）：\n{}\n\n\
         {}",
        head("你是报告实体抽取引擎。根据报告元数据、检测项和开头正文，提取报告涉及的实体（概念）及其属性值，并与已有本体对齐。"),
        report_no,
        meta_block,
        items_line,
        untrusted(text),
        untrusted(existing_digest),
        ONTOLOGY_RULES
    )
}

/// 提取报告实体标引（LLM；返回 { concepts, properties }，与标准侧 scope 结果同构）
/// 失败/无内容 → None（非致命，调用方跳过本体标引）
pub fn extract_report_ontology(
    s: &LlmSettings,
    report_no: &str,
    meta: &Value,
    item_names: &[String],
    content: &str,
    existing_digest: &str,
) -> Option<Value> {
    let text: String = content.chars().take(META_TEXT_LEN).collect();
    let prompt = ontology_prompt(report_no, meta, item_names, &text, existing_digest);
    let r = llm::structured_call(s, None, &prompt, &ontology_schema()).ok()?;

    let concepts: Vec<Value> = r
        .get("concepts")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    let name = c.get("name").and_then(|v| v.as_str())?.trim().to_string();
                    if name.is_empty() {
                        return None;
                    }
                    let desc = c.get("description").and_then(|v| v.as_str()).map(|d| d.trim().to_string()).filter(|d| !d.is_empty());
                    Some(json!({
                        "name": name,
                        "description": desc,
                        "parentId": c.get("parent").and_then(|v| v.as_str()).map(String::from),
                        "kind": c.get("kind").and_then(|v| v.as_str()).unwrap_or("equipment").to_string(),
                        "aliases": c.get("aliases").and_then(|v| v.as_array()).cloned().unwrap_or_default(),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    let properties: Vec<Value> = r
        .get("properties")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    let name = p.get("name").and_then(|v| v.as_str())?.trim().to_string();
                    let value = p.get("value").and_then(|v| v.as_str())?.to_string();
                    if name.is_empty() {
                        return None;
                    }
                    Some(json!({
                        "name": name,
                        "value": value,
                        "valueType": p.get("valueType").and_then(|v| v.as_str()).unwrap_or("text").to_string(),
                        "unit": p.get("unit").and_then(|v| v.as_str()).map(String::from),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();

    let item_concepts: Vec<Value> =
        r.get("item_concepts")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                .filter_map(|ic| {
                    let item = ic.get("item").and_then(|v| v.as_str())?.trim().to_string();
                    let concept = ic.get("concept").and_then(|v| v.as_str())?.trim().to_string();
                    if item.is_empty() || concept.is_empty() {
                        return None;
                    }
                    Some(json!({
                        "item": item,
                        "concept": concept,
                        "property": ic.get("property").and_then(|v| v.as_str()).map(String::from),
                    }))
                })
                .collect()
            })
            .unwrap_or_default();

    if concepts.is_empty() && properties.is_empty() && item_concepts.is_empty() {
        return None;
    }
    Some(json!({ "concepts": concepts, "properties": properties, "item_concepts": item_concepts }))
}

// ===== P4b 报告侧 ontology 拆分：A 段（概念/属性，不依赖检测项）+ B 段（measures 边，依赖检测项）=====
// 拆分动机：原单次调用把「概念/属性」与「检测项 measures 边」混在一起，被迫排在 items 之后；
// 拆开后 A 段可前移到 items 之前（概念先就绪，供统一 schema / 条款级判定使用），B 段留在 items 之后。
// 保留 extract_report_ontology（合并版）供 run_report_ontology_stage 重跑使用。

/// A 段：概念 + 属性抽取 prompt（不含检测项名称、不含 item_concepts）
pub fn concepts_prompt(report_no: &str, meta: &Value, text: &str, existing_digest: &str) -> String {
    let meta_lines = format_meta_lines(meta);
    let meta_block = if meta_lines.is_empty() {
        "（无）".to_string()
    } else {
        untrusted(&meta_lines)
    };
    format!(
        "{}\
         报告编号：{}\n\
         报告元数据（设备参数/主题/结论）：\n{}\n\
         报告开头正文：\n{}\n\n\
         当前本体概念（优先复用，避免重复创建）：\n{}\n\n\
         抽取规则：\n\
         - concepts：报告涉及的设备/系统/材料（被试设备及其主要部件/关联设备），每项含 name（2~8 字规范词）、description（一句话定义≤30字，必须填写，说明该概念是什么/做什么用）、parent（父概念名，表达上下级，如 变压器 的父是 电力）、kind、aliases（别名）。\
         若概念已在「当前本体」中，name 必须与之一致（复用）。parent 规则（强制）：每个概念必须有 parent（除非是顶级分类）；优先挂到已有概念下；部件的 parent 必须是所属设备；子试验的 parent 必须是父试验。\n\
         - properties：被试设备的属性值（如 电压等级=110kV、额定容量=31500kVA、制造厂=XX），取自元数据或正文中的铭牌/参数表，value 保留原文；name 用中文规范属性名（与元数据标签一致，如 电压等级/额定容量/制造厂，不要用英文字段名）；每项含 name、value、valueType（enum/ordered_enum/range/text）、unit。无则 []。\n\
         - 不得臆造：文本中未出现的填 []。",
        head("你是报告实体抽取引擎。根据报告元数据和开头正文，提取报告涉及的实体（概念）及其属性值，并与已有本体对齐。"),
        report_no,
        meta_block,
        untrusted(text),
        untrusted(existing_digest)
    )
}

/// A 段 schema：concepts + properties（不含 item_concepts）
pub fn concepts_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "concepts": {
                "type": "array",
                "description": "报告涉及的概念（设备/系统/材料），带上下级关系",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "概念规范名（2~8 字）" },
                        "description": { "type": ["string", "null"], "description": "一句话定义（≤30字，必须填写，说明该概念是什么/做什么用）；仅当完全无法判断时填 null" },
                        "parent": { "type": ["string", "null"], "description": "父概念名；无则 null" },
                        "kind": { "type": "string", "enum": ["equipment", "material", "system", "process", "generic"], "description": "概念类型" },
                        "aliases": { "type": "array", "items": { "type": "string" }, "description": "别名；无则 []" }
                    },
                    "required": ["name", "kind"]
                }
            },
            "properties": {
                "type": "array",
                "description": "被试设备的属性实测值；无则 []",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "属性名（如 电压等级）" },
                        "value": { "type": "string", "description": "属性值（保留原文）" },
                        "valueType": { "type": "string", "enum": ["enum", "ordered_enum", "range", "text"], "description": "值类型" },
                        "unit": { "type": ["string", "null"], "description": "单位；无则 null" }
                    },
                    "required": ["name", "value", "valueType"]
                }
            }
        },
        "required": ["concepts", "properties"]
    })
}

/// A 段：抽取报告概念 + 属性（LLM；返回 { concepts, properties }）。失败/无内容 → None
pub fn extract_report_concepts(
    s: &LlmSettings,
    report_no: &str,
    meta: &Value,
    content: &str,
    existing_digest: &str,
) -> Option<Value> {
    let text: String = content.chars().take(META_TEXT_LEN).collect();
    let prompt = concepts_prompt(report_no, meta, &text, existing_digest);
    let r = llm::structured_call(s, None, &prompt, &concepts_schema()).ok()?;

    let concepts: Vec<Value> = r
        .get("concepts")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    let name = c.get("name").and_then(|v| v.as_str())?.trim().to_string();
                    if name.is_empty() {
                        return None;
                    }
                    Some(json!({
                        "name": name,
                        "description": c.get("description").and_then(|v| v.as_str()).map(String::from),
                        "parent": c.get("parent").and_then(|v| v.as_str()).map(String::from),
                        "kind": c.get("kind").and_then(|v| v.as_str()).unwrap_or("generic").to_string(),
                        "aliases": c.get("aliases").cloned().unwrap_or_default(),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    let properties: Vec<Value> = r
        .get("properties")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    let name = p.get("name").and_then(|v| v.as_str())?.trim().to_string();
                    let value = p.get("value").and_then(|v| v.as_str())?.to_string();
                    if name.is_empty() {
                        return None;
                    }
                    Some(json!({
                        "name": name,
                        "value": value,
                        "valueType": p.get("valueType").and_then(|v| v.as_str()).unwrap_or("text").to_string(),
                        "unit": p.get("unit").and_then(|v| v.as_str()).map(String::from),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();

    if concepts.is_empty() && properties.is_empty() {
        return None;
    }
    Some(json!({ "concepts": concepts, "properties": properties }))
}

/// B 段：检测项 measures 边 prompt（需检测项名 + 概念清单；concept 必须来自清单）
pub fn measures_prompt(report_no: &str, item_names: &[String], concept_names: &[String]) -> String {
    let items_line = if item_names.is_empty() {
        "（无）".to_string()
    } else {
        untrusted(&item_names.join("、"))
    };
    let concepts_line = if concept_names.is_empty() {
        "（无）".to_string()
    } else {
        untrusted(&concept_names.join("、"))
    };
    format!(
        "{}\
         报告编号：{}\n\
         检测项名称：{}\n\
         可用概念清单：{}\n\n\
         抽取规则：\n\
         - item_concepts：每个检测项所测的概念。item 必须与「检测项名称」中的原文一致；concept 必须来自「可用概念清单」（如「绕组直流电阻」→ concept=绕组、property=直流电阻）；无法判断的检测项跳过。无则 []。\n\
         - 不得臆造：concept 不得是清单外的词。",
        head("你是报告检测项本体标引引擎。为下列检测项标注其「所测概念」（measures 边），concept 必须来自给定概念清单。"),
        report_no,
        items_line,
        concepts_line
    )
}

/// B 段 schema：item_concepts only
pub fn measures_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "item_concepts": {
                "type": "array",
                "description": "检测项 → 所测概念（measures 边）；无则 []",
                "items": {
                    "type": "object",
                    "properties": {
                        "item": { "type": "string", "description": "检测项名称（必须与输入检测项名称一致）" },
                        "concept": { "type": "string", "description": "所测概念（必须来自可用概念清单）" },
                        "property": { "type": ["string", "null"], "description": "所测属性名；无则 null" }
                    },
                    "required": ["item", "concept"]
                }
            }
        },
        "required": ["item_concepts"]
    })
}

/// B 段：抽取检测项 measures 边（LLM；返回 { item_concepts }）。失败/无内容 → None
pub fn extract_item_measures(
    s: &LlmSettings,
    report_no: &str,
    item_names: &[String],
    concept_names: &[String],
) -> Option<Value> {
    let prompt = measures_prompt(report_no, item_names, concept_names);
    let r = llm::structured_call(s, None, &prompt, &measures_schema()).ok()?;

    let item_concepts: Vec<Value> =
        r.get("item_concepts")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                .filter_map(|ic| {
                    let item = ic.get("item").and_then(|v| v.as_str())?.trim().to_string();
                    let concept = ic.get("concept").and_then(|v| v.as_str())?.trim().to_string();
                    if item.is_empty() || concept.is_empty() {
                        return None;
                    }
                    Some(json!({
                        "item": item,
                        "concept": concept,
                        "property": ic.get("property").and_then(|v| v.as_str()).map(String::from),
                    }))
                })
                .collect()
            })
            .unwrap_or_default();

    if item_concepts.is_empty() {
        return None;
    }
    Some(json!({ "item_concepts": item_concepts }))
}

/// 元数据提取 prompt（移植自 prompts.js reportMetaPrompt）
pub fn meta_prompt(report_no: &str, text: &str) -> String {
    format!(
        "{}报告编号：{}\n报告文本（节选）：\n{}\n\n提取规则：\n- subject.适用对象：报告涉及的对象/设备/材料类型（数组，每项 2~8 字）\n- domain：报告所属领域（2~4 个汉字，如\"电力\"、\"出版\"）；无法识别为 null\n- declared_standards：报告声明执行/依据的标准编号（保留原文写法）\n- front_conclusion：报告给出的总体结论（如\"合格\"）\n- 设备参数（product_name/product_model/voltage_class/capacity/manufacturer/test_date 等）：文本含设备参数表或铭牌信息时提取，保留原文\n- received_date：接收日期/送检日期（如\"2024-03-10\"），文本未出现为 null\n- report_date：报告日期/签发日期（如\"2024-03-20\"），文本未出现为 null\n- 文本中未出现的字段填 null（数组字段填空数组），不得臆造",
        head("你是报告解析引擎。从下列报告文本中提取报告元数据。"),
        report_no,
        untrusted(text)
    )
}

/// 检测项提取 prompt（移植自 prompts.js reportItemsPrompt；章节感知：告知当前章节标题）
pub fn items_prompt(report_no: &str, section_title: &str, chunk: &str) -> String {
    let section_line = if section_title.trim().is_empty() {
        String::new()
    } else {
        format!("当前章节：{}\n", untrusted(section_title))
    };
    format!(
        "{}报告编号：{}\n{}\n文本片段：\n{}\n\n提取规则：\n- 只提取真实检测/试验/验证项目（含实测数据或检查结论的条目），不提取总则、签名页、总体结论页\n- name：检测/验证项目名称（保留原文）\n- section_ref：所属章节号（如 \"3\"；优先取「当前章节」标题的数字前缀），无法识别为 null\n- page_no：页码（片段中带页码标记时提取），否则 null\n- test_method：试验/验证方法（如\"直流电桥法\"），未提及为 null\n- item_conclusion：单项结论（如\"合格\"），未提及为 null\n- measured_values：实测值列表 {{param: 参数名, value: 值（保留原文，含范围/三相值）, unit: 单位（无则 null）}}\n- 同一项目跨片段重复出现时，按本片段内容提取即可（后续会去重合并）",
        head("你是报告解析引擎。从下列报告文本片段中提取全部检测/验证项目。"),
        report_no,
        section_line,
        untrusted(chunk)
    )
}

fn norm(s: &str) -> String {
    s.replace(char::is_whitespace, "")
}

/// 按名称去重合并（跨分片重复提取的项目合并 measured_values，移植自 JS validate 节点）
pub fn dedup_items(items: &[Value]) -> Vec<Value> {
    let mut by_name: Vec<(String, Value)> = Vec::new();
    for it in items {
        let name = it.get("name").and_then(|v| v.as_str()).unwrap_or("");
        if name.is_empty() {
            continue;
        }
        let key = norm(name);
        match by_name.iter_mut().find(|(k, _)| *k == key) {
            None => {
                let mut merged = it.clone();
                if !merged
                    .get("measured_values")
                    .map(|v| v.is_array())
                    .unwrap_or(false)
                {
                    merged["measured_values"] = json!([]);
                }
                by_name.push((key, merged));
            }
            Some((_, prev)) => {
                let seen: std::collections::HashSet<String> = prev
                    .get("measured_values")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .map(|v| {
                                format!(
                                    "{}|{}",
                                    norm(v.get("param").and_then(|x| x.as_str()).unwrap_or("")),
                                    norm(v.get("value").and_then(|x| x.as_str()).unwrap_or(""))
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let new_vals = it
                    .get("measured_values")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                if let Some(arr) = prev
                    .get_mut("measured_values")
                    .and_then(|v| v.as_array_mut())
                {
                    for v in &new_vals {
                        let k = format!(
                            "{}|{}",
                            norm(v.get("param").and_then(|x| x.as_str()).unwrap_or("")),
                            norm(v.get("value").and_then(|x| x.as_str()).unwrap_or(""))
                        );
                        if !seen.contains(&k) {
                            arr.push(v.clone());
                        }
                    }
                }
                // 补全缺失字段（字符串判空，数字/对象判 null）
                for f in ["section_ref", "page_no", "test_method", "item_conclusion"] {
                    let has = prev
                        .get(f)
                        .map(|v| !v.is_null() && v.as_str().map(|s| !s.is_empty()).unwrap_or(true))
                        .unwrap_or(false);
                    if !has {
                        if let Some(v) = it.get(f) {
                            if !v.is_null() {
                                prev[f] = v.clone();
                            }
                        }
                    }
                }
            }
        }
    }
    by_name.into_iter().map(|(_, v)| v).collect()
}

/// 收尾：元数据 + 去重检测项 → 报告对象（RI-XXX 编号，移植自 JS finalize 节点）
pub fn finalize_report(report_no: &str, meta: &Value, items: &[Value]) -> Value {
    let test_items: Vec<Value> = items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            json!({
                "item_id": format!("RI-{:03}", i + 1),
                "name": it.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                "section_ref": it.get("section_ref").and_then(|v| v.as_str()),
                "page_no": it.get("page_no").and_then(|v| v.as_i64()),
                "test_method": it.get("test_method").and_then(|v| v.as_str()),
                "item_conclusion": it.get("item_conclusion").and_then(|v| v.as_str()),
                "measured_values": it.get("measured_values").and_then(|v| v.as_array()).cloned().unwrap_or_default()
            })
        })
        .collect();
    let get = |k: &str| meta.get(k).cloned().unwrap_or(Value::Null);
    json!({
        "report_no": report_no,
        "product_name": get("product_name"),
        "product_model": get("product_model"),
        "voltage_class": get("voltage_class"),
        "capacity": get("capacity"),
        "connection_group": get("connection_group"),
        "tap_type": get("tap_type"),
        "installation": get("installation"),
        "manufacturer": get("manufacturer"),
        "test_date": get("test_date"),
        "received_date": get("received_date"),
        "report_date": get("report_date"),
        "test_env": get("test_env"),
        "declared_standards": meta.get("declared_standards").and_then(|v| v.as_array()).cloned().unwrap_or_default(),
        "front_conclusion": get("front_conclusion"),
        "domain": get("domain"),
        "subject": if meta.get("subject").map(|v| v.is_object()).unwrap_or(false) {
            meta["subject"].clone()
        } else {
            json!({ "设备类型": [], "设备型式": null })
        },
        "test_items": test_items
    })
}

/// v2 批 checkpoint 格式：{"v":2, "items":[...]}
/// （v1 为裸数组 = 旧的打包分片布局；batch_idx 语义已变，续跑时视为未命中重新提取）
pub fn wrap_batch_v2(items: &[Value]) -> Value {
    json!({ "v": 2, "items": items })
}

/// 解析 v2 批 checkpoint；非 v2 格式（旧布局残留）→ None（调用方重新提取）
pub fn unwrap_batch_v2(saved: &Value) -> Option<Vec<Value>> {
    if saved.get("v").and_then(|v| v.as_i64()) == Some(2) {
        saved.get("items").and_then(|v| v.as_array()).cloned()
    } else {
        None
    }
}

/// 章节批次计划：(batch_idx, section_idx, chunk_text)
/// batch 0 预留给 meta；每章节未超限占 1 批，超限章节内部表格感知切分为多批。
/// 计划由章节结构确定性推导（同一任务续跑时 batch_idx 与章节的对应关系不变）
pub fn plan_section_batches(sections: &[ReportSection]) -> Vec<(usize, usize, String)> {
    let mut plan: Vec<(usize, usize, String)> = Vec::new();
    let mut idx = 1;
    for (si, s) in sections.iter().enumerate() {
        let chunks = if s.text.chars().count() > CHUNK_SIZE {
            chunk_text(&s.text, CHUNK_SIZE)
        } else {
            vec![s.text.clone()]
        };
        for c in chunks {
            plan.push((idx, si, c));
            idx += 1;
        }
    }
    plan
}

/// 提取报告元数据（导入阶段①；batch 0 checkpoint；失败回退空元数据不阻塞）
pub fn extract_meta(
    s: &LlmSettings,
    report_no: &str,
    content: &str,
    get_batch_result: impl Fn(usize) -> Option<Value>,
    save_batch_result: impl Fn(usize, &Value),
    is_cancelled: impl Fn() -> bool,
) -> Result<Value, String> {
    if is_cancelled() {
        return Err("cancelled".into());
    }
    let meta: Value = if let Some(saved) = get_batch_result(0) {
        if saved.is_object() {
            saved // 断点续跑：复用已提取结果
        } else {
            json!({})
        }
    } else {
        let text: String = content.chars().take(META_TEXT_LEN).collect();
        match llm::structured_call(s, None, &meta_prompt(report_no, &text), &meta_schema()) {
            Ok(v) if v.is_object() => {
                save_batch_result(0, &v);
                v
            }
            Ok(_) => json!({}),
            Err(e) => {
                // 元数据失败不阻塞（与标准 meta 阶段一致：回退空元数据）
                eprintln!("[import] 报告元数据提取失败（使用空元数据）: {}", e);
                json!({})
            }
        }
    };
    Ok(meta)
}

/// 按章节提取检测项（导入阶段④；batch 1..N checkpoint，每章节子分片一批）
/// - `on_batch(done, total, section_idx, section_count, section_title)`：每批完成后的进度回调
/// - `on_section(section_idx, section_count, section_title, item_count)`：每章节完成后的回调（更新阶段成果）
///
/// 返回去重合并后的检测项列表（跨章节重复项合并 measured_values）；取消时返回 Err("cancelled")
#[allow(clippy::too_many_arguments)]
pub fn extract_items_by_sections(
    s: &LlmSettings,
    report_no: &str,
    sections: &[ReportSection],
    get_batch_result: impl Fn(usize) -> Option<Value>,
    save_batch_result: impl Fn(usize, &Value),
    is_cancelled: impl Fn() -> bool,
    on_batch: impl Fn(usize, usize, usize, usize, String),
    mut on_section: impl FnMut(usize, usize, String, usize),
) -> Result<Vec<Value>, String> {
    let plan = plan_section_batches(sections);
    let total = plan.len();
    let mut done = 0usize;
    let mut items: Vec<Value> = Vec::new();

    for (si, sec) in sections.iter().enumerate() {
        let sec_start = items.len();
        for (idx, _bsi, chunk) in plan.iter().filter(|p| p.1 == si) {
            if is_cancelled() {
                return Err("cancelled".into());
            }
            let batch_items: Vec<Value> =
                match get_batch_result(*idx).and_then(|v| unwrap_batch_v2(&v)) {
                    Some(arr) => arr, // 断点续跑：复用已提取结果
                    None => {
                        let res = llm::structured_call(
                            s,
                            None,
                            &items_prompt(report_no, &sec.title, chunk),
                            &items_schema(),
                        )
                        .map_err(|e| format!("检测项提取批次 {} 失败: {}", idx, e))?;
                        let arr = res
                            .get("test_items")
                            .and_then(|a| a.as_array())
                            .cloned()
                            .unwrap_or_default();
                        save_batch_result(*idx, &wrap_batch_v2(&arr));
                        arr
                    }
                };
            items.extend(batch_items);
            done += 1;
            on_batch(done, total, si, sections.len(), sec.title.clone());
        }
        on_section(
            si,
            sections.len(),
            sec.title.clone(),
            items.len() - sec_start,
        );
    }

    Ok(dedup_items(&items))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_split_concepts_and_measures_prompts() {
        // A 段：概念/属性 prompt 不含检测项、不含 item_concepts
        let p = concepts_prompt(
            "RPT-1",
            &json!({ "voltage_class": "110kV" }),
            "正文…",
            "（空本体）",
        );
        assert!(p.contains("报告编号：RPT-1"));
        assert!(p.contains("电压等级：110kV")); // 元数据以中文标签呈现
        assert!(!p.contains("检测项名称")); // A 段不依赖检测项
        assert!(!p.contains("item_concepts"));

        // A 段 schema 只要求 concepts + properties
        let cs = concepts_schema();
        assert!(cs["required"]
            .as_array()
            .unwrap()
            .contains(&json!("concepts")));
        assert!(cs["required"]
            .as_array()
            .unwrap()
            .contains(&json!("properties")));
        assert!(cs["properties"].get("item_concepts").is_none());

        // B 段：measures prompt 含检测项名 + 概念清单
        let m = measures_prompt(
            "RPT-1",
            &["绕组直流电阻".into()],
            &["绕组".into(), "变压器".into()],
        );
        assert!(m.contains("绕组直流电阻"));
        assert!(m.contains("绕组、变压器"));
        assert!(m.contains("item_concepts"));

        // B 段 schema 只要求 item_concepts
        let ms = measures_schema();
        assert!(ms["required"]
            .as_array()
            .unwrap()
            .contains(&json!("item_concepts")));
        assert!(ms["properties"].get("concepts").is_none());
    }

    #[test]
    fn test_ontology_prompt() {
        let meta = json!({
            "product_name": "油浸式变压器",
            "voltage_class": "110kV",
            "declared_standards": ["GB 1094.1"]
        });
        let p = ontology_prompt(
            "RPT-001",
            &meta,
            &["绕组直流电阻".to_string(), "绝缘电阻".to_string()],
            "报告正文节选",
            "变压器\n  套管（父：变压器）",
        );
        assert!(p.contains("RPT-001"));
        assert!(p.contains("绕组直流电阻、绝缘电阻"));
        assert!(p.contains("套管（父：变压器）"));
        assert!(p.contains("110kV")); // 元数据 JSON 注入
        assert!(p.contains("不得臆造"));
        // 无检测项时占位
        let p2 = ontology_prompt(
            "RPT-002",
            &json!({}),
            &[],
            "正文",
            "（本体为空，请新建概念）",
        );
        assert!(p2.contains("检测项名称：（无）"));
    }

    #[test]
    fn test_chunk_text() {
        assert_eq!(chunk_text("", 10), vec![String::new()]);
        let c = chunk_text("abcdef", 4);
        assert_eq!(c, vec!["abcd".to_string(), "ef".to_string()]);
        // 中文按字符切分（不按字节）
        let c = chunk_text("一二三四五", 2);
        assert_eq!(
            c,
            vec!["一二".to_string(), "三四".to_string(), "五".to_string()]
        );
    }

    #[test]
    fn test_chunk_text_table_aware() {
        let table = "<table><tr><td>A</td></tr></table>";
        // 边界切断表格 → 扩展到表格闭合处（整表落在同一分片）
        let text = format!("xxxx{}", table);
        let c = chunk_text(&text, 8);
        assert_eq!(c, vec![text.clone()]);
        // 分片拼接后与原文一致（不丢字、不重复）
        assert_eq!(c.concat(), text);
        // 边界落在两表之间（无未闭合表格）→ 不扩展，按原大小切分（table 长 34，size 36 → 边界在 "zzzz" 中间）
        let text2 = format!("{}zzzz{}", table, table);
        let c2 = chunk_text(&text2, 36);
        assert_eq!(c2[0], format!("{}zz", table));
        assert_eq!(c2.concat(), text2);
        // 表格未闭合（脏数据）→ 不扩展，保持原切分（防死循环）
        let text3 = "xxxx<table><tr><td>A</td></tr>".to_string();
        let c3 = chunk_text(&text3, 8);
        assert_eq!(c3.concat(), text3);
        // 每个分片内表格标签配对（除脏数据场景外）
        for ch in chunk_text(&format!("aaa{}", table), 5) {
            assert_eq!(ch.matches("<table").count(), ch.matches("</table>").count());
        }
    }

    #[test]
    fn test_plan_section_batches() {
        let sec = |title: &str, text: &str| ReportSection {
            title: title.into(),
            page: Some(1),
            text: text.into(),
        };
        // 空章节列表 → 空计划
        assert!(plan_section_batches(&[]).is_empty());
        // 未超限章节各占 1 批，batch_idx 从 1 起（0 留给 meta）
        let sections = vec![sec("1.A", "alpha"), sec("2.B", "beta")];
        let plan = plan_section_batches(&sections);
        assert_eq!(plan.len(), 2);
        assert_eq!((plan[0].0, plan[0].1), (1, 0));
        assert_eq!((plan[1].0, plan[1].1), (2, 1));
        assert_eq!(plan[0].2, "alpha");
        // 超限章节（> CHUNK_SIZE）内部表格感知切分为多批（同章节连续 batch_idx）
        let big = "x".repeat(CHUNK_SIZE + 100);
        let plan = plan_section_batches(&[sec("1.大", &big), sec("2.小", "ok")]);
        assert!(plan.len() > 2);
        assert!(plan
            .iter()
            .take_while(|p| p.1 == 0)
            .all(|p| p.0 < plan.iter().find(|p| p.1 == 1).unwrap().0));
        // 章节内分片拼接还原（不丢字）
        let joined: String = plan
            .iter()
            .filter(|p| p.1 == 0)
            .map(|p| p.2.as_str())
            .collect::<Vec<_>>()
            .join("");
        assert_eq!(joined, big);
    }

    #[test]
    fn test_batch_v2_wrap_unwrap() {
        let items = vec![json!({ "name": "直流电阻" })];
        let wrapped = wrap_batch_v2(&items);
        assert_eq!(unwrap_batch_v2(&wrapped), Some(items.clone()));
        // v1 裸数组（旧布局残留）→ None（重新提取）
        assert_eq!(unwrap_batch_v2(&json!(items)), None);
        // 非 v2 对象 → None
        assert_eq!(unwrap_batch_v2(&json!({ "v": 1, "items": items })), None);
    }

    #[test]
    fn test_dedup_items() {
        let items = vec![
            json!({ "name": "直流电阻", "measured_values": [{ "param": "A相", "value": "1.2", "unit": "mΩ" }], "page_no": 3 }),
            json!({ "name": "直流 电阻", "measured_values": [{ "param": "A相", "value": "1.2", "unit": "mΩ" }, { "param": "B相", "value": "1.3", "unit": "mΩ" }], "test_method": "直流电桥法" }),
            json!({ "name": "绝缘电阻", "measured_values": [] }),
            json!({ "name": "", "measured_values": [] }),
        ];
        let out = dedup_items(&items);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["name"], "直流电阻");
        // 重复值不合并，新值追加
        assert_eq!(out[0]["measured_values"].as_array().unwrap().len(), 2);
        // 缺失字段补全
        assert_eq!(out[0]["test_method"], "直流电桥法");
        assert_eq!(out[0]["page_no"], 3);
    }

    #[test]
    fn test_finalize_report() {
        let meta = json!({
            "product_name": "主变压器",
            "declared_standards": ["GB/T 1094"],
            "subject": { "适用对象": ["油浸式变压器"] },
            "front_conclusion": "合格"
        });
        let items = vec![
            json!({ "name": "直流电阻", "page_no": 3 }),
            json!({ "name": "绝缘电阻" }),
        ];
        let r = finalize_report("洛口主变试验报告", &meta, &items);
        assert_eq!(r["report_no"], "洛口主变试验报告");
        assert_eq!(r["product_name"], "主变压器");
        assert_eq!(r["test_items"].as_array().unwrap().len(), 2);
        assert_eq!(r["test_items"][0]["item_id"], "RI-001");
        assert_eq!(r["test_items"][1]["item_id"], "RI-002");
        assert_eq!(r["test_items"][1]["page_no"], Value::Null);
        // meta 缺失 → 空元数据不报错
        let r2 = finalize_report("x", &json!({}), &[]);
        assert_eq!(r2["test_items"].as_array().unwrap().len(), 0);
        assert!(r2["subject"].is_object());
    }

    /// 单批次检测项提取调试（开发工具）：设 TRACELINK_DB 时，对指定批次直接调 LLM
    /// 用法：TRACELINK_DB="..." TRACELINK_E2E_PROJECT="洛口主变试验报告_6" TRACELINK_E2E_BATCH=11 \
    ///       cargo test debug_items_batch -- --nocapture
    #[test]
    fn test_debug_items_batch_if_env_set() {
        let db_path = match std::env::var("TRACELINK_DB") {
            Ok(p) => p,
            Err(_) => {
                eprintln!("SKIP: 未设 TRACELINK_DB");
                return;
            }
        };
        let home = std::env::var("HOME").unwrap_or_default();
        let want = std::env::var("TRACELINK_E2E_PROJECT")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "洛口主变试验报告_6".into());
        let batch_no: usize = std::env::var("TRACELINK_E2E_BATCH")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(11);
        let project = std::path::Path::new(&home).join(".TraceView").join(&want);
        assert!(project.is_dir(), "测试项目不存在: {}", project.display());

        let conn = rusqlite::Connection::open(&db_path).expect("无法打开真实 DB");
        let s = llm::load_settings(&conn).expect("LLM 设置加载失败");
        let parsed = crate::import::traceview::parse_report(&project).expect("解析失败");
        let plan = plan_section_batches(&parsed.sections);
        let entry = plan
            .iter()
            .find(|p| p.0 == batch_no)
            .unwrap_or_else(|| panic!("批次 {} 不存在（共 {} 批）", batch_no, plan.len()));
        let (idx, si, chunk) = entry;
        let sec = &parsed.sections[*si];
        println!(
            "[dbg-batch] 批次 {} | 章节 {} 「{}」| 分片 {} 字",
            idx,
            si + 1,
            sec.title,
            chunk.chars().count()
        );
        let prompt = items_prompt(&parsed.report_no, &sec.title, chunk);
        match llm::structured_call(&s, None, &prompt, &items_schema()) {
            Ok(v) => {
                let n = v
                    .get("test_items")
                    .and_then(|a| a.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0);
                println!("[dbg-batch] 成功：{} 个检测项", n);
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            }
            Err(e) => {
                println!("[dbg-batch] 失败：{}", e);
            }
        }
    }

    /// format_meta_lines：元数据 → 「中文标签：值」行（跳过 null/空值，数组连接，对象展开）
    #[test]
    fn test_format_meta_lines() {
        let meta = json!({
            "product_name": "110kV 主变",
            "product_model": "SZ20-50000/110",
            "voltage_class": "(110±8×1.25%)/10.5",
            "capacity": "50000",
            "manufacturer": null,
            "test_env": "",
            "declared_standards": ["GB 50150-2016", "Q/GDW 11447-2024"],
            "subject": { "适用对象": ["主变", "绕组"] },
            "front_conclusion": "合格",
            "domain": "电力",
            "domain_id": "domain-电力",
            "report_no": "RPT-1",
            "unknown_field": "保留原 key"
        });
        let lines = format_meta_lines(&meta);
        // 中文标签
        assert!(lines.contains("设备名称：110kV 主变"), "{}", lines);
        assert!(lines.contains("型号：SZ20-50000/110"), "{}", lines);
        assert!(lines.contains("电压等级：(110±8×1.25%)/10.5"), "{}", lines);
        assert!(lines.contains("额定容量：50000"), "{}", lines);
        // 数组连接
        assert!(
            lines.contains("声明标准：GB 50150-2016、Q/GDW 11447-2024"),
            "{}",
            lines
        );
        // 对象展开
        assert!(
            lines.contains("适用对象：适用对象：主变、绕组"),
            "{}",
            lines
        );
        // null / 空值跳过
        assert!(!lines.contains("制造厂"), "{}", lines);
        assert!(!lines.contains("试验环境"), "{}", lines);
        // report_no / domain_id 跳过
        assert!(!lines.contains("RPT-1"), "{}", lines);
        assert!(!lines.contains("domain-电力"), "{}", lines);
        // 未知字段保留原 key
        assert!(lines.contains("unknown_field：保留原 key"), "{}", lines);
    }

    /// ontology_prompt：元数据以可读行呈现（非原始 JSON），避免 LLM 抄字段名当属性名
    #[test]
    fn test_ontology_prompt_meta_readable() {
        let meta = json!({
            "product_name": "110kV 主变",
            "voltage_class": "110kV",
            "capacity": "50000"
        });
        let prompt = ontology_prompt(
            "RPT-1",
            &meta,
            &["绕组直流电阻".into()],
            "正文…",
            "（空本体）",
        );
        assert!(prompt.contains("设备名称：110kV 主变"), "{}", prompt);
        assert!(prompt.contains("电压等级：110kV"), "{}", prompt);
        // 不应出现原始 JSON 字段名行（"voltage_class": "110kV"）
        assert!(!prompt.contains("\"voltage_class\""), "{}", prompt);
        assert!(!prompt.contains("\"capacity\""), "{}", prompt);
    }

    /// WP-11 C3 门禁：重跑「先算后删」—— 旧标引只能在 LLM 抽取成功之后删。
    /// 判据取源码顺序：先删后调的真空窗口只有接上真实 LLM 才复现得出来，
    /// 而它的危害（对齐时本体路召回静默为 0）恰是状态列救不了的。
    #[test]
    fn rerun_deletes_old_edges_only_after_extraction() {
        let src = include_str!("report_ingest.rs");
        // 探针名用拼接：写成字面量会先匹配到本测试自身（门禁空转）
        let sig = ["pub fn ", "run_report_ontology_stage"].concat();
        let start = src.find(&sig).unwrap();
        let body = &src[start..start + src[start..].find("\n}\n").unwrap()];
        let extract = body
            .find("extract_report_ontology(")
            .expect("重跑应调 A+B 段抽取");
        let del = body
            .find("DELETE FROM item_ontology")
            .expect("重跑仍需在写入前清旧标引");
        let write = body
            .find("register_report_ontology(")
            .expect("重跑需写入 report_ontology");
        assert!(del > extract, "C3：清旧标引必须在 LLM 抽取之后（先算后删）");
        assert!(del < write, "C3：清旧标引必须在写入之前（覆盖语义）");
    }
}

// ============================================================================
// 报告本体标引阶段（可重跑的一等步骤）：状态写入 + run_report_ontology_stage
// ----------------------------------------------------------------------------
// 本体标引在导入时完成；报告详情可「重新标引本体」（rerun_report_ontology，
// worker 线程）按需重跑。状态：processing → done/failed/empty。
// ============================================================================

/// 写报告本体标引状态（NULL = 未尝试/失败可重试；'done' = 有标引数据；'empty' = 无可标引内容）
fn set_report_onto_status(
    conn: &rusqlite::Connection,
    report_id: &str,
    status: &str,
) -> Result<(), String> {
    conn.execute(
        "UPDATE reports SET report_onto_status = ?1 WHERE report_id = ?2",
        rusqlite::params![status, report_id],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// 报告本体标引阶段（可重跑的一等步骤）：清空该报告旧标引后，重新抽取
/// A段（概念/属性）+ B段（检测项 measures 边）并入库。
/// 调用方：报告详情「重新标引本体」（rerun_report_ontology，worker 线程）/ 导入管线本体阶段。
/// 全程带状态（processing → done/failed/empty）并通过 emit 推送逐报告进度事件。
/// 锁纪律：所有 LLM 调用与 smart_digest_state 均在锁外执行（避免持全局锁阻塞 HTTP 卡死前端）。
#[allow(clippy::type_complexity)]
pub fn run_report_ontology_stage(
    state: &crate::db::DbState,
    report_id: &str,
    emit: impl Fn(&Value),
) -> Result<usize, String> {
    let emit_stage = |stage: &str, status: &str, detail: &str| {
        emit(&json!({ "reportId": report_id, "stage": stage, "status": status, "detail": detail }));
    };
    // 1) 状态 → processing
    {
        let conn = state.lock();
        let _ = set_report_onto_status(&conn, report_id, "processing");
    }
    emit_stage("start", "processing", "开始本体标引");
    // 2) 读取报告元数据（设备参数全字段，供 LLM 输入）
    let (report_no, meta_json): (String, Value) = {
        let conn = state.lock();
        let row: (
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        ) = conn
            .query_row(
                "SELECT report_no, product_name, product_model, voltage_class, capacity,
                        connection_group, manufacturer, test_date, test_env,
                        declared_standards, front_conclusion, subject, domain_id
                 FROM reports WHERE report_id=?1",
                [report_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                        r.get(10)?,
                        r.get(11)?,
                        r.get(12)?,
                    ))
                },
            )
            .map_err(|e| format!("报告不存在: {}", e))?;
        // subject / declared_standards 以 JSON 字符串存储，解析回对象/数组供格式化
        let parse_json = |s: Option<String>| -> Value {
            s.and_then(|v| serde_json::from_str::<Value>(&v).ok())
                .filter(|v| v.is_object() || v.is_array())
                .unwrap_or(Value::Null)
        };
        let domain_name = row.12.and_then(|did| {
            conn.query_row("SELECT name FROM domains WHERE id = ?1", [did], |r| {
                r.get::<_, String>(0)
            })
            .ok()
        });
        let meta = json!({
            "product_name": row.1,
            "product_model": row.2,
            "voltage_class": row.3,
            "capacity": row.4,
            "connection_group": row.5,
            "manufacturer": row.6,
            "test_date": row.7,
            "test_env": row.8,
            "declared_standards": parse_json(row.9),
            "front_conclusion": row.10,
            "subject": parse_json(row.11),
            "domain": domain_name,
        });
        (row.0, meta)
    };
    // 3) 读取检测项名称
    let item_names: Vec<String> = {
        let conn = state.lock();
        let mut stmt = conn
            .prepare("SELECT name FROM report_items WHERE report_id=?1 ORDER BY item_id")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([report_id], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };
    if item_names.is_empty() {
        // 无检测项 → 标记 empty（无需标引）
        {
            let conn = state.lock();
            let _ = set_report_onto_status(&conn, report_id, "empty");
        }
        emit_stage("done", "empty", "无检测项，无需标引");
        return Ok(0);
    }
    // 注：手动重跑不设失败计数上限（用户显式触发；失败可再次重跑）
    // 4) 构造合成文本（无原始全文时用元数据 + 项名作为 LLM 输入；
    //    元数据以「中文标签：值」行呈现，避免 LLM 把英文字段名抄成属性名）
    let meta_lines = format_meta_lines(&meta_json);
    let synthetic_text = format!(
        "报告编号：{}\n设备参数：\n{}\n检测项目：{}",
        report_no,
        if meta_lines.is_empty() {
            "（无）"
        } else {
            meta_lines.as_str()
        },
        item_names.join("、")
    );
    // 5) LLM 设置 + 已有概念
    let s = {
        let conn = state.lock();
        llm::load_settings(&conn)?
    };
    let existing_concepts: Vec<Value> = {
        let conn = state.lock();
        let mut stmt = conn
            .prepare("SELECT id, name, aliases, parent_id FROM ontology_concepts ORDER BY name")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "name": row.get::<_, String>(1)?,
                    "aliases": row.get::<_, Option<String>>(2)?,
                    "parent_id": row.get::<_, Option<String>>(3)?,
                }))
            })
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };
    // 锁纪律：smart_digest_state 内部短锁 + embedding HTTP 锁外
    // （持全局 DB 锁做阻塞 HTTP 会卡死前端所有 DB 命令 → 启动卡死）
    let query = format!("{} {}", report_no, item_names.join(" "));
    let existing_digest =
        crate::import::scope::smart_digest_state(&s, state, &existing_concepts, &query);
    // 6) A段+B段：LLM 抽取（锁外；失败 → 标记 failed 并返回 0，不传播错误）
    emit_stage(
        "concepts",
        "processing",
        "抽取概念/属性 + 检测项 measures（LLM）",
    );
    let ov = match extract_report_ontology(
        &s,
        &report_no,
        &meta_json,
        &item_names,
        &synthetic_text,
        &existing_digest,
    ) {
        Some(v) => v,
        None => {
            crate::import::blog::log(&format!("[rerun] 报告本体抽取失败或无结果: {}", report_id));
            let conn = state.lock();
            let _ = set_report_onto_status(&conn, report_id, "failed");
            emit_stage("failed", "failed", "本体抽取失败或无结果");
            return Ok(0);
        }
    };
    // 7) 写入 DB（WP-11 C3：旧标引只在此处清 —— 新结果已到手，删与写同锁不隔 LLM）
    {
        let conn = state.lock();
        let mut c = conn;
        // report_ontology 由 register_ontology 在自己的事务里先删后插；
        // item_ontology 必须显式清一次：register_item_ontology 遇到空 B 段直接返回 0 而不删旧边，
        // 残留会让第 8 步终检把「新抽取什么都没写」误判成 done。
        let _ = c.execute(
            "DELETE FROM item_ontology WHERE item_id IN (SELECT item_id FROM report_items WHERE report_id=?1)",
            [report_id],
        );
        crate::import::scope::register_report_ontology(&mut c, report_id, &ov, &existing_concepts)
            .map_err(|e| format!("写入 report_ontology 失败: {}", e))?;
        if ov
            .get("item_concepts")
            .and_then(|v| v.as_array())
            .map(|a| !a.is_empty())
            .unwrap_or(false)
        {
            let concepts_now: Vec<Value> = {
                let mut stmt = c
                    .prepare(
                        "SELECT id, name, aliases, parent_id FROM ontology_concepts ORDER BY name",
                    )
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map([], |row| {
                        Ok(json!({
                            "id": row.get::<_, String>(0)?,
                            "name": row.get::<_, String>(1)?,
                            "aliases": row.get::<_, Option<String>>(2)?,
                            "parent_id": row.get::<_, Option<String>>(3)?,
                        }))
                    })
                    .map_err(|e| e.to_string())?;
                rows.filter_map(|r| r.ok()).collect()
            };
            let n =
                crate::import::scope::register_item_ontology(&mut c, report_id, &ov, &concepts_now)
                    .map_err(|e| format!("写入 item_ontology 失败: {}", e))?;
            crate::import::blog::log(&format!(
                "[backfill] 报告 {} 检测项本体: {} 条边",
                report_id, n
            ));
        }
    }
    // 8) 成功：写状态（A 段 report_ontology + B 段 item_ontology 均需有数据才算 done）
    // 与导入管线终检一致：无检测项 → A 段有数据 done / 否则 empty；
    // 有检测项 → A 段或 B 段为空 failed（可再次重跑）/ 均有数据 done。
    let written: usize = {
        let conn = state.lock();
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM report_ontology WHERE report_id=?1",
                [report_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let item_cnt: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM report_items WHERE report_id=?1",
                [report_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let item_onto_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM item_ontology WHERE item_id IN (SELECT item_id FROM report_items WHERE report_id=?1)",
                [report_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let is_done = if item_cnt == 0 {
            n > 0
        } else {
            n > 0 && item_onto_count > 0
        };
        let status = if is_done {
            "done"
        } else if item_cnt == 0 {
            "empty"
        } else {
            "failed"
        };
        let _ = set_report_onto_status(&conn, report_id, status);
        n as usize
    };
    emit_stage("done", "done", &format!("完成（{} 条标引）", written));
    crate::import::blog::log(&format!(
        "[rerun] 报告本体标引完成: {}（{} 条标引）",
        report_id, written
    ));
    Ok(written)
}

#[cfg(test)]
mod backfill_tests {
    use super::*;

    /// 真实库报告本体 backfill（开发工具）：设 TRACELINK_DB 时，对缺 report_ontology
    /// 的报告补跑本体标引（B3 命令的同一 inner 路径）。
    /// 用法：TRACELINK_DB="$HOME/.TraceLink/tracelink.db" \
    ///       cargo test backfill_report_ontology_real_db -- --nocapture
    /// 可选 TRACELINK_E2E_REPORT=<report_id> 指定报告；缺省取第一个缺标引的报告。
    /// 幂等：已有 report_ontology 的报告返回 0，不重复调 LLM。
    #[test]
    fn test_backfill_report_ontology_real_db_if_env_set() {
        let db_path = match std::env::var("TRACELINK_DB") {
            Ok(p) => p,
            Err(_) => {
                eprintln!("SKIP: 未设 TRACELINK_DB，跳过真实库 backfill");
                return;
            }
        };
        let conn = rusqlite::Connection::open(&db_path).expect("无法打开真实 DB");
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
        )
        .unwrap();
        crate::db::schema::migrate(&conn).expect("真实库迁移失败");
        let db = crate::db::DbState {
            conn: std::sync::Arc::new(std::sync::Mutex::new(conn)),
        };

        // 目标报告：显式指定，或取第一个缺 report_ontology 的报告
        let report_id: String = match std::env::var("TRACELINK_E2E_REPORT") {
            Ok(id) if !id.trim().is_empty() => id,
            _ => {
                db.lock()
                    .query_row(
                        "SELECT r.report_id FROM reports r \
                         WHERE NOT EXISTS (SELECT 1 FROM report_ontology o WHERE o.report_id=r.report_id) \
                         ORDER BY r.report_id LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap_or_else(|e| {
                        eprintln!("SKIP: 没有缺 report_ontology 的报告（{}）", e);
                        std::process::exit(0);
                    })
            }
        };
        let name: String = db
            .lock()
            .query_row(
                "SELECT report_no FROM reports WHERE report_id=?1",
                [&report_id],
                |r| r.get(0),
            )
            .unwrap_or_else(|e| panic!("报告不存在: {} ({})", report_id, e));
        eprintln!("[backfill] 目标报告: {} ({})", name, report_id);

        let t0 = std::time::Instant::now();
        let n = run_report_ontology_stage(&db, &report_id, |_| {})
            .unwrap_or_else(|e| panic!("本体标引阶段失败: {}", e));
        eprintln!(
            "[backfill] 完成，item_ontology 写入 {} 行，耗时 {:.1}s",
            n,
            t0.elapsed().as_secs_f64()
        );

        // 校验
        let (ro, io): (i64, i64) = {
            let conn = db.lock();
            let ro: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM report_ontology WHERE report_id=?1",
                    [&report_id],
                    |r| r.get(0),
                )
                .unwrap();
            let io: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM item_ontology i JOIN report_items ri ON ri.item_id=i.item_id WHERE ri.report_id=?1",
                    [&report_id],
                    |r| r.get(0),
                )
                .unwrap();
            (ro, io)
        };
        eprintln!(
            "[backfill] 校验: report_ontology={} 行, item_ontology={} 行",
            ro, io
        );
        assert!(ro > 0 || n == 0, "backfill 后 report_ontology 仍为空");
    }
}
