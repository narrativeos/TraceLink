// ============================================================================
// 对齐流水线后台化（P5）：进度事件通道
// ----------------------------------------------------------------------------
//   progress  实时披露事件通道（Rust 侧节流 + `alignment://progress` 事件）
//             阶段 B：前端流水线经 invoke 发射、listen 订阅；
//             阶段 C：Rust 流水线直接复用本通道发射（前端契约不变）
// ============================================================================
pub mod applicability;
pub mod assemble;
pub mod candidates;
pub mod check_plan;
pub mod check_plan_edits;
pub mod checkpoint;
pub mod clause_order;
pub mod data_anomaly;
pub mod gating;
pub mod inputs;
pub mod llm_nodes;
pub mod matrix;
pub mod ontology_index;
pub mod ontology_match;
pub mod orchestration;
pub mod pipeline;
pub mod progress;
pub mod prompts;
pub mod reference_chain;
pub mod rerank;
pub mod schemas;
pub mod standard_match;
pub mod state;
pub mod table_compute;
pub mod table_norm;
pub mod table_parse;
pub mod test_item;
pub mod verification_plan;
pub mod verify;
