// ============================================================================
// 事件通道抽象（WP-2：Tauri 事件 ↔ SSE 的传输无关层）
// ----------------------------------------------------------------------------
// 引擎（trace-core）只认识 EventSink；desktop-app 注入 Tauri AppHandle 实现，
// api-server 注入 SSE 广播实现。事件名常量与本文件同处一个真源。
// ============================================================================
use serde_json::Value;

/// 事件 sink：`emit(event, payload)`。实现方决定传输（Tauri 事件 / SSE 频道）。
pub trait EventSink: Send + Sync {
    fn emit(&self, event: &str, payload: Value);
}

/// 事件名常量（与拆分前 Tauri 事件名一致；前端 listen 频道名不变）
pub mod event_names {
    /// 导入任务进度（import/jobs.rs）
    pub const IMPORT_PROGRESS: &str = "import://progress";
    /// 对齐进度（alignment/progress.rs）
    pub const ALIGNMENT_PROGRESS: &str = "alignment://progress";
    /// 标准本体重跑进度（db/standards.rs）
    pub const STANDARD_ONTOLOGY: &str = "standard://ontology-progress";
    /// 报告本体重跑进度（db/reports.rs）
    pub const REPORT_ONTOLOGY: &str = "report://ontology-progress";
    /// 本体变更（import/ontology_event.rs）
    pub const ONTOLOGY_CHANGED: &str = "ontology://changed";
    /// 本体图谱变更（import/jobs.rs / ontology_event.rs）
    pub const GRAPH_CHANGED_EVENT: &str = "ontology://graph-changed";
    /// 本体优化结果（import/ontology_optimize.rs）
    pub const ONTOLOGY_OPTIMIZE_RESULT: &str = "ontology://optimize-result";
    /// 后端日志（import/blog.rs）
    pub const BACKEND_LOG: &str = "log://backend";
}
