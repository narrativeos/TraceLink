// ============================================================================/
// db/vectors.rs 命令壳（WP-2 从 trace-core 抽出：壳 = Tauri 适配层，impl 在 core）
// ----------------------------------------------------------------------------
// 每个壳的函数体与拆分前一致；签名保持（State<DbState> / AppHandle 不变），
// 注册在 desktop-app/src/lib.rs 的 generate_handler!。
// ============================================================================
use tauri::State;
use trace_core::db::vectors::list_collection_embeddings_impl;
use trace_core::db::vectors::vector_search_conn;
use trace_core::db::DbState;
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn upsert_embedding(
    db: State<DbState>,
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

#[tauri::command]
pub fn vector_search(
    db: State<DbState>,
    collection: String,
    query_vector: Vec<f32>,
    top_k: i32,
) -> Result<Vec<serde_json::Value>, String> {
    let conn = db.lock();
    vector_search_conn(&conn, collection, query_vector, top_k)
}

#[tauri::command]
pub fn get_embedding(
    db: State<DbState>,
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

#[tauri::command]
pub fn delete_embedding(
    db: State<DbState>,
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

#[tauri::command]
pub fn list_collection_embeddings(
    db: State<DbState>,
    collection: String,
) -> Result<Vec<serde_json::Value>, String> {
    let conn = db.lock();
    list_collection_embeddings_impl(&conn, &collection)
}
