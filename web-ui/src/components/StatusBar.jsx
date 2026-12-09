// ============================================================================
// 系统级状态栏：底部常驻，汇集核心指标实时展示
// ----------------------------------------------------------------------------
// 指标（左→右）：
//   左：LLM 状态(模型，点击进设置) · 数据规模(标准/报告/会话) · 数据外发(远端主机，WP-04)
//   右：对齐状态(进行中呼吸灯) · 成本(P2.2 调用/tokens/耗时) · 引擎版本
// 响应式（任一变更即重渲染，保证实时）：
//   useSessionDataVersion(会话) + useCostStats(成本) + usePipelineProgress(对齐)
//   + useSyncExternalStore(subscribeSettings)(设置) + libraryVersion prop(库)
// ============================================================================
import { useSyncExternalStore } from "react";
import {
  useSessionDataVersion,
  STANDARD_LIBRARY,
  REPORT_LIBRARY,
  SESSION_LIST,
  ENGINE_VERSION,
} from "../data";
import { isConfigured, loadSettings, subscribeSettings, getSettingsVersion } from "../llm/settings";
import { remoteHosts } from "../llm/egress";
import { useCostStats } from "../llm/useCostStats";
import { formatCostStats } from "../llm/costTracker";
import { usePipelineProgress } from "../llm/progressStore";

// 单个指标项：可选状态点 + 标签 + 值（传 onClick 时加 clickable 样式）
function Metric({ dot, dotClass, label, value, title, onClick }) {
  return (
    <span className={"sb-item" + (onClick ? " clickable" : "")} title={title} onClick={onClick}>
      {dot && <span className={"sb-dot " + (dotClass || "")} />}
      {label && <span className="sb-label">{label}</span>}
      <span className="sb-value">{value}</span>
    </span>
  );
}

export default function StatusBar({ libraryVersion, onOpenSettings, logOpen, onToggleLog }) {
  // 响应源：会话数据 / 成本 / 对齐进度 / 设置变更（任一触发即重渲染）
  useSessionDataVersion();
  const cost = useCostStats();
  const progress = usePipelineProgress();
  useSyncExternalStore(subscribeSettings, getSettingsVersion);
  void libraryVersion; // 库变更（导入标准/报告）→ 计数刷新

  const configured = isConfigured();
  const settings = loadSettings();
  const model = settings.model;
  const remote = remoteHosts(settings);
  const stdCount = Object.keys(STANDARD_LIBRARY).length;
  const rptCount = Object.keys(REPORT_LIBRARY).length;
  const sessCount = SESSION_LIST.length;
  const aligning = !!progress && progress.running;

  return (
    <footer className="statusbar">
      <div className="sb-left">
        <Metric
          dot
          dotClass={configured ? "ok" : "off"}
          label="LLM"
          value={configured ? model : "未配置"}
          title={configured ? `模型 ${model}（点击修改设置）` : "未配置 LLM（点击设置）"}
          onClick={onOpenSettings}
        />
        <Metric
          label="数据"
          value={`${stdCount} 标准 · ${rptCount} 报告 · ${sessCount} 会话`}
          title="标准库 / 报告库 / 对齐会话"
        />
        {remote.length > 0 && (
          <Metric
            dot
            dotClass="warn"
            label="数据外发"
            value={remote.join("、")}
            title={`报告与标准正文将发送至非本机地址：${remote.join("、")}（点击核对 LLM 设置）`}
            onClick={onOpenSettings}
          />
        )}
      </div>
      <div className="sb-right">
        <Metric
          label="日志"
          value={logOpen ? "开" : "关"}
          title="后端日志面板（点击开 / 关）"
          onClick={onToggleLog}
        />
        {aligning && (
          <Metric
            dot
            dotClass="run"
            label="对齐"
            value={progress.cancelling ? "取消中" : "进行中"}
            title="对齐流水线运行中"
          />
        )}
        <Metric
          label="成本"
          value={cost.calls > 0 ? formatCostStats(cost) : "0 次"}
          title="LLM 调用 / tokens / 耗时（P2.2，每次流水线启动归零，实时累加）"
        />
        <Metric label="引擎" value={ENGINE_VERSION} title="对齐引擎版本" />
      </div>
    </footer>
  );
}
