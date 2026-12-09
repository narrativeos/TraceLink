// ============================================================================
// trace-core 入口：引擎计算真源（无 Tauri 依赖）
// ----------------------------------------------------------------------------
// 模块组织与拆分前一致（TRINITY_PLAN WP-2）：命令壳已抽回 desktop-app，
// 这里只留纯计算与数据访问。跨模块引用一律 `crate::`（core 内自洽）。
// ============================================================================
pub mod alignment;
pub mod db;
pub mod events;
pub mod import;
/// LLM 端点的本地/远端归类（与前端 web-ui/src/llm/egress.js 共用契约 fixture，WP-05/H3）
pub mod net_class;
/// TraceLink 专属项目文件夹（`~/.TraceLink`）：路径唯一真源 + 一次性迁移
pub mod paths;
pub mod preflight;
/// LLM prompt 的不可信内容边界（WP-03）
pub mod prompt_guard;
pub mod rules;
