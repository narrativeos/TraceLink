// ============================================================================
// 后台标准导入管线：TraceView 产物 → LLM 标引 → 标准库
// ----------------------------------------------------------------------------
// 模块划分：
//   traceview  产物解析（project.json / popo tree / mineru content_list）
//   llm        OpenAI 兼容客户端（ureq 同步 HTTP，跑在 worker 线程）
//   meta       标准编号/名称 LLM 提取（失败回退规则式值）
//   toc        目录 LLM 标准化 + 按标准化目录重构条款层级（失败回退规则式）
//   annotate   阶段①条款标引（prompt/schema/校验/重试，批级 checkpoint 钩子）
//   report_ingest 阶段②报告标引（meta + 分片检测项提取，批级 checkpoint 钩子）
//   jobs       任务引擎（串行队列 + 进度事件 + 断点续跑/取消；标准/报告两类任务）
//   maintenance 维护任务（P2 补全后端化：启动期四类本体/scope 补全编排，让路导入）
// ============================================================================
pub mod annotate;
pub mod blog;
pub mod chapter_onto;
pub mod clause_onto;
pub mod clause_refs;
pub mod jobs;
pub mod llm;
pub mod maintenance;
pub mod meta;
pub mod ontology_event;
pub mod ontology_mine;
pub mod ontology_optimize;
pub mod parse;
pub mod report_ingest;
pub mod report_pipeline;
pub mod scope;
pub mod standard_pipeline;
pub mod table_standardize;
pub mod toc;
pub mod trace_standard;
pub mod traceview;
/// 导入 worker 上下文（WP-2：AppHandle 解耦为注入）
pub mod worker;
