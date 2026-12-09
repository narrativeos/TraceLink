/// conn 版向量检索（供对齐流水线内部复用，避免 State 依赖）：
/// 在指定 collection 内做暴力余弦相似度，返回 top_k 条 `{ ref_id, ref_context, text, score }`。
pub fn vector_search_conn(
    conn: &rusqlite::Connection,
    collection: String,
    query_vector: Vec<f32>,
    top_k: i32,
) -> Result<Vec<serde_json::Value>, String> {
    let dim = query_vector.len() as i32;

    let mut stmt = conn
        .prepare("SELECT ref_id, ref_context, text, vector FROM embeddings WHERE collection = ?1 AND dim = ?2")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![collection, dim], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Vec<u8>>(3)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    // 暴力余弦相似度
    let mut scored: Vec<(String, Option<String>, Option<String>, f64)> = rows
        .into_iter()
        .filter_map(|(ref_id, ctx, text, blob)| {
            let stored: Vec<f32> = blob
                .chunks(4)
                .filter_map(|c| {
                    if c.len() == 4 {
                        Some(f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    } else {
                        None
                    }
                })
                .collect();
            if stored.len() != query_vector.len() {
                return None;
            }
            let dot: f64 = query_vector
                .iter()
                .zip(stored.iter())
                .map(|(a, b)| (*a as f64) * (*b as f64))
                .sum();
            let mag_q: f64 = query_vector
                .iter()
                .map(|v| (*v as f64).powi(2))
                .sum::<f64>()
                .sqrt();
            let mag_s: f64 = stored
                .iter()
                .map(|v| (*v as f64).powi(2))
                .sum::<f64>()
                .sqrt();
            let sim = if mag_q > 0.0 && mag_s > 0.0 {
                dot / (mag_q * mag_s)
            } else {
                0.0
            };
            Some((ref_id, ctx, text, sim))
        })
        .collect();

    scored.sort_by(|a, b| b.3.partial_cmp(&a.3).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(top_k as usize);

    Ok(scored
        .into_iter()
        .map(|(ref_id, ctx, text, score)| {
            serde_json::json!({
                "ref_id": ref_id,
                "ref_context": ctx,
                "text": text,
                "score": score,
            })
        })
        .collect())
}

/// 列出集合中全部向量（P6：加载概念向量供语义 fallback 使用）
/// 返回 [{ref_id, vector, text}]；同一 ref_id 多 model 时取最新一条。
pub fn list_collection_embeddings_impl(
    conn: &rusqlite::Connection,
    collection: &str,
) -> Result<Vec<serde_json::Value>, String> {
    let mut stmt = conn
        .prepare("SELECT ref_id, vector, text FROM embeddings WHERE collection = ?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params![collection], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Vec<u8>>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    Ok(rows
        .into_iter()
        .map(|(ref_id, blob, text)| {
            let vector: Vec<f32> = blob
                .chunks(4)
                .filter_map(|c| {
                    if c.len() == 4 {
                        Some(f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    } else {
                        None
                    }
                })
                .collect();
            serde_json::json!({
                "ref_id": ref_id,
                "vector": vector,
                "text": text,
            })
        })
        .collect())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/vectors.rs → impl）----
#[allow(clippy::too_many_arguments)]
pub fn upsert_embedding_impl(
    db: &crate::db::DbState,
    collection: String,
    ref_id: String,
    model: String,
    dim: i32,
    vector: Vec<f32>,
    text: Option<String>,
    ref_context: Option<String>,
) -> Result<(), String> {
    let conn = db.lock();
    // 将 f32 向量序列化为 BLOB
    let blob: Vec<u8> = vector.iter().flat_map(|f| f.to_le_bytes()).collect();
    conn.execute(
        "INSERT OR REPLACE INTO embeddings (collection, ref_id, ref_context, model, dim, vector, text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        rusqlite::params![collection, ref_id, ref_context, model, dim, blob, text],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/vectors.rs → impl）----
pub fn vector_search_impl(
    db: &crate::db::DbState,
    collection: String,
    query_vector: Vec<f32>,
    top_k: i32,
) -> Result<Vec<serde_json::Value>, String> {
    let conn = db.lock();
    vector_search_conn(&conn, collection, query_vector, top_k)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/vectors.rs → impl）----
pub fn get_embedding_impl(
    db: &crate::db::DbState,
    collection: String,
    ref_id: String,
    model: String,
) -> Result<Option<Vec<f32>>, String> {
    let conn = db.lock();
    let blob: Option<Vec<u8>> = conn
        .query_row(
            "SELECT vector FROM embeddings WHERE collection = ?1 AND ref_id = ?2 AND model = ?3",
            rusqlite::params![collection, ref_id, model],
            |row| row.get(0),
        )
        .ok();

    Ok(blob.map(|b| {
        b.chunks(4)
            .filter_map(|c| {
                if c.len() == 4 {
                    Some(f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                } else {
                    None
                }
            })
            .collect()
    }))
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/db/vectors.rs → impl）----
pub fn delete_embedding_impl(
    db: &crate::db::DbState,
    collection: String,
    ref_id: String,
    model: String,
) -> Result<(), String> {
    let conn = db.lock();
    conn.execute(
        "DELETE FROM embeddings WHERE collection = ?1 AND ref_id = ?2 AND model = ?3",
        rusqlite::params![collection, ref_id, model],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::migrate;

    /// list_collection_embeddings：列出集合全部向量（P6 概念向量加载）
    #[test]
    fn test_list_collection_embeddings() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        migrate(&conn).unwrap();

        // 写入两条 concept 向量（f32 小端 BLOB）
        let blob = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        conn.execute(
            "INSERT INTO embeddings (collection, ref_id, model, dim, vector, text) VALUES ('concept','c-a','m',2,?1,'变压器')",
            rusqlite::params![blob(&[1.0f32, 0.0])],
        ).unwrap();
        conn.execute(
            "INSERT INTO embeddings (collection, ref_id, model, dim, vector, text) VALUES ('concept','c-b','m',2,?1,'绕组')",
            rusqlite::params![blob(&[0.0f32, 1.0])],
        ).unwrap();
        // 另一集合（clause）→ 不应返回
        conn.execute(
            "INSERT INTO embeddings (collection, ref_id, model, dim, vector) VALUES ('clause','s1#c1','m',2,?1)",
            rusqlite::params![blob(&[0.5f32, 0.5])],
        ).unwrap();

        let rows = list_collection_embeddings_impl(&conn, "concept").unwrap();
        assert_eq!(rows.len(), 2);
        let a = rows.iter().find(|r| r["ref_id"] == "c-a").unwrap();
        assert_eq!(a["vector"], serde_json::json!([1.0, 0.0]));
        assert_eq!(a["text"], "变压器");
        let b = rows.iter().find(|r| r["ref_id"] == "c-b").unwrap();
        assert_eq!(b["vector"], serde_json::json!([0.0, 1.0]));

        // 空集合 → 空
        assert!(list_collection_embeddings_impl(&conn, "report_item")
            .unwrap()
            .is_empty());
    }
}
