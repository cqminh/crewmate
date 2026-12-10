//! Xử lý sự kiện Zernio đã lưu (`channel_events` 'pending') → khách, cuộc trò chuyện, tin.
//!
//! Payload Zernio chỉ được tài liệu mô tả một phần → đọc mềm (`serde_json::Value`); thiếu trường thì bỏ qua
//! sự kiện (`skipped` + lý do) chứ không làm hỏng cả lô. Định tuyến theo (key, tài khoản Zernio) → kênh đang nối
//! của đúng doanh nghiệp nhận webhook.

use chrono::{DateTime, Utc};
use crewmate_channels::zernio::text;
use crewmate_kernel::ids::ChainId;
use serde_json::{Value, json};
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::{ContactId, ConversationId};

/// Kết quả xử lý 1 sự kiện.
pub(crate) enum Handled {
    /// Đã ghi; báo web cuộc trò chuyện đổi. `customer_dm`: tin mới của khách (agent có thể trả lời).
    Done {
        conversation: Option<ConversationId>,
        customer_dm: bool,
    },
    Skipped(String),
}

/// Lỗi xử lý = lỗi DB (sự kiện để `failed`, xem lại sau).
fn skip(why: impl Into<String>) -> sqlx::Result<Handled> {
    Ok(Handled::Skipped(why.into()))
}

pub(crate) fn date(v: &Value) -> Option<DateTime<Utc>> {
    v.as_str()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc))
}

pub(crate) fn clip(s: Option<String>, n: usize) -> Option<String> {
    s.map(|s| s.chars().take(n).collect::<String>())
        .filter(|s| !s.trim().is_empty())
}

/// Đính kèm: chỉ giữ loại + link https (link CDN Meta hết hạn sau ít lâu).
pub(crate) fn attachments(v: &Value) -> Value {
    let list: Vec<Value> = v
        .as_array()
        .map(|a| {
            a.iter()
                .take(10)
                .filter_map(|x| {
                    let url =
                        text(&x["url"]).filter(|u| u.starts_with("https://") && u.len() <= 2000);
                    let kind = text(&x["type"]).unwrap_or_else(|| "file".into());
                    url.map(
                        |u| json!({ "type": kind.chars().take(20).collect::<String>(), "url": u }),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    Value::Array(list)
}

pub(crate) fn preview(text: Option<&str>, att: &Value) -> String {
    match text.filter(|t| !t.trim().is_empty()) {
        Some(t) => t.chars().take(200).collect(),
        None if att.as_array().is_some_and(|a| !a.is_empty()) => "[Tệp đính kèm]".into(),
        None => String::new(),
    }
}

struct ChannelRow {
    id: Uuid,
}

async fn channel_for(
    conn: &mut PgConnection,
    chain_id: ChainId,
    key_id: Uuid,
    account_id: Option<&str>,
) -> sqlx::Result<Option<ChannelRow>> {
    let Some(account) = account_id else {
        return Ok(None);
    };
    let id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM channels WHERE chain_id = $1 AND key_id = $2 AND account_id = $3 AND status <> 'disconnected'",
    )
    .bind(chain_id)
    .bind(key_id)
    .bind(account)
    .fetch_optional(conn)
    .await?;
    Ok(id.map(|id| ChannelRow { id }))
}

pub(crate) async fn upsert_contact(
    conn: &mut PgConnection,
    chain_id: ChainId,
    channel_id: Uuid,
    user_id: &str,
    name: Option<&str>,
) -> sqlx::Result<ContactId> {
    sqlx::query_scalar(
        "INSERT INTO contacts (id, chain_id, channel_id, platform_user_id, name) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (channel_id, platform_user_id) DO UPDATE SET
             name = coalesce(EXCLUDED.name, contacts.name),
             updated_at = CASE WHEN EXCLUDED.name IS DISTINCT FROM contacts.name AND EXCLUDED.name IS NOT NULL
                               THEN now() ELSE contacts.updated_at END
         RETURNING id",
    )
    .bind(ContactId::new())
    .bind(chain_id)
    .bind(channel_id)
    .bind(user_id.chars().take(200).collect::<String>())
    .bind(name.map(|n| n.chars().take(200).collect::<String>()))
    .fetch_one(conn)
    .await
}

pub(crate) struct NewConv<'a> {
    pub(crate) channel_id: Uuid,
    pub(crate) contact_id: ContactId,
    pub(crate) kind: &'a str,
    pub(crate) external_id: &'a str,
    pub(crate) post_id: Option<&'a str>,
    pub(crate) post_text: Option<String>,
    pub(crate) post_url: Option<String>,
}

pub(crate) async fn upsert_conversation(
    conn: &mut PgConnection,
    chain_id: ChainId,
    c: NewConv<'_>,
) -> sqlx::Result<ConversationId> {
    sqlx::query_scalar(
        "INSERT INTO conversations (id, chain_id, channel_id, contact_id, kind, external_id, post_id, post_text, post_url)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (channel_id, kind, external_id) DO UPDATE SET
             post_text = coalesce(conversations.post_text, EXCLUDED.post_text),
             post_url = coalesce(conversations.post_url, EXCLUDED.post_url)
         RETURNING id",
    )
    .bind(ConversationId::new())
    .bind(chain_id)
    .bind(c.channel_id)
    .bind(c.contact_id)
    .bind(c.kind)
    .bind(c.external_id)
    .bind(c.post_id)
    .bind(c.post_text)
    .bind(c.post_url)
    .fetch_one(conn)
    .await
}

struct NewMsg<'a> {
    direction: &'a str,
    author: &'a str,
    text: Option<String>,
    attachments: Value,
    external_id: &'a str,
    status: &'a str,
    at: DateTime<Utc>,
}

/// Ghi tin (trùng id trên nền tảng → bỏ qua). Trả `true` nếu ghi mới.
async fn insert_message(
    conn: &mut PgConnection,
    chain_id: ChainId,
    conv: ConversationId,
    m: NewMsg<'_>,
) -> sqlx::Result<bool> {
    let inserted = sqlx::query(
        "INSERT INTO conversation_messages
             (id, chain_id, conversation_id, direction, author, text, attachments, external_id, status, created_at, sent_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, CASE WHEN $4 = 'out' THEN $10 END)
         ON CONFLICT (conversation_id, external_id) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(chain_id)
    .bind(conv)
    .bind(m.direction)
    .bind(m.author)
    .bind(&m.text)
    .bind(Json(&m.attachments))
    .bind(m.external_id)
    .bind(m.status)
    .bind(m.at)
    .execute(&mut *conn)
    .await?
    .rows_affected()
        > 0;
    if inserted {
        let pv = preview(m.text.as_deref(), &m.attachments);
        let customer = m.direction == "in";
        sqlx::query(
            "UPDATE conversations SET
                 last_message_at = greatest(last_message_at, $3),
                 preview = $4,
                 last_customer_at = CASE WHEN $5 THEN greatest(coalesce(last_customer_at, $3), $3) ELSE last_customer_at END,
                 unread = CASE WHEN $5 THEN unread + 1 ELSE unread END,
                 status = CASE WHEN $5 THEN 'open' ELSE status END
             WHERE chain_id = $1 AND id = $2",
        )
        .bind(chain_id)
        .bind(conv)
        .bind(m.at)
        .bind(pv)
        .bind(customer)
        .execute(conn)
        .await?;
    }
    Ok(inserted)
}

/// Xử lý 1 sự kiện trong transaction của bên gọi.
pub(crate) async fn handle(
    conn: &mut PgConnection,
    chain_id: ChainId,
    key_id: Uuid,
    event_type: &str,
    account_id: Option<&str>,
    p: &Value,
) -> sqlx::Result<Handled> {
    match event_type {
        "message.received" | "message.sent" => {}
        "comment.received" => return comment(conn, chain_id, key_id, account_id, p).await,
        "reaction.received" => return skip("chưa hiện cảm xúc"),
        other => return skip(format!("bỏ qua sự kiện {other}")),
    }
    let incoming = event_type == "message.received";
    let Some(ch) = channel_for(conn, chain_id, key_id, account_id).await? else {
        return skip("tài khoản không thuộc kênh đang nối của doanh nghiệp");
    };
    let m = &p["message"];
    let conv_v = &p["conversation"];
    let Some(thread) = text(&m["conversationId"])
        .or_else(|| text(&conv_v["id"]))
        .or_else(|| text(&conv_v["_id"]))
        .filter(|t| t.len() <= 300)
    else {
        return skip("tin không có id cuộc trò chuyện");
    };
    let Some(ext) = text(&m["platformMessageId"])
        .or_else(|| text(&m["id"]))
        .filter(|t| t.len() <= 300)
    else {
        return skip("tin không có id");
    };
    let body = clip(text(&m["text"]).or_else(|| text(&m["message"])), 5000);
    let at = date(&m["sentAt"])
        .or_else(|| date(&m["createdAt"]))
        .or_else(|| date(&p["timestamp"]))
        .unwrap_or_else(Utc::now)
        .min(Utc::now());
    let att = attachments(&m["attachments"]);

    if incoming {
        let sender = &m["sender"];
        let Some(user) = text(&sender["id"]).or_else(|| text(&conv_v["participantId"])) else {
            return skip("tin không có người gửi");
        };
        let name = text(&sender["name"])
            .or_else(|| text(&sender["username"]))
            .or_else(|| text(&conv_v["participantName"]));
        let contact = upsert_contact(conn, chain_id, ch.id, &user, name.as_deref()).await?;
        let conv = upsert_conversation(
            conn,
            chain_id,
            NewConv {
                channel_id: ch.id,
                contact_id: contact,
                kind: "dm",
                external_id: &thread,
                post_id: None,
                post_text: None,
                post_url: None,
            },
        )
        .await?;
        let inserted = insert_message(
            conn,
            chain_id,
            conv,
            NewMsg {
                direction: "in",
                author: "customer",
                text: body,
                attachments: att,
                external_id: &ext,
                status: "received",
                at,
            },
        )
        .await?;
        return Ok(Handled::Done {
            conversation: Some(conv),
            customer_dm: inserted,
        });
    }

    // Tin trang gửi đi. Cuộc trò chuyện phải có sẵn, hoặc biết khách (participantId).
    let existing: Option<ConversationId> = sqlx::query_scalar(
        "SELECT id FROM conversations WHERE chain_id = $1 AND channel_id = $2 AND kind = 'dm' AND external_id = $3",
    )
    .bind(chain_id)
    .bind(ch.id)
    .bind(&thread)
    .fetch_optional(&mut *conn)
    .await?;
    let conv = match existing {
        Some(c) => c,
        None => {
            let Some(user) = text(&conv_v["participantId"]) else {
                return skip("không biết khách của tin gửi đi");
            };
            let name = text(&conv_v["participantName"]);
            let contact = upsert_contact(conn, chain_id, ch.id, &user, name.as_deref()).await?;
            upsert_conversation(
                conn,
                chain_id,
                NewConv {
                    channel_id: ch.id,
                    contact_id: contact,
                    kind: "dm",
                    external_id: &thread,
                    post_id: None,
                    post_text: None,
                    post_url: None,
                },
            )
            .await?
        }
    };
    let via = text(&m["sentVia"]);
    let zernio_id = text(&m["id"]);
    // Tin mình gửi qua API: đã ghi lúc gửi → khớp theo id (nền tảng / Zernio) hoặc cùng chữ trong 10 phút.
    let ours: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM conversation_messages
         WHERE chain_id = $1 AND conversation_id = $2 AND direction = 'out' AND status IN ('sending', 'sent')
           AND (external_id = $3 OR external_id = $4
                OR ($5 AND text IS NOT DISTINCT FROM $6 AND created_at > now() - interval '10 minutes'))
         ORDER BY (external_id IS NULL) DESC, id DESC LIMIT 1",
    )
    .bind(chain_id)
    .bind(conv)
    .bind(&ext)
    .bind(&zernio_id)
    .bind(via.as_deref() == Some("api"))
    .bind(&body)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(id) = ours {
        sqlx::query(
            "UPDATE conversation_messages m SET external_id = $2
             WHERE m.id = $1 AND m.external_id IS NULL
               AND NOT EXISTS (SELECT 1 FROM conversation_messages x WHERE x.conversation_id = m.conversation_id AND x.external_id = $2)",
        )
        .bind(id)
        .bind(&ext)
        .execute(&mut *conn)
        .await?;
        return Ok(Handled::Done {
            conversation: Some(conv),
            customer_dm: false,
        });
    }
    let inserted = insert_message(
        conn,
        chain_id,
        conv,
        NewMsg {
            direction: "out",
            author: "page",
            text: body.clone(),
            attachments: att,
            external_id: &ext,
            status: "sent",
            at,
        },
    )
    .await?;
    // Trang gõ tay ngoài app (không qua API) → agent dừng ở cuộc này, tránh trả lời chồng.
    if inserted && via.as_deref() != Some("api") && body.is_some() {
        sqlx::query(
            "UPDATE conversations SET bot_paused = true, bot_paused_reason = 'page_reply', reply_due_at = NULL,
                 reply_batch_start = NULL
             WHERE chain_id = $1 AND id = $2 AND NOT bot_paused",
        )
        .bind(chain_id)
        .bind(conv)
        .execute(&mut *conn)
        .await?;
    }
    Ok(Handled::Done {
        conversation: Some(conv),
        customer_dm: false,
    })
}

async fn comment(
    conn: &mut PgConnection,
    chain_id: ChainId,
    key_id: Uuid,
    account_id: Option<&str>,
    p: &Value,
) -> sqlx::Result<Handled> {
    let Some(ch) = channel_for(conn, chain_id, key_id, account_id).await? else {
        return skip("tài khoản không thuộc kênh đang nối của doanh nghiệp");
    };
    let c = &p["comment"];
    let post = &p["post"];
    let Some(comment_id) = text(&c["id"]).filter(|t| t.len() <= 300) else {
        return skip("bình luận không có id");
    };
    let post_id = text(&c["platformPostId"])
        .or_else(|| text(&post["platformPostId"]))
        .or_else(|| text(&c["postId"]))
        .filter(|t| t.len() <= 300);
    let parent = text(&c["parentCommentId"]);
    let author = &c["author"];
    let body = clip(text(&c["text"]).or_else(|| text(&c["message"])), 5000);
    let at = date(&c["createdAt"])
        .or_else(|| date(&p["timestamp"]))
        .unwrap_or_else(Utc::now)
        .min(Utc::now());

    // Bình luận trả lời 1 bình luận đã có → cùng cuộc với bình luận đó.
    let parent_conv: Option<ConversationId> = match &parent {
        Some(pid) => {
            sqlx::query_scalar(
                "SELECT c.id FROM conversations c
                 WHERE c.chain_id = $1 AND c.channel_id = $2 AND c.kind = 'comment'
                   AND (c.external_id = $3 OR EXISTS (
                       SELECT 1 FROM conversation_messages m WHERE m.conversation_id = c.id AND m.external_id = $3))
                 LIMIT 1",
            )
            .bind(chain_id)
            .bind(ch.id)
            .bind(pid)
            .fetch_optional(&mut *conn)
            .await?
        }
        None => None,
    };

    if author["isOwnAccount"] == true {
        let Some(conv) = parent_conv else {
            return skip("bình luận của trang, không thuộc cuộc nào");
        };
        // Trả lời mình gửi qua API: gắn id; trả lời gõ trên Facebook: ghi là của trang.
        let claimed = sqlx::query(
            "UPDATE conversation_messages SET external_id = $3
             WHERE id = (
                 SELECT id FROM conversation_messages
                 WHERE chain_id = $1 AND conversation_id = $2 AND direction = 'out' AND external_id IS NULL
                   AND kind = 'message' AND status IN ('sending', 'sent') AND text IS NOT DISTINCT FROM $4
                   AND created_at > now() - interval '10 minutes'
                 ORDER BY id LIMIT 1)
               AND NOT EXISTS (SELECT 1 FROM conversation_messages WHERE conversation_id = $2 AND external_id = $3)",
        )
        .bind(chain_id)
        .bind(conv)
        .bind(&comment_id)
        .bind(&body)
        .execute(&mut *conn)
        .await?
        .rows_affected()
            > 0;
        if !claimed {
            insert_message(
                conn,
                chain_id,
                conv,
                NewMsg {
                    direction: "out",
                    author: "page",
                    text: body,
                    attachments: json!([]),
                    external_id: &comment_id,
                    status: "sent",
                    at,
                },
            )
            .await?;
        }
        return Ok(Handled::Done {
            conversation: Some(conv),
            customer_dm: false,
        });
    }

    let Some(user) = text(&author["id"]) else {
        return skip("bình luận không có người viết");
    };
    let name = text(&author["name"]).or_else(|| text(&author["username"]));
    let contact = upsert_contact(conn, chain_id, ch.id, &user, name.as_deref()).await?;
    let conv = match parent_conv {
        Some(c) => c,
        None => {
            let Some(post_id) = post_id.as_deref() else {
                return skip("bình luận không kèm bài");
            };
            upsert_conversation(
                conn,
                chain_id,
                NewConv {
                    channel_id: ch.id,
                    contact_id: contact,
                    kind: "comment",
                    external_id: &comment_id,
                    post_id: Some(post_id),
                    post_text: clip(text(&post["content"]).or_else(|| text(&post["text"])), 2000),
                    post_url: text(&post["permalink"])
                        .filter(|u| u.starts_with("https://") && u.len() <= 1000),
                },
            )
            .await?
        }
    };
    insert_message(
        conn,
        chain_id,
        conv,
        NewMsg {
            direction: "in",
            author: "customer",
            text: body,
            attachments: json!([]),
            external_id: &comment_id,
            status: "received",
            at,
        },
    )
    .await?;
    Ok(Handled::Done {
        conversation: Some(conv),
        customer_dm: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachments_keep_https_only() {
        let a = attachments(&json!([
            { "type": "image", "url": "https://cdn/x.jpg" },
            { "type": "image", "url": "http://cdn/y.jpg" },
            { "type": "file" }
        ]));
        assert_eq!(a, json!([{ "type": "image", "url": "https://cdn/x.jpg" }]));
        assert_eq!(preview(None, &a), "[Tệp đính kèm]");
    }
}
