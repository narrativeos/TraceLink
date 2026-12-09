// ============================================================================
// 导入流水线阶段定义（与后端 set_progress 的 stage 键一一对应）
// ----------------------------------------------------------------------------
// 独立模块：ImportJobDetailDialog（阶段可视化）与 ImportJobArtifacts（成果推导）
// 共用；避免两组件文件互相导入常量（循环依赖 + react-refresh 告警）。
// ============================================================================

export const STD_STAGES = [
  { key: "parse", label: "解析 TraceView 产物" },
  { key: "meta", label: "提取标准号 / 名称" },
  { key: "toc", label: "标准化目录 + 重建条款树" },
  { key: "toc_check", label: "校验并调整目录" },
  { key: "annotate", label: "条款标引" },
  { key: "scope", label: "抽取标准适用域" },
  { key: "chapter_onto", label: "章节概念标引" },
  { key: "clause_onto", label: "条款概念标引" },
  { key: "embed", label: "生成条款嵌入" },
  { key: "finalize", label: "写入标准库" },
  { key: "done", label: "完成" },
];

// 自提解析链路（MinerU + Popo）：与后端 import/parse/pipeline.rs 的 set_progress 键一一对应。
// 注意 poll_popo 的取消语义：Popo 无服务端取消 ⇒ 取消只是「停止等待」，UI 不得写成「已取消任务」。
export const PARSE_STAGES = [
  { key: "submit_mineru", label: "提交 MinerU 解析" },
  { key: "poll_mineru", label: "等待 MinerU 完成" },
  { key: "fetch_artifact", label: "取回并校验产物" },
  { key: "submit_popo", label: "提交 Popo 建树" },
  { key: "poll_popo", label: "等待 Popo 完成" },
  { key: "adapt", label: "适配为 TraceView 产物" },
  { key: "done", label: "完成" },
];

// 按任务 kind 取阶段定义（import_jobs.kind: standard | report | parse）——见文件末尾 stagesForKind

export const RPT_STAGES = [
  { key: "parse", label: "解析 TraceView 产物" },
  { key: "meta", label: "抽取报告元数据" },
  { key: "toc", label: "抽取目录（TOC）" },
  { key: "toc_check", label: "校验并调整目录" },
  { key: "items", label: "按章节提取检测项" },
  { key: "ontology", label: "实体抽取 + 本体标引" },
  { key: "embed", label: "生成检测项嵌入" },
  { key: "done", label: "入库报告库" },
];

// 按任务 kind 取阶段定义（import_jobs.kind: standard | report | parse）
export function stagesForKind(kind) {
  if (kind === "parse") return PARSE_STAGES;
  return kind === "report" ? RPT_STAGES : STD_STAGES;
}
