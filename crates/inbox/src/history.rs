//! Lấy tin nhắn / bình luận **có từ trước khi nối kênh** (webhook chỉ báo việc mới).
//!
//! - Mỗi kênh đang nối có 1 dòng `inbox_history_imports`; kênh mới nối / nối lại sau khi ngắt (`connected_at`
//!   đổi) → `pending`. Việc nền nhận từng kênh (1 kênh 1 lúc mỗi tiến trình, nghỉ giữa các lần gọi để không
//!   chạm giới hạn của Zernio; Zernio báo 429 → đợi rồi thử lại 1 lần).
//! - Tin nhắn: tối đa [`MAX_CONV_PAGES`] × 100 cuộc cập nhật trong [`LOOKBACK_DAYS`] ngày, mỗi cuộc 100 tin gần
//!   nhất. Bình luận: bài đăng trong [`LOOKBACK_DAYS`] ngày có bình luận, mỗi bài 100 bình luận (kèm trả lời).
//! - Ghi như dữ liệu cũ: **không** cho agent trả lời, **không** làm bot dừng (tin trang gõ trong quá khứ),
//!   **không** tăng "chưa đọc" (cuộc mới lấy số chưa đọc của Zernio). Cuộc mới chỉ để "Đang mở" khi còn tin
//!   chưa đọc hoặc tin cuối là của khách trong [`OPEN_WITHIN_DAYS`] ngày.
//! - Trùng với webhook: tin khớp theo id trên nền tảng (`id` ở đây = `platformMessageId` ở webhook); tin mình
//!   gửi qua API chưa gắn id thì khớp theo cùng chữ ±10 phút.

use std::time::Duration;

use chrono::Utc;
use crewmate_channels::{
    ChannelId,
    zernio::{ZernioError, text},
};
use crewmate_kernel::ids::ChainId;
use serde_json::{Value, json};
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    ConversationId, Inbox,
    ingest::{NewConv, attachments, clip, date, preview, upsert_contact, upsert_conversation},
};

pub(crate) const MAX_CONV_PAGES: usize = 3;
pub(crate) const MAX_POST_PAGES: usize = 2;
pub(crate) const LOOKBACK_DAYS: i64 = 180;
pub(crate) const OPEN_WITHIN_DAYS: i64 = 7;
/// Nghỉ giữa 2 lần gọi Zernio.
const PAUSE: Duration = Duration::from_millis(200);
/// Zernio báo 429 → đợi chừng này rồi thử lại 1 lần.
const BACKOFF: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Counts {
    conversations: i32,
    messages: i32,
}

/// Gọi Zernio có nghỉ + thử lại khi 429.
async fn zcall<F, Fut>(f: F) -> Result<Value, ZernioError>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<Value, ZernioError>>,
{
    tokio::time::sleep(PAUSE).await;
    match f().await {
        Err(e) if e.status() == Some(axum::http::StatusCode::TOO_MANY_REQUESTS) => {
            tokio::time::sleep(BACKOFF).await;
            f().await
        }
        r => r,
    }
}

/// Câu lỗi lưu lại cho người dùng xem.
fn failure(e: &ZernioError) -> String {
    if e.is_auth() {
        "Key Zernio bị từ chối. Kiểm tra lại trong Kênh kết nối.".into()
    } else if e.status() == Some(axum::http::StatusCode::TOO_MANY_REQUESTS) {
        "Zernio đang giới hạn số lần gọi. Bấm \"Lấy lại\" sau ít phút.".into()
    } else {
        "Chưa lấy được dữ liệu cũ từ Zernio. Bấm \"Lấy lại\" sau ít phút.".into()
    }
}

fn items(v: &Value, key: &str) -> Vec<Value> {
    v[key]
        .as_array()
        .or_else(|| v["data"].as_array())
        .cloned()
        .unwrap_or_default()
}

fn next_cursor(v: &Value) -> Option<String> {
    let p = &v["pagination"];
    if p["hasMore"] == false {
        return None;
    }
    text(&p["nextCursor"]).or_else(|| text(&p["cursor"]))
}

struct HistMsg {
    outgoing: bool,
    text: Option<String>,
    attachments: Value,
    external_id: String,
    at: chrono::DateTime<Utc>,
}

/// Ghi 1 tin cũ (không đụng chưa đọc / bot / agent). Trả `true` nếu ghi mới.
async fn insert_old(
    conn: &mut PgConnection,
    chain_id: ChainId,
    conv: ConversationId,
    m: &HistMsg,
) -> sqlx::Result<bool> {
    let (direction, author, status) = if m.outgoing {
        ("out", "page", "sent")
    } else {
        ("in", "customer", "received")
    };
    Ok(sqlx::query(
        "INSERT INTO conversation_messages
             (id, chain_id, conversation_id, direction, author, text, attachments, external_id, status, created_at, sent_at)
         SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, CASE WHEN $4 = 'out' THEN $10 END
         WHERE NOT ($4 = 'out' AND EXISTS (
             SELECT 1 FROM conversation_messages x
             WHERE x.conversation_id = $3 AND x.direction = 'out' AND x.external_id IS NULL
               AND x.text IS NOT DISTINCT FROM $6
               AND x.created_at BETWEEN $10 - interval '10 minutes' AND $10 + interval '10 minutes'))
         ON CONFLICT (conversation_id, external_id) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(chain_id)
    .bind(conv)
    .bind(direction)
    .bind(author)
    .bind(&m.text)
    .bind(Json(&m.attachments))
    .bind(&m.external_id)
    .bind(status)
    .bind(m.at)
    .execute(conn)
    .await?
    .rows_affected()
        > 0)
}

/// (chữ, đính kèm, lúc, chiều) của tin cuối.
type LastMsg = (Option<String>, Json<Value>, chrono::DateTime<Utc>, String);

/// Tính lại tin cuối / tin cuối của khách / xem trước từ các tin đã có. Cuộc vừa tạo: đặt chưa đọc + trạng thái.
async fn summarize(
    conn: &mut PgConnection,
    chain_id: ChainId,
    conv: ConversationId,
    new_unread: Option<i32>,
) -> sqlx::Result<()> {
    let last: Option<LastMsg> = sqlx::query_as(
        "SELECT text, attachments, created_at, direction FROM conversation_messages
         WHERE chain_id = $1 AND conversation_id = $2 AND status IN ('received', 'sending', 'sent')
         ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(chain_id)
    .bind(conv)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((t, att, at, dir)) = last else {
        return Ok(());
    };
    let open = new_unread.map(|u| {
        u > 0 || (dir == "in" && at > Utc::now() - chrono::Duration::days(OPEN_WITHIN_DAYS))
    });
    sqlx::query(
        "UPDATE conversations SET
             last_message_at = $3,
             preview = $4,
             last_customer_at = (SELECT max(created_at) FROM conversation_messages
                                 WHERE conversation_id = $2 AND direction = 'in'),
             unread = coalesce($5, unread),
             status = CASE WHEN $6 IS NULL THEN status WHEN $6 THEN 'open' ELSE 'done' END
         WHERE chain_id = $1 AND id = $2",
    )
    .bind(chain_id)
    .bind(conv)
    .bind(at)
    .bind(preview(t.as_deref(), &att.0))
    .bind(new_unread)
    .bind(open)
    .execute(conn)
    .await?;
    Ok(())
}

/// Cuộc đã có chưa (để biết cuộc vừa tạo bởi lần lấy này).
async fn exists(
    conn: &mut PgConnection,
    channel_id: Uuid,
    kind: &str,
    external_id: &str,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM conversations WHERE channel_id = $1 AND kind = $2 AND external_id = $3)",
    )
    .bind(channel_id)
    .bind(kind)
    .bind(external_id)
    .fetch_one(conn)
    .await
}

fn dm_message(m: &Value) -> Option<HistMsg> {
    let external_id = text(&m["id"])
        .or_else(|| text(&m["platformMessageId"]))
        .filter(|t| t.len() <= 300)?;
    let at = date(&m["createdAt"])
        .or_else(|| date(&m["sentAt"]))?
        .min(Utc::now());
    let body = clip(text(&m["message"]).or_else(|| text(&m["text"])), 5000);
    let att = attachments(&m["attachments"]);
    if body.is_none() && att.as_array().is_none_or(Vec::is_empty) {
        return None;
    }
    Some(HistMsg {
        outgoing: m["direction"] == "outgoing" || m["isFromAccount"] == true,
        text: body,
        attachments: att,
        external_id,
        at,
    })
}

fn comment_message(c: &Value) -> Option<HistMsg> {
    let external_id = text(&c["id"]).filter(|t| t.len() <= 300)?;
    let at = date(&c["createdTime"])
        .or_else(|| date(&c["createdAt"]))?
        .min(Utc::now());
    let body = clip(text(&c["message"]).or_else(|| text(&c["text"])), 5000);
    body.as_ref()?;
    Some(HistMsg {
        outgoing: c["from"]["isOwner"] == true,
        text: body,
        attachments: json!([]),
        external_id,
        at,
    })
}

impl Inbox {
    /// Tạo việc lấy lịch sử cho kênh mới nối / nối lại, rồi nhận 1 việc (kể cả việc "đang chạy" bị bỏ dở quá
    /// 30 phút do server dừng giữa chừng).
    pub(crate) async fn claim_history(&self) -> sqlx::Result<Option<(ChainId, Uuid)>> {
        sqlx::query(
            "INSERT INTO inbox_history_imports (channel_id, chain_id, status, connected_at)
             SELECT id, chain_id, 'pending', connected_at FROM channels WHERE status = 'connected'
             ON CONFLICT (channel_id) DO UPDATE SET status = 'pending', connected_at = EXCLUDED.connected_at,
                 conversations = 0, messages = 0, error = NULL, started_at = NULL, finished_at = NULL,
                 created_at = now()
             WHERE inbox_history_imports.connected_at <> EXCLUDED.connected_at
               AND inbox_history_imports.status <> 'running'",
        )
        .execute(self.db())
        .await?;
        sqlx::query_as(
            "UPDATE inbox_history_imports SET status = 'running', started_at = now(), error = NULL
             WHERE channel_id = (
                 SELECT h.channel_id FROM inbox_history_imports h
                 JOIN channels c ON c.chain_id = h.chain_id AND c.id = h.channel_id AND c.status = 'connected'
                 WHERE h.status = 'pending' OR (h.status = 'running' AND h.started_at < now() - interval '30 minutes')
                 ORDER BY h.created_at LIMIT 1 FOR UPDATE OF h SKIP LOCKED)
             RETURNING chain_id, channel_id",
        )
        .fetch_optional(self.db())
        .await
    }

    /// Chạy 1 việc lấy lịch sử, ghi kết quả.
    pub(crate) async fn run_history(&self, chain_id: ChainId, channel_id: Uuid) {
        let result = self.import(chain_id, channel_id).await;
        let (status, error) = match &result {
            Ok(()) => ("done", None),
            Err(msg) => ("failed", Some(msg.chars().take(500).collect::<String>())),
        };
        if let Err(e) = sqlx::query(
            "UPDATE inbox_history_imports SET status = $2, error = $3, finished_at = now() WHERE channel_id = $1",
        )
        .bind(channel_id)
        .bind(status)
        .bind(error)
        .execute(self.db())
        .await
        {
            tracing::warn!(error = ?e, "ghi kết quả lấy tin cũ lỗi");
        }
        self.announce(chain_id, None).await;
    }

    async fn progress(&self, channel_id: Uuid, c: &Counts) {
        let _ = sqlx::query(
            "UPDATE inbox_history_imports SET conversations = $2, messages = $3 WHERE channel_id = $1",
        )
        .bind(channel_id)
        .bind(c.conversations)
        .bind(c.messages)
        .execute(self.db())
        .await;
    }

    async fn import(&self, chain_id: ChainId, channel_id: Uuid) -> Result<(), String> {
        let db_err = |e: sqlx::Error| {
            tracing::warn!(error = ?e, "lưu tin cũ lỗi");
            "Lỗi lưu dữ liệu. Bấm \"Lấy lại\" sau ít phút.".to_owned()
        };
        let Some(h) = self
            .channels()
            .handle(chain_id, ChannelId(channel_id))
            .await
            .map_err(|e| {
                tracing::warn!(error = ?e, "đọc kênh để lấy tin cũ lỗi");
                "Không đọc được key Zernio của kênh.".to_owned()
            })?
        else {
            return Ok(());
        };
        let api = self.channels().api(&h.key);
        let cutoff = Utc::now() - chrono::Duration::days(LOOKBACK_DAYS);
        let mut counts = Counts::default();

        // Tin nhắn riêng.
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_CONV_PAGES {
            let page = zcall(|| api.inbox_conversations(&h.account_id, cursor.as_deref()))
                .await
                .map_err(|e| {
                    tracing::warn!(error = %e, "lấy danh sách cuộc trò chuyện cũ lỗi");
                    failure(&e)
                })?;
            for c in items(&page, "conversations") {
                if text(&c["accountId"]).is_some_and(|a| a != h.account_id)
                    || date(&c["updatedTime"])
                        .or_else(|| date(&c["updatedAt"]))
                        .is_some_and(|u| u < cutoff)
                {
                    continue;
                }
                let Some(ext) = text(&c["id"]).filter(|t| t.len() <= 300) else {
                    continue;
                };
                let msgs = match zcall(|| api.conversation_messages(&ext, &h.account_id)).await {
                    Ok(v) => v,
                    Err(e) if e.is_auth() => return Err(failure(&e)),
                    Err(e) => {
                        tracing::warn!(error = %e, "lấy tin cũ của 1 cuộc lỗi, bỏ qua");
                        continue;
                    }
                };
                let n = self
                    .save_dm(chain_id, channel_id, &c, &ext, &msgs)
                    .await
                    .map_err(db_err)?;
                if let Some(n) = n {
                    counts.conversations += 1;
                    counts.messages += n;
                }
            }
            self.progress(channel_id, &counts).await;
            self.announce(chain_id, None).await;
            cursor = next_cursor(&page);
            if cursor.is_none() {
                break;
            }
        }

        // Bình luận.
        let since = cutoff.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_POST_PAGES {
            let page = match zcall(|| api.commented_posts(&h.account_id, &since, cursor.as_deref()))
                .await
            {
                Ok(p) => p,
                // Nền tảng không có bình luận qua Zernio: tin nhắn đã lấy xong thì coi như xong.
                Err(e) if !e.is_auth() && e.status().is_some_and(|s| s.is_client_error()) => break,
                Err(e) => {
                    tracing::warn!(error = %e, "lấy bài có bình luận cũ lỗi");
                    return Err(failure(&e));
                }
            };
            for post in items(&page, "posts") {
                if post["isAd"] == true {
                    continue;
                }
                let Some(post_id) = text(&post["id"]).filter(|t| t.len() <= 300) else {
                    continue;
                };
                let comments = match zcall(|| api.post_comments(&post_id, &h.account_id)).await {
                    Ok(v) => v,
                    Err(e) if e.is_auth() => return Err(failure(&e)),
                    Err(e) => {
                        tracing::warn!(error = %e, "lấy bình luận cũ của 1 bài lỗi, bỏ qua");
                        continue;
                    }
                };
                let (convs, n) = self
                    .save_comments(chain_id, channel_id, &post, &post_id, &comments)
                    .await
                    .map_err(db_err)?;
                counts.conversations += convs;
                counts.messages += n;
            }
            self.progress(channel_id, &counts).await;
            self.announce(chain_id, None).await;
            cursor = next_cursor(&page);
            if cursor.is_none() {
                break;
            }
        }
        Ok(())
    }

    /// Ghi 1 cuộc tin nhắn cũ. `None` = không có tin nào dùng được.
    async fn save_dm(
        &self,
        chain_id: ChainId,
        channel_id: Uuid,
        c: &Value,
        ext: &str,
        msgs: &Value,
    ) -> sqlx::Result<Option<i32>> {
        let raw = items(msgs, "messages");
        let list: Vec<HistMsg> = raw.iter().filter_map(dm_message).collect();
        if list.is_empty() {
            return Ok(None);
        }
        let incoming = raw.iter().find(|m| m["direction"] == "incoming");
        // Không biết id khách (Zernio không trả) → khách theo cuộc trò chuyện.
        let user = text(&c["participantId"])
            .or_else(|| incoming.and_then(|m| text(&m["senderId"])))
            .unwrap_or_else(|| format!("conv:{ext}"));
        let name =
            text(&c["participantName"]).or_else(|| incoming.and_then(|m| text(&m["senderName"])));
        let mut tx = self.db().begin().await?;
        let is_new = !exists(&mut tx, channel_id, "dm", ext).await?;
        let contact = upsert_contact(&mut tx, chain_id, channel_id, &user, name.as_deref()).await?;
        let conv = upsert_conversation(
            &mut tx,
            chain_id,
            NewConv {
                channel_id,
                contact_id: contact,
                kind: "dm",
                external_id: ext,
                post_id: None,
                post_text: None,
                post_url: None,
            },
        )
        .await?;
        let mut n = 0;
        for m in &list {
            if insert_old(&mut tx, chain_id, conv, m).await? {
                n += 1;
            }
        }
        let unread = is_new.then(|| c["unreadCount"].as_i64().unwrap_or(0).clamp(0, 99) as i32);
        summarize(&mut tx, chain_id, conv, unread).await?;
        tx.commit().await?;
        Ok(Some(n))
    }

    /// Ghi bình luận cũ của 1 bài: mỗi bình luận gốc của khách = 1 cuộc, trả lời nằm chung cuộc.
    /// Trả (số cuộc, số tin mới).
    async fn save_comments(
        &self,
        chain_id: ChainId,
        channel_id: Uuid,
        post: &Value,
        post_id: &str,
        resp: &Value,
    ) -> sqlx::Result<(i32, i32)> {
        let post_text = clip(text(&post["content"]), 2000);
        let post_url =
            text(&post["permalink"]).filter(|u| u.starts_with("https://") && u.len() <= 1000);
        let (mut convs, mut n) = (0, 0);
        for c in items(resp, "comments") {
            // Bình luận gốc của chính trang (vd bài ghim) không phải cuộc với khách.
            if c["from"]["isOwner"] == true {
                continue;
            }
            let Some(root) = comment_message(&c) else {
                continue;
            };
            let Some(user) = text(&c["from"]["id"]) else {
                continue;
            };
            let name = text(&c["from"]["name"]).or_else(|| text(&c["from"]["username"]));
            let mut tx = self.db().begin().await?;
            let is_new = !exists(&mut tx, channel_id, "comment", &root.external_id).await?;
            let contact =
                upsert_contact(&mut tx, chain_id, channel_id, &user, name.as_deref()).await?;
            let conv = upsert_conversation(
                &mut tx,
                chain_id,
                NewConv {
                    channel_id,
                    contact_id: contact,
                    kind: "comment",
                    external_id: &root.external_id,
                    post_id: Some(post_id),
                    post_text: post_text.clone(),
                    post_url: post_url.clone(),
                },
            )
            .await?;
            let replies = c["replies"].as_array().cloned().unwrap_or_default();
            for m in std::iter::once(root).chain(replies.iter().filter_map(comment_message)) {
                if insert_old(&mut tx, chain_id, conv, &m).await? {
                    n += 1;
                }
            }
            summarize(&mut tx, chain_id, conv, is_new.then_some(0)).await?;
            tx.commit().await?;
            convs += 1;
        }
        Ok((convs, n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_old_messages_and_comments() {
        let m = dm_message(
            &json!({ "id": "mid.1", "message": "Còn hoa không?", "direction": "incoming",
                                    "createdAt": "2026-11-01T02:00:00Z" }),
        )
        .unwrap();
        assert!(!m.outgoing);
        assert_eq!(m.external_id, "mid.1");
        assert!(
            dm_message(&json!({ "id": "mid.2", "direction": "outgoing", "createdAt": "2026-11-01T02:00:00Z" }))
                .is_none(),
            "tin rỗng bỏ qua"
        );
        assert!(
            dm_message(&json!({ "id": "mid.3", "message": "x" })).is_none(),
            "không có giờ bỏ qua"
        );
        let c = comment_message(
            &json!({ "id": "c1", "message": "Giá sao shop", "createdTime": "2026-11-01T02:00:00Z",
                                         "from": { "id": "u1", "isOwner": true } }),
        )
        .unwrap();
        assert!(c.outgoing);
        assert_eq!(
            next_cursor(&json!({ "pagination": { "hasMore": true, "nextCursor": "n2" } }))
                .as_deref(),
            Some("n2")
        );
        assert_eq!(
            next_cursor(&json!({ "pagination": { "hasMore": false, "nextCursor": "n2" } })),
            None
        );
        assert_eq!(
            next_cursor(&json!({ "pagination": { "hasMore": true, "cursor": "c2" } })).as_deref(),
            Some("c2")
        );
    }
}
