// ============================================================================
// golden 用例 × 生产实现（Rust）门禁（WP-09 · B1 第三处的生产侧）
// ----------------------------------------------------------------------------
// tests/golden/*.json 是人工核对过的用例集，过去只被 JS 侧断言了一半：
// tests/eval-matching.mjs 消费 concept_candidates / standard_applicability，
// 而 excluded_chapters / excluded_dimensions / assumed_matched / covered_clauses /
// mappings **没有任何断言读它们**（那些断言原本挂在生产零调用的 JS 复刻件
// chapterGate.js / referenceChain.js 上，WP-08 退役后成了孤儿字段）。
// 后果：线上跑的 Rust 预筛/门控对这批用例没有回归保护，而离线召回率又只描述
// JS 克隆件（见 tests/fixtures/prefilter_candidates.json 的 // 段）。
// 本文件把每个字段接到对应的生产函数上，其中 ① 是**强制召回门禁**：
// golden 认定「这条检测项应能被判给这个条款」⇒ 生产候选集里必须有它，
// 漏召回直接红，而不是塌成一个大数里看不出来的召回率。
// 落地当天就抓到一处真实分歧（见 ① 注释与 REMEDIATION_PLAN §3.1 WP-09c）。
// ============================================================================
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use trace_core::alignment::candidates::{
    build_clause_concept_map, build_item_concept_map, concept_hits_for_clause, prefilter,
    PrefilterInput,
};
use trace_core::alignment::gating::{
    check_standard_applicability, get_declared_chapter_exclusions,
};
use trace_core::alignment::ontology_index::build_concept_index;
use trace_core::alignment::reference_chain::expand_covered_clauses;

/// 全部 golden 用例（按文件名排序，保证失败信息可复现）
fn cases() -> Vec<Value> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../web-ui/tests/golden");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .expect("tests/golden 目录缺失")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let raw = std::fs::read_to_string(&p).expect("golden 用例读取失败");
            serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{p:?} 不是合法 JSON: {e}"))
        })
        .collect()
}

fn case_id(c: &Value) -> String {
    c["id"].as_str().unwrap_or("?").to_string()
}

fn rows(c: &Value, key: &str) -> Vec<Value> {
    c.get(key).and_then(|v| v.as_array()).cloned().unwrap_or_default()
}

fn str_set(v: &Value) -> HashSet<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str()).map(String::from).collect())
        .unwrap_or_default()
}

fn sorted(set: &HashSet<String>) -> Vec<String> {
    let mut v: Vec<String> = set.iter().cloned().collect();
    v.sort();
    v
}

/// 生产口径的概念索引（golden 的 snapshot 只带 concepts，横向关系边为空）
fn index_of(case: &Value) -> trace_core::alignment::ontology_index::ConceptIndex {
    let snapshot = case.get("snapshot").cloned().unwrap_or(Value::Null);
    build_concept_index(&rows(&snapshot, "concepts"), &rows(&snapshot, "relations"))
}

/// 跑生产 prefilter。向量检索是 IO 部分，按空传入 ⇒ 度量的是确定性候选路的召回
fn run_prefilter(case: &Value) -> Value {
    let standard = case["standard"].clone();
    let report = case["report"].clone();
    let index = index_of(case);
    let result = prefilter(&PrefilterInput {
        standard: &standard,
        report: &report,
        clause_vector_hits: &HashMap::new(),
        concept_index: Some(&index),
        concept_vector_index: None,
        negative_item_ids: &HashMap::new(),
    });
    let mut by_clause: serde_json::Map<String, Value> = serde_json::Map::new();
    for pair in &result.pairs {
        let clause_id = pair["clause"]["clause_id"].as_str().unwrap_or("").to_string();
        let ids: Vec<Value> =
            rows(pair, "candidates").iter().filter_map(|it| it.get("item_id").cloned()).collect();
        by_clause.insert(clause_id, Value::Array(ids));
    }
    let skipped: Vec<Value> =
        result.skipped.iter().filter_map(|s| s.get("clause_id").cloned()).collect();
    serde_json::json!({ "pairs": Value::Object(by_clause), "skipped": skipped })
}

// ==== ① mappings：强制召回门禁 =============================================
// golden 认定「这条检测项应能被判给这个条款」⇒ 生产预筛的候选集里必须有它。
// 召回是 LLM 判对的前提：预筛漏了，后面再怎么判也救不回来，所以漏召回必须直接红，
// 而不是变成一个更低的召回率数字。
// 本门禁落地时的第一个发现：case-keyword-only（报告 subject={} + 章标题「1 接地」）
// 里两条条款被 prefilter 判「不适用」而整条消失。根因是章级范围由**标题正则猜**出来
// （适用对象=接地装置），而 is_applicable 把「报告缺该维度」当成「不适用」；
// 同一输入下章节硬门控却是放行（case-chapter-no-subject-pass 明写「不因缺设备误删章节」），
// 两个门控方向相反 ⇒ 报告少写一个设备字段就能让一章条款静默漏检。
// 修复：candidates/chapter.rs::relax_without_subject_signal —— 只撤猜出来的范围，
// 条款自己标注的 applies_to 仍然拦（钉在 candidates::tests 的两条单测里）。
#[test]
fn golden_mappings_are_recalled_by_production_prefilter() {
    let mut misses: Vec<String> = Vec::new();
    let mut checked = 0usize;
    for case in cases() {
        let mappings = case["expected"]["mappings"].as_object().cloned().unwrap_or_default();
        if mappings.is_empty() {
            continue;
        }
        let pref = run_prefilter(&case);
        for (clause_id, item) in mappings {
            checked += 1;
            let want = item.as_str().unwrap_or("");
            let candidates = match pref["pairs"].get(&clause_id).and_then(|v| v.as_array()) {
                Some(ids) => ids.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>(),
                None => {
                    misses.push(format!("{}: 条款 {clause_id} 被预筛跳过", case_id(&case)));
                    continue;
                }
            };
            if !candidates.contains(&want) {
                misses.push(format!(
                    "{}: {clause_id} 候选 {candidates:?} 漏召回 {want}",
                    case_id(&case)
                ));
            }
        }
    }
    assert!(checked >= 5, "mappings 断言覆盖不应缩水: {checked}");
    assert!(misses.is_empty(), "生产预筛漏召回 golden 认定的配对:\n{}", misses.join("\n"));
}

// ==== ② assumed_matched：应进入匹配的条款不得被适用性门控跳过 ==============
#[test]
fn golden_assumed_clauses_are_not_skipped() {
    let mut misses: Vec<String> = Vec::new();
    let mut checked = 0usize;
    for case in cases() {
        let assumed = rows(&case["expected"], "assumed_matched");
        if assumed.is_empty() {
            continue;
        }
        let pref = run_prefilter(&case);
        let skipped = str_set(&pref["skipped"]);
        for c in assumed.iter().filter_map(|v| v.as_str()) {
            checked += 1;
            if skipped.contains(c) {
                misses.push(format!("{}: {c} 被预筛跳过", case_id(&case)));
            }
            if pref["pairs"].get(c).is_none() {
                misses.push(format!("{}: {c} 未进入候选生成", case_id(&case)));
            }
        }
    }
    assert!(checked >= 5, "assumed_matched 断言覆盖不应缩水: {checked}");
    assert!(misses.is_empty(), "golden 应可匹配的条款被生产预筛漏掉:\n{}", misses.join("\n"));
}

// ==== ③ concept_candidates：概念中介路（与 JS 侧 eval-matching 同一批期望）==
#[test]
fn golden_concept_candidates_match_rust_concept_path() {
    let mut misses: Vec<String> = Vec::new();
    let mut checked = 0usize;
    for case in cases() {
        let want = case["expected"]["concept_candidates"].as_object().cloned().unwrap_or_default();
        if want.is_empty() {
            continue;
        }
        let standard = &case["standard"];
        let report = &case["report"];
        let index = index_of(&case);
        let clause_map = build_clause_concept_map(&rows(standard, "clauseOnto"));
        let item_map = build_item_concept_map(&rows(report, "itemOnto"));
        let items = rows(report, "test_items");
        for (clause_id, want_ids) in want {
            checked += 1;
            let got: HashSet<String> =
                concept_hits_for_clause(Some(&index), &clause_map, &item_map, &items, &clause_id)
                    .iter()
                    .filter_map(|it| it.get("item_id").and_then(|v| v.as_str()))
                    .map(String::from)
                    .collect();
            let expect: HashSet<String> = want_ids
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str()).map(String::from).collect())
                .unwrap_or_default();
            if got != expect {
                misses.push(format!(
                    "{}: {clause_id} got {:?} want {:?}",
                    case_id(&case),
                    sorted(&got),
                    sorted(&expect)
                ));
            }
        }
    }
    assert!(checked >= 5, "concept_candidates 断言覆盖不应缩水: {checked}");
    assert!(misses.is_empty(), "概念中介候选与 golden 不符:\n{}", misses.join("\n"));
}

// ==== ④ excluded_chapters + excluded_dimensions：章节硬门控 ================
#[test]
fn golden_chapter_gating_matches_rust_gate() {
    let mut misses: Vec<String> = Vec::new();
    let mut checked = 0usize;
    for case in cases() {
        let expected = &case["expected"];
        let Some(want_chapters) = expected.get("excluded_chapters") else {
            continue;
        };
        checked += 1;
        let report = get_declared_chapter_exclusions(
            &case["standard"],
            &case["report"],
            case.get("snapshot").unwrap_or(&Value::Null),
            None,
        );
        let got_chapters: HashSet<String> =
            report.iter().filter_map(|r| r["chapterId"].as_str().map(String::from)).collect();
        let want: HashSet<String> = want_chapters
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str()).map(String::from).collect())
            .unwrap_or_default();
        if got_chapters != want {
            misses.push(format!(
                "{}: excluded_chapters got {:?} want {:?}",
                case_id(&case),
                sorted(&got_chapters),
                sorted(&want)
            ));
        }
        // 排除维度归因（有声明才比）：章号 → dimension
        if let Some(dims) = expected.get("excluded_dimensions").and_then(|v| v.as_object()) {
            let mut got_dims: HashMap<String, String> = HashMap::new();
            for r in &report {
                if let (Some(ch), Some(d)) = (r["chapterId"].as_str(), r["dimension"].as_str()) {
                    got_dims.insert(ch.to_string(), d.to_string());
                }
            }
            for (ch, want_dim) in dims {
                let want_dim = want_dim.as_str().unwrap_or("");
                if got_dims.get(ch).map(|s| s.as_str()) != Some(want_dim) {
                    misses.push(format!(
                        "{}: 章 {ch} 排除维度 got {:?} want {want_dim:?}",
                        case_id(&case),
                        got_dims.get(ch)
                    ));
                }
            }
        }
    }
    assert!(checked >= 20, "excluded_chapters 断言覆盖不应缩水: {checked}");
    assert!(misses.is_empty(), "章节硬门控与 golden 不符:\n{}", misses.join("\n"));
}

// ==== ⑤ standard_applicability：标准级适用性（版本 / 设备覆盖 / 电压）======
#[test]
fn golden_standard_applicability_matches_rust_gate() {
    let mut misses: Vec<String> = Vec::new();
    let mut checked = 0usize;
    for case in cases() {
        let expected = &case["expected"]["standard_applicability"];
        if expected.is_null() {
            continue;
        }
        checked += 1;
        let got = check_standard_applicability(&case["standard"], &case["report"]);
        if got["verdict"] != expected["verdict"] {
            misses.push(format!(
                "{}: verdict got {} want {}",
                case_id(&case),
                got["verdict"],
                expected["verdict"]
            ));
        }
        if expected.get("dimension").is_some() && got["dimension"] != expected["dimension"] {
            misses.push(format!(
                "{}: dimension got {} want {}",
                case_id(&case),
                got["dimension"],
                expected["dimension"]
            ));
        }
    }
    assert!(checked >= 4, "standard_applicability 断言覆盖不应缩水: {checked}");
    assert!(misses.is_empty(), "标准级适用性与 golden 不符:\n{}", misses.join("\n"));
}

// ==== ⑥ covered_clauses：引用链覆盖（双向）================================
// 正向：golden 认定 covered←via 的，生产引用链必须给出同一 via。
// 反向：生产判为覆盖、golden 未认定的也算失败——引用链过宽会把必检项吞成
// 「已由引用覆盖」，那是假阴性（漏检）方向上的错误，比漏召回更危险。
#[test]
fn golden_reference_chain_coverage_matches_rust_chain() {
    let mut misses: Vec<String> = Vec::new();
    let mut checked = 0usize;
    for case in cases() {
        let expected = case["expected"]["covered_clauses"].as_object().cloned().unwrap_or_default();
        let matched: Vec<String> = rows(&case["expected"], "assumed_matched")
            .iter()
            .filter_map(|v| v.as_str())
            .map(String::from)
            .collect();
        if expected.is_empty() && matched.is_empty() {
            continue;
        }
        checked += 1;
        let clause_refs = rows(&case["standard"], "clauseRefs");
        let all_ids: Vec<String> = rows(&case["standard"], "clauses")
            .iter()
            .filter_map(|c| c.get("clause_id").and_then(|v| v.as_str()))
            .map(String::from)
            .collect();
        let covered = expand_covered_clauses(&matched, &clause_refs, Some(&all_ids));
        for (want_clause, via) in &expected {
            let via = via.as_str().unwrap_or("");
            match covered.get(want_clause) {
                Some(info) if info.via == via => {}
                other => misses.push(format!(
                    "{}: {want_clause} via got {:?} want {via}",
                    case_id(&case),
                    other.map(|o| o.via.clone())
                )),
            }
        }
        for clause_id in covered.keys() {
            if !expected.contains_key(clause_id) {
                misses.push(format!(
                    "{}: {clause_id} 被引用链覆盖，但 golden 未认定（必检项有被吞风险）",
                    case_id(&case)
                ));
            }
        }
    }
    assert!(checked >= 4, "covered_clauses 断言覆盖不应缩水: {checked}");
    assert!(misses.is_empty(), "引用链覆盖与 golden 不符:\n{}", misses.join("\n"));
}

// ==== ⑦ 无孤儿字段：expected 的每个键都必须有消费者 ========================
// 这条断言就是 WP-09 的验收项本身。过去五个字段没有生产侧消费者，
// tests/eval-matching.mjs 只能注明「暂时没有断言消费」；孤儿字段意味着
// golden 里躺着一批没人验证的期望值，看起来像覆盖、实际是零覆盖。
#[test]
fn golden_expected_keys_have_no_orphans() {
    const COVERED_BY_RUST: [&str; 6] = [
        "mappings",
        "assumed_matched",
        "concept_candidates",
        "excluded_chapters",
        "excluded_dimensions",
        "covered_clauses",
    ];
    // JS 侧 tests/eval-matching.mjs 消费的字段（Rust 侧本文件也消费，见 ⑤）
    const COVERED_BY_JS: [&str; 1] = ["standard_applicability"];
    let mut orphans: Vec<String> = Vec::new();
    for case in cases() {
        if let Some(obj) = case["expected"].as_object() {
            for k in obj.keys() {
                if !COVERED_BY_RUST.contains(&k.as_str()) && !COVERED_BY_JS.contains(&k.as_str()) {
                    orphans.push(format!("{}: {k}", case_id(&case)));
                }
            }
        }
    }
    assert!(
        orphans.is_empty(),
        "golden 出现无人断言的 expected 字段（要么接上消费者，要么删字段）:\n{}",
        orphans.join("\n")
    );
}
