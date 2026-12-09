// ============================================================================
// 统一本体变更事件总线
// ----------------------------------------------------------------------------
// 所有本体变更来源（import / mine / optimize）共用此模块发射事件：
//   - ONTOLOGY_CHANGED_EVENT: 精准动效 + 状态展示（含 changedNodeIds）
//   - GRAPH_CHANGED_EVENT:    轻量 refetch 信号（前端 diff 逻辑不变）
//
// 前端 OntologyGraphDialog 监听 ONTOLOGY_CHANGED_EVENT 做精准动画，
// 监听 GRAPH_CHANGED_EVENT 做数据刷新。
// ============================================================================
use serde_json::json;

use crate::events::event_names::{GRAPH_CHANGED_EVENT, ONTOLOGY_CHANGED};
use crate::events::EventSink;

/// 统一事件 payload
#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OntologyChangePayload {
    /// 变更来源: "import" | "mine" | "optimize"
    pub source: String,
    /// 变更的概念节点 ID 列表（前端据此精准动画）
    pub changed_node_ids: Vec<String>,
    /// 新增边数
    pub new_edge_count: usize,
    /// 人类可读摘要
    pub summary: String,
}

/// 发射统一本体变更事件。
/// 同时发射 GRAPH_CHANGED_EVENT（兼容前端 refetch 逻辑）。
/// 无变更时（node_ids 空且 edge_count=0）不发射。
pub fn emit_ontology_change(
    sink: &dyn EventSink,
    source: &str,
    changed_node_ids: Vec<String>,
    new_edge_count: usize,
    summary: &str,
) {
    if changed_node_ids.is_empty() && new_edge_count == 0 {
        return;
    }
    let payload = OntologyChangePayload {
        source: source.to_string(),
        changed_node_ids: changed_node_ids.clone(),
        new_edge_count,
        summary: summary.to_string(),
    };
    sink.emit(ONTOLOGY_CHANGED, serde_json::to_value(&payload).unwrap());
    // 兼容：同时发 GRAPH_CHANGED（前端 diff refetch 逻辑不变）
    sink.emit(
        GRAPH_CHANGED_EVENT,
        json!({ "source": source, "changedNodeIds": changed_node_ids }),
    );
}
