// ============================================================================
// 命令壳模块树（WP-2）：与 trace-core 引擎模块层级一致
// ----------------------------------------------------------------------------
// 抽壳脚本按原子模块生成 commands/<top>/<sub>.rs；本文件声明子模块，
// lib.rs 的 generate_handler! 按 commands::<top>::<sub>::<cmd> 注册。
// ============================================================================
pub mod jobs;
pub mod llm;
pub mod ontology_mine;
pub mod ontology_optimize;
pub mod parse;
pub mod trace_standard;
