// ============================================================================
// 对齐进度事件通道（P5 阶段 B）：Rust → 前端 `alignment://progress`
// ----------------------------------------------------------------------------
// - 节流（trailing，250ms）在 Rust 侧：窗口内只保留最新载荷，至多每窗口发射一次
// - flush：取消在途定时器并立即发射 pending（阶段末权威披露用；幂等）
// - 事件 payload：{ "alignment_id": "...", "payload": <中间数据> }
// - 前端契约：emit_alignment_progress（发射/flush）+ close_alignment_progress（收尾清理）
//   阶段 C 流水线后台化后，Rust 编排直接调 ThrottledEmitter，前端 listen 契约不变
// ============================================================================
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::events::EventSink;
use tokio::task::AbortHandle;

pub const PROGRESS_EVENT: &str = "alignment://progress";
/// 节流窗口（与前端旧 makeLiveEmitter 一致：250ms trailing）
pub const THROTTLE_MS: u64 = 250;

/// 节流发射器：sink 可注入（生产 = AppHandle::emit；测试 = 内存 channel）
pub struct ThrottledEmitter {
    alignment_id: String,
    sink: Arc<dyn Fn(Value) + Send + Sync>,
    pending: Mutex<Option<Value>>,
    timer: Mutex<Option<AbortHandle>>,
}

impl ThrottledEmitter {
    pub fn new(alignment_id: String, sink: Arc<dyn Fn(Value) + Send + Sync>) -> Arc<Self> {
        Arc::new(Self {
            alignment_id,
            sink,
            pending: Mutex::new(None),
            timer: Mutex::new(None),
        })
    }

    /// 节流发射（trailing）：窗口内只保留最新载荷；无在途定时器时启动一个
    pub fn emit(self: &Arc<Self>, payload: Value) {
        *self.pending.lock().unwrap() = Some(payload);
        let mut timer = self.timer.lock().unwrap();
        if timer.is_none() {
            let this = Arc::clone(self);
            *timer = Some(
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(THROTTLE_MS)).await;
                    // 清掉自己的定时器槽位（若 flush 已抢先 take，这里取到 None，无害）
                    this.timer.lock().unwrap().take();
                    this.flush_inner();
                })
                .abort_handle(),
            );
        }
    }

    /// 立即发射 pending（取消在途定时器；幂等——无 pending 时 no-op）
    pub fn flush(self: &Arc<Self>) {
        if let Some(handle) = self.timer.lock().unwrap().take() {
            handle.abort();
        }
        self.flush_inner();
    }

    fn flush_inner(&self) {
        if let Some(payload) = self.pending.lock().unwrap().take() {
            (self.sink)(json!({
                "alignment_id": self.alignment_id,
                "payload": payload,
            }));
        }
    }
}

/// 全局注册表：alignment_id → 节流发射器（每次对齐一个条目，收尾时移除）
#[derive(Default)]
pub struct AlignmentProgressState {
    inner: Mutex<HashMap<String, Arc<ThrottledEmitter>>>,
}

impl AlignmentProgressState {
    /// 注入事件通道（desktop = Tauri AppHandle；api = SSE 广播）
    pub fn get_or_create<S: EventSink + 'static>(
        &self,
        sink: Arc<S>,
        alignment_id: &str,
    ) -> Arc<ThrottledEmitter> {
        let mut map = self.inner.lock().unwrap();
        map.entry(alignment_id.to_string())
            .or_insert_with(|| {
                ThrottledEmitter::new(
                    alignment_id.to_string(),
                    Arc::new(move |v: Value| {
                        sink.emit(crate::events::event_names::ALIGNMENT_PROGRESS, v);
                    }),
                )
            })
            .clone()
    }

    /// 收尾清理：先 flush 尾部 pending（防丢失），再移除条目
    pub fn close(&self, alignment_id: &str) {
        if let Some(emitter) = self.inner.lock().unwrap().remove(alignment_id) {
            emitter.flush();
        }
    }
}

/// 发射进度载荷（节流）；`flush=true` 时立即发射 pending（阶段末权威披露）。
/// `payload=None` + `flush=true` = 纯 flush 信号（不携带新载荷）。
#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

    fn setup() -> (Arc<ThrottledEmitter>, mpsc::Receiver<Value>) {
        let (tx, rx) = mpsc::channel(16);
        let emitter = ThrottledEmitter::new(
            "ALN-T".to_string(),
            // try_send：sink 在 async 上下文调用（blocking_send 会 panic）；容量 16 远大于测试消息数
            Arc::new(move |v: Value| {
                let _ = tx.try_send(v);
            }),
        );
        (emitter, rx)
    }

    #[tokio::test(start_paused = true)]
    async fn coalesces_within_window_trailing() {
        let (em, mut rx) = setup();
        em.emit(json!({"n": 1}));
        em.emit(json!({"n": 2}));
        em.emit(json!({"n": 3}));
        // 窗口内（<250ms）不发射
        assert!(
            tokio::time::timeout(Duration::from_millis(100), rx.recv())
                .await
                .is_err(),
            "节流窗口内不发射"
        );
        // 窗口结束：合并为一次，保留最新载荷
        let v = tokio::time::timeout(Duration::from_millis(1000), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(v["alignment_id"], "ALN-T");
        assert_eq!(v["payload"], json!({"n": 3}));
        assert!(rx.try_recv().is_err(), "窗口内只发射一次");
    }

    #[tokio::test(start_paused = true)]
    async fn flush_emits_pending_immediately_and_idempotent() {
        let (em, mut rx) = setup();
        em.emit(json!({"n": 1}));
        em.flush();
        let v = rx.try_recv().expect("flush 立即发射 pending");
        assert_eq!(v["payload"], json!({"n": 1}));
        em.flush();
        assert!(rx.try_recv().is_err(), "无 pending 时 flush 幂等");
    }

    #[tokio::test(start_paused = true)]
    async fn flush_cancels_timer_and_new_emit_spawns_new_window() {
        let (em, mut rx) = setup();
        em.emit(json!({"n": 1}));
        em.flush();
        assert_eq!(rx.try_recv().unwrap()["payload"], json!({"n": 1}));
        // flush 后再次 emit：必须启动新定时器（否则载荷永远滞留）
        em.emit(json!({"n": 2}));
        let v = tokio::time::timeout(Duration::from_millis(1000), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(v["payload"], json!({"n": 2}));
    }

    #[tokio::test(start_paused = true)]
    async fn flush_overwrites_with_latest_before_emit() {
        let (em, mut rx) = setup();
        em.emit(json!({"n": 1}));
        em.emit(json!({"n": 2}));
        em.flush();
        // trailing：flush 只发射最新载荷
        assert_eq!(rx.try_recv().unwrap()["payload"], json!({"n": 2}));
        assert!(rx.try_recv().is_err());
    }
}
