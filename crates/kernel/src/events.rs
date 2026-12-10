//! Bus sự kiện thời gian thực trong 1 tiến trình: crate nào có thay đổi thì `publish`, luồng SSE
//! của từng người `subscribe` rồi lọc theo chuỗi + người nhận. Chỉ là tín hiệu "có gì mới" (không
//! mang nội dung) — web nhận rồi tự gọi API đọc lại, nên quyền vẫn kiểm ở API.
//! Chạy nhiều bản server thì đổi sang Postgres LISTEN/NOTIFY sau lớp này.

use std::sync::Arc;

use tokio::sync::broadcast;
use uuid::Uuid;

use crate::ids::{ChainId, MemberId};

/// 1 tín hiệu thay đổi.
#[derive(Debug, Clone)]
pub struct Notice {
    pub chain_id: ChainId,
    /// Thành viên được báo. Rỗng = không ai (bỏ qua).
    pub members: Vec<MemberId>,
    /// Loại thay đổi, vd `threads` (Hộp thư nội bộ). Web dùng làm tên sự kiện SSE.
    pub topic: &'static str,
    /// Đối tượng đổi (vd id luồng), web dùng để làm mới đúng chỗ.
    pub id: Option<Uuid>,
}

#[derive(Clone)]
pub struct Bus(broadcast::Sender<Arc<Notice>>);

impl Bus {
    pub fn new() -> Self {
        // Người nghe chậm quá 1.024 tín hiệu → bỏ bớt tín hiệu cũ (web vẫn tự làm mới định kỳ).
        Self(broadcast::channel(1024).0)
    }

    /// Gửi tín hiệu. Không ai nghe cũng không sao.
    pub fn publish(&self, notice: Notice) {
        if !notice.members.is_empty() {
            let _ = self.0.send(Arc::new(notice));
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Notice>> {
        self.0.subscribe()
    }
}

impl Default for Bus {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn subscribers_receive_notices() {
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let member = MemberId::new();
        bus.publish(Notice {
            chain_id: ChainId::new(),
            members: vec![],
            topic: "threads",
            id: None,
        });
        bus.publish(Notice {
            chain_id: ChainId::new(),
            members: vec![member],
            topic: "threads",
            id: None,
        });
        let got = rx.recv().await.unwrap();
        assert_eq!(got.members, vec![member]);
    }
}
