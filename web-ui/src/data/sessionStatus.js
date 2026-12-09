// ============================================================================
// 会话状态：常量 + 文案 + 谓词（唯一事实来源）
// ----------------------------------------------------------------------------
// 状态机：running → awaiting_confirm → running → completed / failed / cancelled
//   running          流水线进行中（残留 running = 上次运行中断，可断点续跑）
//   awaiting_confirm 匹配完成、待人工确认（UI 重设计 §5.3 阶段 D；确认后继续检验）
//   completed        已完成
//   failed           失败 / 已中断（可断点续跑或从头重跑）
//   cancelled        用户取消（可从头重跑）
// 所有 UI 的状态判断与文案必须取自本文件，禁止裸字符串 / 各自维护映射。
// ============================================================================

export const SESSION_STATUS = {
  RUNNING: "running",
  AWAITING_CONFIRM: "awaiting_confirm",
  COMPLETED: "completed",
  DEGRADED: "degraded",
  FAILED: "failed",
  CANCELLED: "cancelled",
};

// 状态文案（会话历史面板 / 打印报告 / Header 共用）
export const SESSION_STATUS_LABEL = {
  [SESSION_STATUS.RUNNING]: "运行中",
  [SESSION_STATUS.AWAITING_CONFIRM]: "待确认匹配",
  [SESSION_STATUS.COMPLETED]: "已完成",
  [SESSION_STATUS.DEGRADED]: "已完成（质量降级）",
  [SESSION_STATUS.FAILED]: "失败/已中断",
  [SESSION_STATUS.CANCELLED]: "已取消",
};

// 中止态文案（矩阵底部进度行：failed / cancelled / 残留 running / degraded）
// 注：degraded = 已完成但质量降级（映射率过低），并非失败；UI 须与失败态区分展示
// 注：awaiting_confirm 不在此表 —— 它不是「中止」，是等待人工确认的正常暂停点
export const SESSION_INTERRUPTED_LABEL = {
  [SESSION_STATUS.FAILED]: "对齐失败",
  [SESSION_STATUS.CANCELLED]: "对齐已取消",
  [SESSION_STATUS.RUNNING]: "上次运行中断",
  [SESSION_STATUS.DEGRADED]: "已完成（质量降级）",
};

// 可恢复状态：失败 / 中断（断点续跑或重跑）、取消（重跑）、降级（重跑）、
// 待确认（继续检验 —— 恢复入口按检查点 phase 分流，match_confirmed 直接续检验）
export function isResumable(status) {
  return (
    status === SESSION_STATUS.FAILED ||
    status === SESSION_STATUS.RUNNING ||
    status === SESSION_STATUS.CANCELLED ||
    status === SESSION_STATUS.DEGRADED ||
    status === SESSION_STATUS.AWAITING_CONFIRM
  );
}
