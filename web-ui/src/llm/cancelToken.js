// ============================================================================
// 协作式取消令牌：流水线在阶段/批次边界检查并抛出 CancelledError
// ----------------------------------------------------------------------------
// 进行中的单次 LLM 调用无法中断（完成后结果丢弃），但后续批次/阶段不再执行。
// 令牌经 pipeline → 图状态（Annotation）→ Send payload 传递到每个并行节点。
// ============================================================================

export class CancelledError extends Error {
  constructor(message = "操作已取消") {
    super(message);
    this.name = "CancelledError";
  }
}

export class CancelToken {
  constructor() {
    this.cancelled = false;
  }
  cancel() {
    this.cancelled = true;
  }
  throwIfCancelled() {
    if (this.cancelled) throw new CancelledError();
  }
}
