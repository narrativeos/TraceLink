import { useState, useEffect, useCallback, useRef } from "react";
import { toast } from "sonner";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Settings, RefreshCw } from "lucide-react";
import { loadSettings, reloadSettings, saveSettings } from "../llm/settings";
import { confirmEgressIfNeeded } from "../utils/egressConfirm";
import { remoteHosts, unackedRemoteHosts } from "../llm/egress";
import { testConnection, listModels } from "../llm/client";
import { db, isTauri } from "../persistence";
import RetirementObservability from "./RetirementObservability";
import ParseSettingsPanel from "./parse/ParseSettingsPanel";

// 填写 Base URL 后防抖自动加载模型列表（600ms 停止输入即触发）
function useModelList(baseURL, apiKey, mode) {
  const [models, setModels] = useState([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState(null);
  const reqId = useRef(0);

  const load = useCallback(async () => {
    const url = (baseURL || "").trim();
    if (!url) {
      setModels([]);
      setError(null);
      return;
    }
    const id = ++reqId.current;
    setLoading(true);
    setError(null);
    try {
      const list = await listModels(url, apiKey || "", mode);
      if (id === reqId.current) setModels(list);
    } catch (e) {
      if (id === reqId.current) {
        setModels([]);
        setError(e && e.message ? e.message : String(e));
      }
    } finally {
      if (id === reqId.current) setLoading(false);
    }
  }, [baseURL, apiKey, mode]);

  useEffect(() => {
    const t = setTimeout(load, 600);
    return () => clearTimeout(t);
  }, [load]);

  return { models, loading, error, reload: load };
}

// 模型选择：下拉展示已加载列表；当前值不在列表时保留为可选项（允许手填的模型）
function ModelSelect({ value, onChange, models, placeholder }) {
  const options = models.includes(value) ? models : value ? [value, ...models] : models;
  return (
    <select className="field-input w-full" value={value} onChange={onChange}>
      <option value="">{placeholder || "选择模型"}</option>
      {options.map((m) => (
        <option key={m} value={m}>
          {m}
        </option>
      ))}
    </select>
  );
}

// WP-04 数据外发提示：改地址时即时说明正文会去哪里，保存前另有二次确认闸门
function EgressHint({ settings }) {
  const hosts = remoteHosts(settings);
  if (!hosts.length) {
    return (
      <div className="text-muted-foreground text-[11px]">
        数据外发：接口均在本机，报告与标准正文不出境。
      </div>
    );
  }
  const pending = unackedRemoteHosts(settings).length > 0;
  return (
    <div className={pending ? "text-red text-[11px]" : "text-yellow text-[11px]"}>
      数据外发：报告与标准正文将发送至 {hosts.join("、")}（
      {pending ? "本次保存需确认授权" : "该主机集已确认过"}）。
    </div>
  );
}

// WP-32 密钥存储位置指示：如实反映 API 密钥在系统钥匙串还是明文降级（红线 R-I8 不超前声明）
function SecretStorageHint() {
  const [mode, setMode] = useState(null);
  useEffect(() => {
    if (!isTauri) return;
    let cancelled = false;
    db.invoke("secret_storage_mode_cmd")
      .then((m) => {
        if (!cancelled) setMode(m);
      })
      .catch(() => {
        if (!cancelled) setMode("blob");
      });
    return () => {
      cancelled = true;
    };
  }, []);
  if (!isTauri || mode === null) return null;
  const isKeychain = mode === "keychain";
  return (
    <div className={isKeychain ? "text-muted-foreground text-[11px]" : "text-yellow text-[11px]"}>
      {isKeychain
        ? "API 密钥存于系统钥匙串（macOS Keychain / Windows 凭据管理器 / Linux Secret Service）"
        : "API 密钥明文存储于本机（系统钥匙串不可用，降级）"}
    </div>
  );
}

// LLM 设置：OpenAI 兼容接口，拆分为 LLM 接口 + 向量化接口（可指向不同服务）
export default function SettingsDialog({ open, onOpenChange }) {
  const [form, setForm] = useState(loadSettings());
  const [testing, setTesting] = useState(false);

  // 打开时重读设置（含密钥）：外部改动 / 进程内陈旧缓存都会让「模型列表」带着旧 key
  // 去请求（LiteLLM 类端点直接 401），重读一次使表单与实际生效的配置一致。
  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    reloadSettings()
      .then((s) => {
        if (!cancelled && s) setForm(s);
      })
      .catch((e) => console.warn("[settings] 打开设置页重读失败，沿用内存缓存:", e));
    return () => {
      cancelled = true;
    };
  }, [open]);

  const set = (k) => (e) => setForm((f) => ({ ...f, [k]: e.target.value }));

  // 填写地址后自动加载模型列表（按角色 mode 过滤；端点不返 mode 字段时自动回退为全量）
  const llmModels = useModelList(form.baseURL, form.apiKey, "chat");
  const embModels = useModelList(
    (form.embeddingBaseURL || "").trim() || form.baseURL,
    (form.embeddingApiKey || "").trim() || form.apiKey,
    "embedding"
  );
  const rrModels = useModelList(
    (form.rerankBaseURL || "").trim() || form.baseURL,
    (form.rerankApiKey || "").trim() || form.apiKey,
    "rerank"
  );

  const save = async () => {
    const gated = await confirmEgressIfNeeded(form);
    if (!gated) return;
    await saveSettings(gated);
    toast.success("LLM 设置已保存");
    onOpenChange(false);
  };

  const test = async () => {
    const gated = await confirmEgressIfNeeded(form);
    if (!gated) return;
    await saveSettings(gated); // 先落盘，client 从设置读取
    setTesting(true);
    try {
      const reply = await testConnection();
      toast.success("连接成功：" + (reply || "ok"));
    } catch (e) {
      toast.error("连接失败：" + (e && e.message ? e.message : e));
    } finally {
      setTesting(false);
    }
  };

  const [backingUp, setBackingUp] = useState(false);
  const backup = async () => {
    if (!isTauri) return;
    setBackingUp(true);
    try {
      const r = await db.backupDatabase();
      toast.success("数据库已备份（含 sha256 校验和，保留最近 7 份）：" + (r?.path || "成功"));
    } catch (e) {
      toast.error("备份失败：" + (e.message || String(e)));
    } finally {
      setBackingUp(false);
    }
  };

  const [verifying, setVerifying] = useState(false);
  const verifyBackup = async () => {
    if (!isTauri) return;
    setVerifying(true);
    try {
      const backups = await db.listBackups();
      if (!backups || backups.length === 0) {
        toast.error("没有备份可验证，请先备份");
        return;
      }
      const latest = backups[0];
      const r = await db.verifyBackup(latest.path);
      if (r.checksum_ok && r.integrity_ok) {
        toast.success("恢复演练通过：最新备份校验和匹配 + SQLite 完整性 ok");
      } else {
        toast.error(
          "恢复演练未通过：校验和" +
            (r.checksum_ok ? "匹配" : "不匹配") +
            "，完整性 " +
            (r.integrity_ok ? "ok" : r.integrity_detail)
        );
      }
    } catch (e) {
      toast.error("恢复演练失败：" + (e.message || String(e)));
    } finally {
      setVerifying(false);
    }
  };

  // WP-44 外部时间戳锚点：向 TSA 取当前链头时间戳并回存
  const [anchoring, setAnchoring] = useState(false);
  const anchorChain = async () => {
    const url = (form.tsaUrl || "").trim();
    if (!url) {
      toast.error("请先填写 TSA 服务端点");
      return;
    }
    setAnchoring(true);
    try {
      const r = await db.requestTimestampAnchor(url);
      toast.success(`已锚定链头（TSA 时间 ${r?.gen_time || "?"}）`);
    } catch (e) {
      toast.error("锚定失败（降级：未锚定）：" + (e.message || String(e)));
    } finally {
      setAnchoring(false);
    }
  };

  useEffect(() => {
    if (open) setForm(loadSettings());
  }, [open]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="w-md">
        <DialogHeader>
          <span className="icon-tile accent">
            <Settings size={15} />
          </span>
          <div className="min-w-0 flex-1">
            <DialogTitle>LLM 设置</DialogTitle>
            <DialogDescription>
              OpenAI 兼容接口，可指向 OpenAI / DeepSeek / 通义 / vLLM / Ollama 等。API 密钥不再落
              明文 SQLite，改存系统钥匙串（存储位置见下方状态）。
            </DialogDescription>
            <EgressHint settings={form} />
            <SecretStorageHint />
          </div>
        </DialogHeader>
        <div className="grid gap-3 py-2">
          {/* LLM 接口（对话 / 结构化抽取） */}
          <div className="grid gap-2 rounded-md border p-3">
            <div className="text-foreground text-xs font-medium">LLM 接口（对话 / 结构化抽取）</div>
            <div>
              <label className="field-label">Base URL</label>
              <input
                className="field-input w-full"
                value={form.baseURL}
                onChange={set("baseURL")}
                placeholder="https://api.openai.com/v1"
              />
            </div>
            <div>
              <label className="field-label">API Key</label>
              <input
                className="field-input w-full"
                type="password"
                value={form.apiKey}
                onChange={set("apiKey")}
                placeholder="sk-..."
              />
            </div>
            <div>
              <label className="field-label">模型（填写地址后自动加载列表）</label>
              <div className="flex items-center gap-1.5">
                <ModelSelect
                  value={form.model}
                  onChange={set("model")}
                  models={llmModels.models}
                  placeholder={
                    llmModels.loading
                      ? "加载模型列表中…"
                      : llmModels.error
                        ? `加载失败：${llmModels.error}`
                        : llmModels.models.length
                          ? "选择模型"
                          : "填写 Base URL 后自动加载"
                  }
                />
                <Button
                  variant="outline"
                  size="icon"
                  className="shrink-0"
                  onClick={llmModels.reload}
                  disabled={llmModels.loading || !(form.baseURL || "").trim()}
                  title="重新加载模型列表"
                >
                  <RefreshCw size={13} className={llmModels.loading ? "animate-spin" : ""} />
                </Button>
              </div>
            </div>
          </div>
          {/* 向量化（embedding）接口：可与 LLM 不同服务，留空跟随 LLM 接口 */}
          <div className="grid gap-2 rounded-md border p-3">
            <div className="text-foreground text-xs font-medium">向量化接口（embedding）</div>
            <div className="text-muted-foreground text-[11px]">
              用于语义检索增强匹配。留空则跟随上方 LLM 接口。
            </div>
            <div>
              <label className="field-label">Base URL（留空跟随 LLM）</label>
              <input
                className="field-input w-full"
                value={form.embeddingBaseURL ?? ""}
                onChange={set("embeddingBaseURL")}
                placeholder="http://192.168.1.130:4000/v1"
              />
            </div>
            <div>
              <label className="field-label">API Key（留空跟随 LLM）</label>
              <input
                className="field-input w-full"
                type="password"
                value={form.embeddingApiKey ?? ""}
                onChange={set("embeddingApiKey")}
                placeholder="ollama"
              />
            </div>
            <div>
              <label className="field-label">模型（填写地址后自动加载列表）</label>
              <div className="flex items-center gap-1.5">
                <ModelSelect
                  value={form.embeddingModel}
                  onChange={set("embeddingModel")}
                  models={embModels.models}
                  placeholder={
                    embModels.loading
                      ? "加载模型列表中…"
                      : embModels.error
                        ? `加载失败：${embModels.error}`
                        : embModels.models.length
                          ? "选择模型"
                          : "填写 Base URL 后自动加载"
                  }
                />
                <Button
                  variant="outline"
                  size="icon"
                  className="shrink-0"
                  onClick={embModels.reload}
                  disabled={
                    embModels.loading || (!(form.embeddingBaseURL || "").trim() && !form.baseURL)
                  }
                  title="重新加载模型列表"
                >
                  <RefreshCw size={13} className={embModels.loading ? "animate-spin" : ""} />
                </Button>
              </div>
            </div>
          </div>
          {/* 重排序（rerank）接口：可选精排通道；模型留空 = 关闭 */}
          <div className="grid gap-2 rounded-md border p-3">
            <div className="text-foreground text-xs font-medium">重排序接口（rerank）</div>
            <div className="text-muted-foreground text-[11px]">
              匹配前对每条款的候选检测项按相关度精排，降低送进判定模型的噪声。 模型留空 =
              关闭精排（召回原序直接进匹配）。地址留空则跟随上方 LLM 接口。
            </div>
            <div>
              <label className="field-label">Base URL（留空跟随 LLM）</label>
              <input
                className="field-input w-full"
                value={form.rerankBaseURL ?? ""}
                onChange={set("rerankBaseURL")}
                placeholder="http://192.168.1.130:4000/v1"
              />
            </div>
            <div>
              <label className="field-label">API Key（留空跟随 LLM）</label>
              <input
                className="field-input w-full"
                type="password"
                value={form.rerankApiKey ?? ""}
                onChange={set("rerankApiKey")}
                placeholder="sk-…"
              />
            </div>
            <div>
              <label className="field-label">模型（留空关闭精排）</label>
              <div className="flex items-center gap-1.5">
                <ModelSelect
                  value={form.rerankModel ?? ""}
                  onChange={set("rerankModel")}
                  models={rrModels.models}
                  placeholder={
                    rrModels.loading
                      ? "加载模型列表中…"
                      : rrModels.error
                        ? `加载失败：${rrModels.error}`
                        : rrModels.models.length
                          ? "选择模型（或留空关闭）"
                          : "填写 Base URL 后自动加载"
                  }
                />
                <Button
                  variant="outline"
                  size="icon"
                  className="shrink-0"
                  onClick={rrModels.reload}
                  disabled={
                    rrModels.loading || (!(form.rerankBaseURL || "").trim() && !form.baseURL)
                  }
                  title="重新加载模型列表"
                >
                  <RefreshCw size={13} className={rrModels.loading ? "animate-spin" : ""} />
                </Button>
              </div>
            </div>
          </div>
          <label className="text-muted-foreground flex items-center gap-2 text-xs select-none">
            <input
              type="checkbox"
              className="accent-brand"
              checked={form.enableThinking === true}
              onChange={(e) => setForm((f) => ({ ...f, enableThinking: e.target.checked }))}
            />
            开启思考模式（Qwen3 等思考模型；关闭更快，结构化抽取建议关闭）
          </label>
          <label className="text-muted-foreground flex items-center gap-2 text-xs select-none">
            <input
              type="checkbox"
              className="accent-brand"
              checked={form.trackUsage !== false}
              onChange={(e) => setForm((f) => ({ ...f, trackUsage: e.target.checked }))}
            />
            追踪 token 用量（成本观测；部分端点不支持 stream_options 时可关闭）
          </label>
          <div>
            <label className="field-label">并发调用数（本地推理建议 1，云 API 可调大）</label>
            <input
              className="field-input w-full"
              type="number"
              min="1"
              max="8"
              value={form.concurrency ?? 1}
              onChange={(e) =>
                setForm((f) => ({ ...f, concurrency: Math.max(1, Number(e.target.value) || 1) }))
              }
            />
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div>
              <label className="field-label">向量召回窗口 topK</label>
              <input
                className="field-input w-full"
                type="number"
                min="5"
                max="50"
                value={form.vectorTopK ?? 10}
                onChange={(e) =>
                  setForm((f) => ({ ...f, vectorTopK: Math.max(1, Number(e.target.value) || 10) }))
                }
              />
            </div>
            <div>
              <label className="field-label">向量相似度阈值</label>
              <input
                className="field-input w-full"
                type="number"
                min="0"
                max="1"
                step="0.05"
                value={form.vectorMinScore ?? 0.5}
                onChange={(e) =>
                  setForm((f) => ({
                    ...f,
                    vectorMinScore: Math.min(1, Math.max(0, Number(e.target.value) || 0.5)),
                  }))
                }
              />
            </div>
          </div>
          {/* P4c: 退役观测（双跑差异率）——本体 vs 硬编码 */}
          <RetirementObservability />
          {/* v35: 预检门禁规则启停控制 */}
          <div className="grid gap-2 rounded-md border p-3">
            <div className="text-foreground text-xs font-medium">预检门禁规则（对齐前校验）</div>
            <div className="text-muted-foreground text-[11px]">
              禁用后该规则不参与预检（不落库、不展示）。默认全部启用。
            </div>
            {[
              {
                key: "completeness",
                label: "完整性校验",
                desc: "样品名/标准号/检测值/签字缺失 → 拦截",
              },
              { key: "format", label: "格式校验", desc: "单位尾随空格、非数值 → 预警" },
              { key: "timeliness", label: "标准时效性校验", desc: "声明标准被替代/不在库 → 拦截" },
              {
                key: "consistency",
                label: "逻辑一致性校验",
                desc: '结论与实测值矛盾（如"未检出"但值>0）→ 拦截',
              },
              { key: "rounding", label: "数值修约校验", desc: "同参数修约位数不一致 → 拦截" },
              {
                key: "timelogic",
                label: "时间逻辑校验",
                desc: "检测日<接收日 或 报告日<检测日 → 拦截",
              },
              { key: "delta", label: "差值检查", desc: "同产品历史报告同指标值波动>20% → 拦截" },
            ].map((r) => (
              <label key={r.key} className="flex cursor-pointer items-center gap-2 text-xs">
                <input
                  type="checkbox"
                  checked={form.preflightRules?.[r.key] !== false}
                  onChange={(e) =>
                    setForm((f) => ({
                      ...f,
                      preflightRules: { ...(f.preflightRules || {}), [r.key]: e.target.checked },
                    }))
                  }
                />
                <span className="text-foreground">{r.label}</span>
                <span className="text-muted-foreground text-[10px]">{r.desc}</span>
              </label>
            ))}
          </div>
          {/* 解析链路（MinerU / Popo）：自成一套读写，保存按钮在面板内（不进 LLM 保存闸门） */}
          <ParseSettingsPanel />
          {/* WP-44 外部时间戳锚点（RFC 3161）：给本机结论哈希链取一枚外部时间戳 */}
          <div className="grid gap-2 rounded-md border p-3">
            <div className="text-foreground text-xs font-medium">外部时间戳锚点（RFC 3161）</div>
            <div className="text-muted-foreground text-[11px]">
              向 TSA 服务端点取当前结论链头的一枚时间戳并回存，为「本机哈希链」提供外部存在性证明。
              只发送链头哈希（不含报告正文）；TSA 不可达时降级为「未锚定」，不静默通过。
            </div>
            <div>
              <label className="field-label">TSA 服务端点</label>
              <input
                className="field-input w-full"
                placeholder="https://tsa.example/timestamp"
                value={form.tsaUrl || ""}
                onChange={set("tsaUrl")}
              />
            </div>
            {isTauri && (
              <div className="flex items-center gap-2">
                <Button variant="outline" onClick={anchorChain} disabled={anchoring}>
                  {anchoring ? "锚定中…" : "锚定链头"}
                </Button>
                <span className="text-muted-foreground text-[11px]">
                  锚定后「完整性」角标转为已锚定；整段重建本机链会触发锚点失配报红。
                </span>
              </div>
            )}
          </div>
        </div>
        <DialogFooter>
          <Button
            variant="outline"
            onClick={test}
            disabled={testing || !form.baseURL || !form.apiKey || !form.model}
          >
            {testing ? "测试中…" : "测试连接"}
          </Button>
          {isTauri && (
            <>
              <Button variant="outline" onClick={backup} disabled={backingUp}>
                {backingUp ? "备份中…" : "备份数据"}
              </Button>
              <Button variant="outline" onClick={verifyBackup} disabled={verifying}>
                {verifying ? "演练中…" : "恢复演练"}
              </Button>
            </>
          )}
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            取消
          </Button>
          <Button onClick={save}>保存</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
