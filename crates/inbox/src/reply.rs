//! Gửi tin ra kênh (qua Zernio) + agent trả lời khách.

use chrono::{DateTime, Duration, Utc};
use crewmate_agents::run::{Outcome, TestRunInput, Turn, TurnRole};
use crewmate_kernel::{
    ApiResult,
    ids::{ChainId, MemberId},
};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{ConversationId, ConversationMessageId, Inbox, handlers::ReplyWindow, source_key};

/// Khách ngừng nhắn bấy nhiêu giây thì agent trả lời.
const QUIET_SECS: i64 = 4;
/// Gom tối đa bấy nhiêu giây từ tin đầu của cụm.
const MAX_BATCH_SECS: i64 = 25;
/// Số tin gần nhất đưa cho agent làm ngữ cảnh.
const HISTORY: i64 = 30;

/// Khung nhắn của Messenger / Instagram tính từ tin cuối của khách. Nền tảng khác / bình luận: luôn mở.
pub(crate) fn window(
    platform: &str,
    kind: &str,
    last_customer_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> ReplyWindow {
    if kind != "dm" || !matches!(platform, "facebook" | "instagram") {
        return ReplyWindow::Open;
    }
    match last_customer_at.map(|t| now - t) {
        Some(gap) if gap <= Duration::hours(24) => ReplyWindow::Open,
        Some(gap) if gap <= Duration::days(7) => ReplyWindow::HumanOnly,
        _ => ReplyWindow::Closed,
    }
}

/// Khách vừa nhắn: hẹn agent trả lời (nếu kênh có agent phụ trách và cuộc không bị dừng agent).
pub(crate) async fn schedule(
    conn: &mut PgConnection,
    chain_id: ChainId,
    conv: ConversationId,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE conversations c SET
             reply_batch_start = coalesce(c.reply_batch_start, now()),
             reply_due_at = least(now() + make_interval(secs => $3),
                                  coalesce(c.reply_batch_start, now()) + make_interval(secs => $4))
         WHERE c.chain_id = $1 AND c.id = $2 AND c.kind = 'dm' AND NOT c.bot_paused
           AND EXISTS (SELECT 1 FROM agent_sources s
                       WHERE s.chain_id = c.chain_id AND s.source_key = 'channel:' || c.channel_id::text)",
    )
    .bind(chain_id)
    .bind(conv)
    .bind(QUIET_SECS as f64)
    .bind(MAX_BATCH_SECS as f64)
    .execute(conn)
    .await?;
    Ok(())
}

/// Ghi 1 tin gửi đi (trạng thái `sending` / `draft`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn insert_out(
    conn: &mut PgConnection,
    chain_id: ChainId,
    conv: ConversationId,
    id: ConversationMessageId,
    author: &str,
    member: MemberId,
    kind: &str,
    text: &str,
    status: &str,
    human_agent: bool,
    run_id: Option<Uuid>,
) -> sqlx::Result<bool> {
    let inserted = sqlx::query(
        "INSERT INTO conversation_messages
             (id, chain_id, conversation_id, direction, author, member_id, kind, text, status, human_agent, run_id)
         VALUES ($1, $2, $3, 'out', $4, $5, $6, $7, $8, $9, $10)
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(id)
    .bind(chain_id)
    .bind(conv)
    .bind(author)
    .bind(member)
    .bind(kind)
    .bind(text)
    .bind(status)
    .bind(human_agent)
    .bind(run_id)
    .execute(&mut *conn)
    .await?
    .rows_affected()
        > 0;
    if inserted && status != "draft" {
        sqlx::query(
            "UPDATE conversations SET last_message_at = now(), preview = $3 WHERE chain_id = $1 AND id = $2",
        )
        .bind(chain_id)
        .bind(conv)
        .bind(text.chars().take(200).collect::<String>())
        .execute(conn)
        .await?;
    }
    Ok(inserted)
}

#[derive(sqlx::FromRow)]
struct Outgoing {
    text: Option<String>,
    msg_kind: String,
    human_agent: bool,
    conv_kind: String,
    external_id: String,
    post_id: Option<String>,
    channel_id: Uuid,
}

/// Gửi 1 tin đang `sending` ra kênh, cập nhật `sent` / `failed`. Lỗi gửi không phải lỗi API: ghi vào tin.
pub(crate) async fn deliver(
    inbox: &Inbox,
    chain_id: ChainId,
    msg: ConversationMessageId,
) -> ApiResult<()> {
    let row: Option<Outgoing> = sqlx::query_as(
        "SELECT m.text, m.kind AS msg_kind, m.human_agent, c.kind AS conv_kind, c.external_id, c.post_id, c.channel_id
         FROM conversation_messages m JOIN conversations c ON c.chain_id = m.chain_id AND c.id = m.conversation_id
         WHERE m.chain_id = $1 AND m.id = $2 AND m.status = 'sending'",
    )
    .bind(chain_id)
    .bind(msg)
    .fetch_optional(inbox.db())
    .await?;
    let Some(o) = row else {
        return Ok(());
    };
    let text = o.text.clone().unwrap_or_default();
    let result: Result<Option<String>, String> = match inbox
        .channels()
        .handle(chain_id, crewmate_channels::ChannelId(o.channel_id))
        .await?
    {
        None => Err("Kênh đã ngắt kết nối.".into()),
        Some(h) => {
            let api = inbox.channels().api(&h.key);
            let idem = msg.to_string();
            let r = match (o.conv_kind.as_str(), o.msg_kind.as_str()) {
                ("dm", _) => {
                    api.send_message(&o.external_id, &h.account_id, &text, o.human_agent, &idem)
                        .await
                }
                (_, "private_reply") => match &o.post_id {
                    Some(post) => {
                        api.private_reply(post, &o.external_id, &h.account_id, &text)
                            .await
                    }
                    None => Ok(None),
                },
                _ => match &o.post_id {
                    Some(post) => {
                        api.reply_comment(post, &o.external_id, &h.account_id, &text, &idem)
                            .await
                    }
                    None => Ok(None),
                },
            };
            r.map_err(|e| {
                tracing::warn!(error = %e, "gửi tin ra kênh lỗi");
                e.to_string()
            })
        }
    };
    match result {
        Ok(ext) => {
            sqlx::query(
                "UPDATE conversation_messages m SET status = 'sent', sent_at = now(), error = NULL,
                     external_id = CASE WHEN $3::text IS NOT NULL AND NOT EXISTS (
                         SELECT 1 FROM conversation_messages x WHERE x.conversation_id = m.conversation_id AND x.external_id = $3)
                         THEN $3 ELSE m.external_id END
                 WHERE m.chain_id = $1 AND m.id = $2",
            )
            .bind(chain_id)
            .bind(msg)
            .bind(ext)
            .execute(inbox.db())
            .await?;
        }
        Err(e) => {
            sqlx::query(
                "UPDATE conversation_messages SET status = 'failed', error = $3 WHERE chain_id = $1 AND id = $2",
            )
            .bind(chain_id)
            .bind(msg)
            .bind(e.chars().take(500).collect::<String>())
            .execute(inbox.db())
            .await?;
        }
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct ConvRow {
    channel_id: Uuid,
    kind: String,
    bot_paused: bool,
    last_customer_at: Option<DateTime<Utc>>,
    platform: String,
}

async fn conv_row(
    inbox: &Inbox,
    chain_id: ChainId,
    conv: ConversationId,
) -> ApiResult<Option<ConvRow>> {
    Ok(sqlx::query_as(
        "SELECT c.channel_id, c.kind, c.bot_paused, c.last_customer_at, ch.platform
         FROM conversations c JOIN channels ch ON ch.chain_id = c.chain_id AND ch.id = c.channel_id
         WHERE c.chain_id = $1 AND c.id = $2",
    )
    .bind(chain_id)
    .bind(conv)
    .fetch_optional(inbox.db())
    .await?)
}

/// Agent phụ trách kênh trả lời các tin khách chưa được trả lời.
pub(crate) async fn run_agent(
    inbox: &Inbox,
    chain_id: ChainId,
    conv: ConversationId,
) -> ApiResult<()> {
    let Some(c) = conv_row(inbox, chain_id, conv).await? else {
        return Ok(());
    };
    if c.kind != "dm" || c.bot_paused {
        return Ok(());
    }
    let source = source_key(c.channel_id);
    let agent: Option<MemberId> = {
        let mut conn = inbox.db().acquire().await?;
        crewmate_agents::sources::holder(&mut conn, chain_id, &source).await?
    };
    let Some(agent) = agent else {
        return Ok(());
    };
    let mut rows: Vec<(String, Option<String>, bool)> = sqlx::query_as(
        "SELECT direction, text, attachments <> '[]'::jsonb FROM conversation_messages
         WHERE chain_id = $1 AND conversation_id = $2 AND status IN ('received', 'sending', 'sent')
         ORDER BY created_at DESC, id DESC LIMIT $3",
    )
    .bind(chain_id)
    .bind(conv)
    .bind(HISTORY)
    .fetch_all(inbox.db())
    .await?;
    rows.reverse();
    let content = |text: &Option<String>, has_att: bool| match text {
        Some(t) if !t.trim().is_empty() => t.clone(),
        _ if has_att => "[Khách gửi tệp đính kèm]".into(),
        _ => String::new(),
    };
    let split = rows
        .iter()
        .rposition(|(d, _, _)| d == "out")
        .map_or(0, |i| i + 1);
    let pending: Vec<String> = rows[split..]
        .iter()
        .map(|(_, t, a)| content(t, *a))
        .filter(|t| !t.is_empty())
        .collect();
    if pending.is_empty() {
        return Ok(());
    }
    let history: Vec<Turn> = rows[..split]
        .iter()
        .filter_map(|(d, t, a)| {
            let text = content(t, *a);
            (!text.is_empty()).then(|| Turn {
                role: if d == "in" {
                    TurnRole::Customer
                } else {
                    TurnRole::Agent
                },
                content: text,
            })
        })
        .collect();
    let run = crewmate_agents::run::run_live(
        inbox.agents(),
        inbox.ai(),
        chain_id,
        agent,
        &source,
        TestRunInput {
            history,
            message: pending.join("\n"),
        },
    )
    .await?;

    // Trong lúc agent soạn, người có thể đã trả lời tay → không gửi, để nháp.
    let now_paused = conv_row(inbox, chain_id, conv)
        .await?
        .is_none_or(|c| c.bot_paused);
    let open = window(&c.platform, &c.kind, c.last_customer_at, Utc::now()) == ReplyWindow::Open;
    let mut send: Option<ConversationMessageId> = None;
    let mut tx = inbox.db().begin().await?;
    match (run.outcome, run.reply.as_deref()) {
        (Outcome::Sent | Outcome::Draft, Some(reply)) => {
            let auto = run.outcome == Outcome::Sent && open && !now_paused;
            let id = ConversationMessageId::new();
            insert_out(
                &mut tx,
                chain_id,
                conv,
                id,
                "agent",
                agent,
                "message",
                reply,
                if auto { "sending" } else { "draft" },
                false,
                Some(run.id.0),
            )
            .await?;
            if auto {
                send = Some(id);
            }
        }
        (Outcome::Handoff | Outcome::Failed, _) => {
            sqlx::query(
                "UPDATE conversations SET needs_human = true, needs_human_reason = $3 WHERE chain_id = $1 AND id = $2",
            )
            .bind(chain_id)
            .bind(conv)
            .bind(
                run.reason
                    .as_deref()
                    .unwrap_or("Agent chuyển cho người.")
                    .chars()
                    .take(300)
                    .collect::<String>(),
            )
            .execute(&mut *tx)
            .await?;
        }
        _ => {}
    }
    tx.commit().await?;
    if let Some(id) = send {
        deliver(inbox, chain_id, id).await?;
    }
    inbox.announce(chain_id, Some(conv)).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messenger_window() {
        let now = Utc::now();
        let ago = |h: i64| Some(now - Duration::hours(h));
        assert_eq!(window("facebook", "dm", ago(2), now), ReplyWindow::Open);
        assert_eq!(
            window("facebook", "dm", ago(30), now),
            ReplyWindow::HumanOnly
        );
        assert_eq!(
            window("instagram", "dm", ago(24 * 8), now),
            ReplyWindow::Closed
        );
        assert_eq!(window("facebook", "dm", None, now), ReplyWindow::Closed);
        assert_eq!(
            window("facebook", "comment", ago(24 * 30), now),
            ReplyWindow::Open
        );
        assert_eq!(window("tiktok", "dm", ago(24 * 30), now), ReplyWindow::Open);
    }
}
