// ============================================================================
// 解析链路设置面板（MinerU / Popo 直连解析）
// ----------------------------------------------------------------------------
// 嵌在「设置」对话框内，自成一套读写：命令真源在 Rust（import/parse/settings.rs），
// 面板只渲染后端视图。诚实性约束：
//   · 密钥不回显明文，只显示「已配置 / 未配置」+ 存储位置（钥匙串或明文降级）；
//   · 出境提示按后端 net_class 判定，不自行猜本机；远端未开开关时直说「会被拒绝」；
//   · 探活失败给可操作提示（服务未起 ≠ 命令失败），能力（sources / formats）来自服务本身。
// ============================================================================
import { useState, useEffect, useCallback } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { isTauri } from "../../persistence";
import {
  loadParseSettings,
  saveParseSettings,
  probeParseServices,
  parseEgressNote,
  probeIssueNote,
  POPO_MODELS,
  OCR_MODES,
} from "../../parse/settings";

// 端点类别 chip：本机 / 远端（判据来自后端 net_class，与 LLM 通道同一份）
function EndpointChip({ cls }) {
  if (!cls) return null;
  return (
    <span className={"chip " + (cls === "local" ? "green" : "red")}>
      {cls === "local" ? "本机" : "远端"}
    </span>
  );
}

export default function ParseSettingsPanel() {
  const [form, setForm] = useState(null);
  const [probe, setProbe] = useState(null);
  const [probing, setProbing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [apiKey, setApiKey] = useState("");

  useEffect(() => {
    if (!isTauri) return;
    let cancelled = false;
    loadParseSettings()
      .then((s) => {
        if (!cancelled) setForm(s);
      })
      .catch((e) => toast.error("读取解析设置失败：" + (e?.message || e)));
    return () => {
      cancelled = true;
    };
  }, []);

  const set = useCallback((k) => (e) => setForm((f) => ({ ...f, [k]: e.target.value })), []);

  const save = async () => {
    if (!form) return;
    const poll = Number(form.poll_interval_ms);
    const timeout = Number(form.timeout_secs);
    if (!Number.isFinite(poll) || poll <= 0) {
      toast.error("轮询间隔必须是大于 0 的毫秒数");
      return;
    }
    if (!Number.isFinite(timeout) || timeout <= 0) {
      toast.error("超时必须是大于 0 的秒数");
      return;
    }
    setSaving(true);
    try {
      const next = await saveParseSettings({
        mineru_base: String(form.mineru_base || "").trim(),
        popo_base: String(form.popo_base || "").trim(),
        tier: String(form.tier || "").trim(),
        ocr_mode: form.ocr_mode,
        popo_model: form.popo_model,
        output_formats: form.output_formats || [],
        poll_interval_ms: Math.round(poll),
        timeout_secs: Math.round(timeout),
        allow_remote: Boolean(form.allow_remote),
        // 空串 = 不改动密钥（后端判空跳过写入）
        mineru_api_key: apiKey.trim(),
      });
      setForm(next);
      setApiKey("");
      toast.success("解析设置已保存");
    } catch (e) {
      toast.error("保存解析设置失败：" + (e?.message || e));
    } finally {
      setSaving(false);
    }
  };

  const probeNow = async () => {
    setProbing(true);
    try {
      const r = await probeParseServices();
      setProbe(r);
      if (!r?.mineru?.ok || !r?.popo?.ok) {
        toast.warning("探活完成：存在不可用的解析服务");
      } else {
        toast.success("探活完成：MinerU 与 Popo 均可用");
      }
    } catch (e) {
      toast.error("探活失败：" + (e?.message || e));
    } finally {
      setProbing(false);
    }
  };

  if (!isTauri) {
    return (
      <div className="grid gap-2 rounded-md border p-3">
        <div className="text-foreground text-xs font-medium">解析链路（MinerU / Popo）</div>
        <div className="text-muted-foreground text-[11px]">
          解析链路只在桌面端可用（需本机 MinerU 与 Popo 服务），浏览器模式下不可配置。
        </div>
      </div>
    );
  }
  if (!form) {
    return (
      <div className="grid gap-2 rounded-md border p-3">
        <div className="text-foreground text-xs font-medium">解析链路（MinerU / Popo）</div>
        <div className="text-muted-foreground text-[11px]">读取设置中…</div>
      </div>
    );
  }

  const note = parseEgressNote(form);
  const issues = probeIssueNote(probe);
  const secretHint = form.has_mineru_api_key
    ? form.secret_storage === "keychain"
      ? "MinerU 密钥已配置（存于系统钥匙串）"
      : "MinerU 密钥已配置（明文存于本机：系统钥匙串不可用，降级）"
    : "MinerU 密钥未配置（本机服务通常无需密钥）";
  const formatOptions = Array.from(
    new Set([
      ...(form.output_formats || []),
      ...(probe?.mineru?.output_formats || []),
      "markdown",
      "middle_json",
    ])
  );

  return (
    <div className="grid gap-2 rounded-md border p-3">
      <div className="flex flex-wrap items-center gap-2">
        <div className="text-foreground text-xs font-medium">解析链路（MinerU / Popo）</div>
        <span className="text-muted-foreground text-[10px]">
          自提解析：产物落本机 ~/.TraceLink/parse，溯源入库存 sha / 版本 / tier / 模型
        </span>
      </div>
      <div className="grid grid-cols-2 gap-2">
        <div>
          <label className="field-label">
            MinerU 服务地址 <EndpointChip cls={form.endpoint_class?.mineru} />
          </label>
          <input
            className="field-input w-full"
            placeholder="http://127.0.0.1:8401"
            value={form.mineru_base || ""}
            onChange={set("mineru_base")}
          />
        </div>
        <div>
          <label className="field-label">
            Popo 服务地址 <EndpointChip cls={form.endpoint_class?.popo} />
          </label>
          <input
            className="field-input w-full"
            placeholder="http://127.0.0.1:8412"
            value={form.popo_base || ""}
            onChange={set("popo_base")}
          />
        </div>
      </div>
      <div className="grid grid-cols-3 gap-2">
        <div>
          <label className="field-label">MinerU tier</label>
          <input
            className="field-input w-full"
            placeholder="留空 = 服务端默认选择策略"
            value={form.tier || ""}
            onChange={set("tier")}
          />
        </div>
        <div>
          <label className="field-label">OCR 模式</label>
          <select className="field-input w-full" value={form.ocr_mode} onChange={set("ocr_mode")}>
            {OCR_MODES.map((m) => (
              <option key={m} value={m}>
                {m}
              </option>
            ))}
          </select>
        </div>
        <div>
          <label className="field-label">Popo 模型</label>
          <select
            className="field-input w-full"
            value={form.popo_model}
            onChange={set("popo_model")}
          >
            {POPO_MODELS.map((m) => (
              <option key={m} value={m}>
                {m}
              </option>
            ))}
          </select>
        </div>
      </div>
      <div className="grid grid-cols-2 gap-2">
        <div>
          <label className="field-label">轮询间隔（毫秒）</label>
          <input
            className="field-input w-full"
            type="number"
            min={200}
            value={form.poll_interval_ms}
            onChange={set("poll_interval_ms")}
          />
        </div>
        <div>
          <label className="field-label">超时（秒）</label>
          <input
            className="field-input w-full"
            type="number"
            min={30}
            value={form.timeout_secs}
            onChange={set("timeout_secs")}
          />
        </div>
      </div>
      <div>
        <div className="field-label">产物格式（P0 消费 markdown + middle_json）</div>
        <div className="flex flex-wrap gap-3">
          {formatOptions.map((f) => (
            <label key={f} className="flex cursor-pointer items-center gap-1.5 text-[11px]">
              <input
                type="checkbox"
                checked={(form.output_formats || []).includes(f)}
                onChange={(e) =>
                  setForm((prev) => {
                    const cur = new Set(prev.output_formats || []);
                    if (e.target.checked) cur.add(f);
                    else cur.delete(f);
                    return { ...prev, output_formats: Array.from(cur) };
                  })
                }
              />
              <span className="text-foreground">{f}</span>
            </label>
          ))}
        </div>
      </div>
      <div className="grid grid-cols-2 gap-2">
        <div>
          <label className="field-label">MinerU 密钥（留空不改动）</label>
          <input
            className="field-input w-full"
            type="password"
            placeholder={form.has_mineru_api_key ? "已配置，留空即保持原值" : "未配置"}
            value={apiKey}
            onChange={(e) => setApiKey(e.target.value)}
          />
          <div className="text-muted-foreground mt-1 text-[10.5px]">{secretHint}</div>
        </div>
        <label className="flex cursor-pointer items-start gap-2 text-[11px]">
          <input
            type="checkbox"
            className="mt-1"
            checked={Boolean(form.allow_remote)}
            onChange={(e) => setForm((f) => ({ ...f, allow_remote: e.target.checked }))}
          />
          <span className="text-foreground">
            允许远端解析服务
            <span className="text-muted-foreground block text-[10.5px]">
              默认关闭：解析会把 PDF 全文（含版面与图片）外送，比 LLM 文本出境更重
            </span>
          </span>
        </label>
      </div>
      <div
        className={
          note.tone === "err"
            ? "text-red text-[11px]"
            : note.tone === "warn"
              ? "text-yellow text-[11px]"
              : "text-muted-foreground text-[11px]"
        }
      >
        {note.text}
      </div>
      <div className="flex items-center gap-2">
        <Button variant="outline" size="sm" onClick={probeNow} disabled={probing}>
          {probing ? "探活中…" : "探活解析服务"}
        </Button>
        <Button size="sm" onClick={save} disabled={saving}>
          {saving ? "保存中…" : "保存解析设置"}
        </Button>
      </div>
      {probe && (
        <div className="grid gap-1 text-[11px]">
          <div className="text-muted-foreground">
            MinerU：
            {probe.mineru?.ok
              ? `可用 · 版本 ${probe.mineru.version || "?"} · 来源 ${(probe.mineru.sources || []).join("/")} · 支持本机文件 ${probe.mineru.supports_local_source ? "是" : "否"}`
              : `不可用（${probe.mineru?.error || "未知错误"}）`}
          </div>
          <div className="text-muted-foreground">
            Popo：
            {probe.popo?.ok
              ? `可用 · 状态 ${probe.popo.status || "?"} · 版本 ${probe.popo.version || "?"} · 队列 ${probe.popo.queue_length ?? "?"} · 工作线程 ${probe.popo.workers_active ?? "?"}`
              : `不可用（${probe.popo?.error || "未知错误"}）`}
          </div>
          {issues.map((s) => (
            <div key={s} className="text-yellow text-[11px]">
              {s}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
