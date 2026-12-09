// ============================================================================
// 数据外发确认闸门（WP-04）：egress.js 的纯判定 + 原生确认框 + ack 落库
// ----------------------------------------------------------------------------
// 判定与文案在 src/llm/egress.js（可单测）；本文件只负责交互与写回，无逻辑分支。
// 两个调用点：
//   1. 设置页保存 / 测试连接 —— 防的是「改成远端却不知情」
//   2. App 启动 initSettings 之后 —— 防的是「WP-04 之前就已配好远端」的存量配置
// 取消即不写 ack：下次仍会提示，本机角标持续显示远端主机。
// ============================================================================
// AUTO-CALLERS（由 tests/test-reachability.mjs --write 生成，勿手改）: src/App.jsx, src/components/SettingsDialog.jsx

import { confirmDialog } from "./confirm";
import { egressAckFor, egressNotice, unackedRemoteHosts } from "../llm/egress";

/**
 * 需要确认时弹确认框；用户同意后返回带 egressAck 的设置，拒绝返回 null。
 * 无需确认（全本机 / 主机集已确认过）时原样返回入参设置。
 * @param {object} next 即将落库的完整设置对象
 * @returns {Promise<object|null>} null = 用户拒绝，调用方不得保存
 */
export async function confirmEgressIfNeeded(next, cancelHint) {
  if (!unackedRemoteHosts(next).length) return next;
  const ok = await confirmDialog(egressNotice(next, cancelHint), "数据外发确认");
  if (!ok) return null;
  return { ...next, egressAck: egressAckFor(next, new Date().toISOString()) };
}
