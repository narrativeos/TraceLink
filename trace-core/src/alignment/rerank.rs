// ============================================================================
// 匹配前候选精排（rerank，可选通道）
// ----------------------------------------------------------------------------
// 四路召回（concept ∪ keyword ∪ vector ∪ chapter）解决「该召回的都召回」，
// 但候选次序与噪声水平直接决定 match LLM 的判定质量。设置页配置了重排序模型
// （LiteLLM /v1/rerank，Cohere 兼容形状）后，对每条款的候选检测项做一次
// query-document 相关度精排；未配置或调用失败一律保留原序（降级不中断）。
//
// 确定性契约：golden_prefilter / golden 门禁默认不配置 rerank 模型
// （rerank_model 空 = 通道关闭），引入前后行为逐字节一致。
//
// 出境边界：单次请求发送的是条款查询文本（title+text 截断）与候选检测项文本
// （name+test_method），属外发字段类别中的「条款正文节选 / 检测项名称 /
// 试验方法」；通道告知走前端 egressChannels（egress.js 已列 rerank 通道）。
// ============================================================================
use serde_json::{json, Value};

use crate::import::llm::{self, LlmSettings};

/// 查询/文档文本上限：rerank 模型窗口普遍有限，服务端截断不如客户端显式截断可控
const MAX_CHARS: usize = 512;

fn clip(s: &str) -> String {
    s.chars().take(MAX_CHARS).collect()
}

/// 条款查询文本：title + 正文节选 + keywords（与向量路查询构造同源，口径略宽）
fn clause_query(clause: &Value) -> String {
    let title = clause.get("title").and_then(|v| v.as_str()).unwrap_or("");
    let text = clause
        .get("text")
        .and_then(|v| v.as_str())
        .or_else(|| clause.get("content").and_then(|v| v.as_str()))
        .unwrap_or("");
    let keywords = clause
        .get("keywords")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|k| k.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    clip(format!("{} {} {}", title, text, keywords).trim())
}

/// 候选检测项文档文本：name + test_method（与 match prompt 展示的候选字段一致）
fn candidate_doc(cand: &Value) -> String {
    let name = cand.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let method = cand
        .get("test_method")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    clip(format!("{} {}", name, method).trim())
}

/// 对单条款的候选集做重排序：原地重排并逐项标注 `rerank_score`。
/// 候选数 < 2 或模型未配置时无操作；错误上抛由调用方降级（保留原序）。
pub fn rerank_clause_candidates(
    settings: &LlmSettings,
    clause: &Value,
    cands: &mut Vec<Value>,
) -> Result<(), String> {
    if cands.len() < 2 {
        return Ok(());
    }
    let query = clause_query(clause);
    if query.is_empty() {
        return Ok(());
    }
    let docs: Vec<String> = cands.iter().map(candidate_doc).collect();
    let hits = llm::rerank(settings, &query, &docs)?;
    if hits.is_empty() {
        return Ok(());
    }
    // 命中项按分降序在前；未命中项按原相对顺序垫尾（不丢候选，保召回）
    let mut seen = vec![false; cands.len()];
    let mut order: Vec<(usize, Option<f64>)> = Vec::with_capacity(cands.len());
    for (idx, score) in hits {
        if idx < cands.len() && !seen[idx] {
            seen[idx] = true;
            order.push((idx, Some(score)));
        }
    }
    for (idx, was_seen) in seen.iter().enumerate() {
        if !was_seen {
            order.push((idx, None));
        }
    }
    let old = std::mem::take(cands);
    *cands = order
        .into_iter()
        .map(|(i, score)| {
            let mut v = old[i].clone();
            if let Some(s) = score {
                v["rerank_score"] = json!(s);
            }
            v
        })
        .collect();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> LlmSettings {
        LlmSettings {
            base_url: "http://127.0.0.1:9/v1".into(), // 不可达：rerank 调用必失败（测降级路径）
            api_key: "k".into(),
            model: "m".into(),
            temperature: 0.0,
            enable_thinking: false,
            embedding_base_url: String::new(),
            embedding_api_key: String::new(),
            embedding_model: "e".into(),
            rerank_base_url: String::new(),
            rerank_api_key: String::new(),
            rerank_model: "r".into(),
            vector_top_k: 10,
            vector_min_score: 0.5,
        }
    }

    #[test]
    fn single_candidate_is_noop() {
        let mut cands = vec![json!({"item_id": "i1", "name": "绝缘电阻"})];
        rerank_clause_candidates(&settings(), &json!({"title": "绝缘电阻"}), &mut cands).unwrap();
        assert_eq!(cands.len(), 1);
        assert!(cands[0].get("rerank_score").is_none());
    }

    #[test]
    fn empty_query_is_noop_without_network() {
        // 条款无任何文本 → 不发起请求（端点不可达也不会报错）
        let mut cands = vec![
            json!({"item_id": "i1", "name": "a"}),
            json!({"item_id": "i2", "name": "b"}),
        ];
        rerank_clause_candidates(&settings(), &json!({}), &mut cands).unwrap();
        assert!(cands[0].get("rerank_score").is_none());
    }

    #[test]
    fn unreachable_endpoint_propagates_error() {
        // 错误上抛（由 matching 侧统一降级为保留原序）
        let mut cands = vec![
            json!({"item_id": "i1", "name": "a"}),
            json!({"item_id": "i2", "name": "b"}),
        ];
        let e = rerank_clause_candidates(&settings(), &json!({"title": "直流电阻"}), &mut cands)
            .unwrap_err();
        assert!(e.contains("Rerank"), "{e}");
    }

    #[test]
    fn clip_bounds_query_length() {
        let long = json!({"title": "x", "text": "啊".repeat(900)});
        let q = clause_query(&long);
        assert!(q.chars().count() <= MAX_CHARS);
    }
}
