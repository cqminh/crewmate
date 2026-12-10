//! Luồng SSE `GET /chains/{id}/events`: tín hiệu "có gì mới" cho đúng thành viên đang đăng nhập.
//!
//! - Chỉ gửi tín hiệu (tên + id đối tượng), không gửi nội dung → web đọc lại qua API (quyền kiểm ở đó).
//! - Mỗi luồng tự đóng sau [`MAX_STREAM`]; trình duyệt (`EventSource`) tự nối lại → đi qua kiểm
//!   phiên + thành viên lần nữa. Phiên bị thu hồi / bị gỡ khỏi doanh nghiệp thì không nối lại được.

use std::{convert::Infallible, time::Duration};

use axum::{
    extract::State,
    response::sse::{Event, KeepAlive, Sse},
};
use crewmate_kernel::{error::ErrorBody, ids::ChainId};
use crewmate_org::ChainCtx;
use futures_util::{Stream, StreamExt};
use tokio_stream::wrappers::BroadcastStream;

use crate::Threads;

/// Thời gian tối đa 1 luồng SSE trước khi đóng để trình duyệt nối lại.
const MAX_STREAM: Duration = Duration::from_secs(10 * 60);

/// Tín hiệu thời gian thực (SSE). Sự kiện `threads` (data = id luồng) khi Hộp thư nội bộ đổi.
#[utoipa::path(get, path = "/api/chains/{chain_id}/events", tag = "threads",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, description = "text/event-stream"), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn stream(
    State(t): State<Threads>,
    ctx: ChainCtx,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let (chain_id, me) = (ctx.chain_id, ctx.member_id);
    let notices = BroadcastStream::new(t.bus().subscribe()).filter_map(move |n| async move {
        // Người nghe chậm bị bỏ tín hiệu (Lagged) → gửi "resync" để web đọc lại toàn bộ.
        let Ok(n) = n else {
            return Some(Ok(Event::default().event("resync").data("")));
        };
        (n.chain_id == chain_id && n.members.contains(&me)).then(|| {
            Ok(Event::default()
                .event(n.topic)
                .data(n.id.map(|id| id.to_string()).unwrap_or_default()))
        })
    });
    let deadline = tokio::time::sleep(MAX_STREAM);
    Sse::new(notices.take_until(deadline))
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(25)))
}
