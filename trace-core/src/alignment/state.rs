// ============================================================================
// 对齐流水线状态（P5-C1，I3 红线）
// ----------------------------------------------------------------------------
// 移植自前端 pipeline.js makeContext 的 state 结构（断点续跑 checkpoint 载体）。
// I3 红线：resumeState 字段协议（kind / matchedStandardIds / matchedChapters /
// mappings / verification / output / check_plans）不得变更。
//
// 兼容策略：
//   - 已知 I3 字段用 Option<Value> 显式建模（camelCase 与前端 JSON 一致）
//   - 未知字段（如前端 runStageMatching 追加的 verificationPlans）经
//     #[serde(flatten)] extra 原样保留 → 旧 checkpoint 可读、round-trip 不丢字段
// ============================================================================
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// 流水线中间状态（checkpoint 载体，与前端 resumeState 同协议）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineState {
    /// 检查点类型标记（"alignment" = 对齐流水线；其他类型不续跑）
    pub kind: String,
    /// 已标引标准（含 clauses）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annotated_standards: Option<Value>,
    /// 已标引报告（含 test_items）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annotated_report: Option<Value>,
    /// 映射结果（mappings 数组）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mappings: Option<Value>,
    /// 已完成匹配的标准 id 列表（增量检查点：中断后从下一标准续跑）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_standard_ids: Option<Value>,
    /// 已完成匹配的章节（v18 章节级检查点：stdId → chapterId[]）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_chapters: Option<Value>,
    /// 未匹配项（standard_clauses_without_match / report_items_without_match / chapter_gates）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unmatched: Option<Value>,
    /// 校验结果（checks 数组）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification: Option<Value>,
    /// 检验方案（v21 实例化产物）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check_plans: Option<Value>,
    /// 最终输出（traffic_light_matrix / summary）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<Value>,
    /// 对齐阶段状态机（UI 重设计 §5.3 阶段 D）：
    /// matching → match_confirmed → verifying → done
    /// I3 兼容：旧检查点无此字段 ⇒ 反序列化为 None，由 `infer_phase` 按既有数据推断
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// 匹配确认时间戳（用户点击「确认匹配」时写入，留痕用）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub match_confirmed_at: Option<String>,
    /// 未知字段保真（round-trip 不丢，如 verificationPlans）
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// 阶段常量（checkpoint phase 字段取值；前端 UI_DESIGN §5.3 同口径）
pub const PHASE_MATCHING: &str = "matching";
pub const PHASE_MATCH_CONFIRMED: &str = "match_confirmed";
pub const PHASE_VERIFYING: &str = "verifying";
pub const PHASE_DONE: &str = "done";

impl PipelineState {
    /// 新建对齐流水线状态（从头跑，无检查点）
    pub fn new_alignment(annotated_standards: Value, annotated_report: Value) -> Self {
        Self {
            kind: "alignment".into(),
            annotated_standards: Some(annotated_standards),
            annotated_report: Some(annotated_report),
            mappings: None,
            matched_standard_ids: None,
            matched_chapters: None,
            unmatched: None,
            verification: None,
            check_plans: None,
            output: None,
            phase: None,
            match_confirmed_at: None,
            extra: Map::new(),
        }
    }

    /// 是否对齐流水线检查点（I3：kind 必须为 "alignment" 才续跑）
    pub fn is_alignment(&self) -> bool {
        self.kind == "alignment"
    }

    /// 当前阶段（I3 向后兼容）：显式 phase 优先；旧检查点无 phase ⇒ 按既有数据推断
    ///   output 非空 → done（流水线已收尾）
    ///   verification 非空 → verifying（检验已产出，中断在检验/收尾之间）
    ///   mappings 非空 → match_confirmed（匹配已完成；旧检查点无确认环节，
    ///     续跑时直接进检验 —— 与旧版「有 mappings 就跳过匹配」语义一致）
    ///   其余 → matching
    pub fn infer_phase(&self) -> &'static str {
        if let Some(p) = self.phase.as_deref() {
            return match p {
                PHASE_MATCHING => PHASE_MATCHING,
                PHASE_MATCH_CONFIRMED => PHASE_MATCH_CONFIRMED,
                PHASE_VERIFYING => PHASE_VERIFYING,
                PHASE_DONE => PHASE_DONE,
                _ => Self::phase_from_data(self),
            };
        }
        Self::phase_from_data(self)
    }

    fn phase_from_data(&self) -> &'static str {
        let non_empty = |v: &Option<Value>| match v {
            Some(Value::Array(a)) => !a.is_empty(),
            Some(Value::Object(o)) => !o.is_empty(),
            _ => false,
        };
        if non_empty(&self.output) {
            return PHASE_DONE;
        }
        if non_empty(&self.verification) {
            return PHASE_VERIFYING;
        }
        if non_empty(&self.mappings) {
            // 增量检查点（matchedStandardIds 存在）：未全部标准匹配完 ⇒ 匹配进行中，
            // mappings 只是部分结果，不能当作「匹配完成」（否则崩溃续跑会跳过剩余标准）
            if let Some(ids) = self
                .matched_standard_ids
                .as_ref()
                .and_then(|v| v.as_array())
            {
                let total = self
                    .annotated_standards
                    .as_ref()
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0);
                if total > 0 && ids.len() < total {
                    return PHASE_MATCHING;
                }
            }
            return PHASE_MATCH_CONFIRMED;
        }
        PHASE_MATCHING
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// I3 兼容：前端 checkpoint JSON（含未知字段 verificationPlans）可解析，round-trip 不丢字段
    #[test]
    fn i3_checkpoint_roundtrip() {
        let legacy = r#"{
            "kind": "alignment",
            "annotatedStandards": [{"standard_id": "s1", "standard_no": "GB/T 1094"}],
            "annotatedReport": {"report_id": "r1", "test_items": []},
            "mappings": [{"standard_ref": {"standard_id": "s1", "clause_id": "4.1"}, "report_ref": {"item_id": "i1"}}],
            "matchedStandardIds": ["s1"],
            "matchedChapters": {"s1": ["4"]},
            "unmatched": {"standard_clauses_without_match": [], "report_items_without_match": []},
            "verificationPlans": [{"plan_id": "p1"}],
            "verification": [],
            "check_plans": [],
            "output": {"traffic_light_matrix": [], "summary": "ok"}
        }"#;
        let st: PipelineState = serde_json::from_str(legacy).unwrap();
        assert!(st.is_alignment());
        assert_eq!(
            st.matched_standard_ids
                .as_ref()
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            st.extra
                .get("verificationPlans")
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );

        // round-trip：序列化后字段齐全（camelCase 协议不变）
        let out = serde_json::to_value(&st).unwrap();
        assert_eq!(out["kind"], "alignment");
        assert_eq!(out["matchedStandardIds"][0], "s1");
        assert_eq!(out["matchedChapters"]["s1"][0], "4");
        assert_eq!(out["verificationPlans"][0]["plan_id"], "p1");
        assert_eq!(out["output"]["summary"], "ok");
    }

    /// 非 alignment 类型检查点：可解析但 is_alignment=false（不续跑，与前端 prepareResumeState 一致）
    #[test]
    fn non_alignment_kind_rejected() {
        let st: PipelineState = serde_json::from_str(r#"{"kind": "other"}"#).unwrap();
        assert!(!st.is_alignment());
    }

    /// I3 兼容：旧检查点（无 phase 字段）按既有数据推断阶段
    #[test]
    fn infer_phase_from_legacy_checkpoint() {
        // 无 mappings/verification/output → matching
        let st = PipelineState::new_alignment(json!([]), json!({}));
        assert_eq!(st.infer_phase(), PHASE_MATCHING);

        // 有 mappings → match_confirmed（旧版「有 mappings 就跳过匹配」语义）
        let mut st = PipelineState::new_alignment(json!([]), json!({}));
        st.mappings = Some(json!([{"standard_ref": {}, "report_ref": {}}]));
        assert_eq!(st.infer_phase(), PHASE_MATCH_CONFIRMED);

        // 有 verification → verifying
        st.verification = Some(json!([{"check_type": "numeric"}]));
        assert_eq!(st.infer_phase(), PHASE_VERIFYING);

        // 有 output → done
        st.output = Some(json!({"traffic_light_matrix": []}));
        assert_eq!(st.infer_phase(), PHASE_DONE);
    }

    /// 匹配中途崩溃的增量检查点：mappings 部分非空但标准未匹配完 → matching（不得误判为已完成）
    #[test]
    fn infer_phase_mid_matching_crash() {
        let mut st = PipelineState::new_alignment(
            json!([{"standard_id": "s1"}, {"standard_id": "s2"}, {"standard_id": "s3"}]),
            json!({}),
        );
        st.mappings = Some(json!([{"standard_ref": {}, "report_ref": {}}]));
        st.matched_standard_ids = Some(json!(["s1"])); // 3 个标准只完成 1 个
        assert_eq!(st.infer_phase(), PHASE_MATCHING, "部分匹配不得当作匹配完成");

        // 全部标准匹配完 → match_confirmed
        st.matched_standard_ids = Some(json!(["s1", "s2", "s3"]));
        assert_eq!(st.infer_phase(), PHASE_MATCH_CONFIRMED);
    }

    /// 显式 phase 优先于数据推断（match_confirmed 但 mappings 为空 → 仍 match_confirmed）
    #[test]
    fn explicit_phase_wins_over_inference() {
        let mut st = PipelineState::new_alignment(json!([]), json!({}));
        st.phase = Some(PHASE_MATCH_CONFIRMED.to_string());
        st.match_confirmed_at = Some("2026-09-29T00:00:00Z".to_string());
        assert_eq!(st.infer_phase(), PHASE_MATCH_CONFIRMED);

        // 未知 phase 值（未来版本写入）→ 回退数据推断，不 panic
        st.phase = Some("future_phase".to_string());
        assert_eq!(st.infer_phase(), PHASE_MATCHING);
    }

    /// phase 字段 round-trip：写入 → 序列化 → 反序列化不丢
    #[test]
    fn phase_roundtrip() {
        let mut st = PipelineState::new_alignment(json!([]), json!({}));
        st.phase = Some(PHASE_MATCH_CONFIRMED.to_string());
        st.match_confirmed_at = Some("2026-09-29T00:00:00Z".to_string());
        let v = serde_json::to_value(&st).unwrap();
        assert_eq!(v["phase"], PHASE_MATCH_CONFIRMED);
        assert_eq!(v["matchConfirmedAt"], "2026-09-29T00:00:00Z");
        let back: PipelineState = serde_json::from_value(v).unwrap();
        assert_eq!(back.phase.as_deref(), Some(PHASE_MATCH_CONFIRMED));
        assert_eq!(
            back.match_confirmed_at.as_deref(),
            Some("2026-09-29T00:00:00Z")
        );
    }

    /// 新建状态：kind=alignment，序列化不含 None 字段（与前端 saveState 的 JSON 形态一致）
    #[test]
    fn new_alignment_shape() {
        let st = PipelineState::new_alignment(
            serde_json::json!([{"standard_id": "s1"}]),
            serde_json::json!({"report_id": "r1"}),
        );
        let v = serde_json::to_value(&st).unwrap();
        assert_eq!(v["kind"], "alignment");
        assert_eq!(v["annotatedStandards"][0]["standard_id"], "s1");
        assert!(v.get("mappings").is_none());
        assert!(v.get("matchedStandardIds").is_none());
    }
}
