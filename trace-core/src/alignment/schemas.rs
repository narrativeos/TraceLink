// ============================================================================
// 对齐流水线 LLM 输出 JSON Schema（P5-C3b）
// ----------------------------------------------------------------------------
// 与前端 src/llm/schemas.js（zod）经 z.toJSONSchema(draft-7) 的产物完全一致，
// 由 tests/gen-alignment-schemas.mjs 生成到 schemas/alignment.json
// 并内嵌（include_str!）。JS schema 变更后重跑生成脚本。
// 用途：Rust 侧 structured_call 的 tool parameters（与前端 llm_structured_call
// 传给 Rust 的 schema 相同 → LLM 看到的工具定义一致）。
// ============================================================================
use std::sync::OnceLock;

use serde_json::Value;

/// 全部对齐 schema（懒解析一次）
static SCHEMAS: OnceLock<Value> = OnceLock::new();

fn all() -> &'static Value {
    SCHEMAS.get_or_init(|| {
        serde_json::from_str(include_str!("../../schemas/alignment.json"))
            .expect("alignment.json 解析失败（重跑 node tests/gen-alignment-schemas.mjs）")
    })
}

/// ③ 匹配判定：{ matches: [matchJudgment] }（与候选列表一一对应）
pub fn clause_match_schema() -> &'static Value {
    &all()["clauseMatch"]
}

/// ③ 匹配复核：单个 matchJudgment（review 节点输出）
pub fn match_judgment_schema() -> &'static Value {
    &all()["matchJudgment"]
}

/// ④a 检验方案设计：{ checks: [planCheck], plan_confidence }
pub fn check_plan_llm_schema() -> &'static Value {
    &all()["checkPlanLLM"]
}

/// ④b LLM 执行器：{ checks: [checkResult] }
pub fn checks_schema() -> &'static Value {
    &all()["checks"]
}

/// ④c 内部逻辑校验：{ conclusion_vs_data, declared_vs_actual, front_vs_back }
pub fn internal_logic_schema() -> &'static Value {
    &all()["internalLogic"]
}

/// ④d 总结：{ overall_conclusion, confidence, evidence_chains }
pub fn summary_schema() -> &'static Value {
    &all()["summary"]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemas_parse_and_have_expected_shape() {
        let m = clause_match_schema();
        assert_eq!(m["type"], "object");
        assert!(m["properties"]["matches"]["items"]["properties"]["item_id"].is_object());
        assert_eq!(m["required"][0], "matches");

        let p = check_plan_llm_schema();
        assert_eq!(p["properties"]["plan_confidence"]["enum"][0], "high");
        // spec 可空（宁缺毋错）
        let spec = &p["properties"]["checks"]["items"]["properties"]["spec"];
        assert!(spec["anyOf"].as_array().is_some());

        let c = checks_schema();
        assert_eq!(
            c["properties"]["checks"]["items"]["properties"]["result"]["enum"][4],
            "na"
        );

        let il = internal_logic_schema();
        assert_eq!(il["required"].as_array().unwrap().len(), 3);

        let s = summary_schema();
        assert_eq!(
            s["properties"]["evidence_chains"]["items"]["required"][2],
            "finding"
        );
    }

    #[test]
    fn schema_matches_js_generated_file() {
        // 内嵌内容与生成文件逐字节一致（防手工改动漂移）
        let raw = include_str!("../../schemas/alignment.json");
        let parsed: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(all(), &parsed);
    }
}
