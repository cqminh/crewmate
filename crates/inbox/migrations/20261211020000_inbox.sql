-- Hộp thư khách: tin nhắn + bình luận của khách từ các kênh (Zernio), trả lời tay / agent.
-- Đặc tả: CLAUDE.md mục "Hộp thư khách".

-- Người nhắn / bình luận trên 1 kênh (khách hàng chỉ lưu theo doanh nghiệp).
CREATE TABLE contacts (
    id               uuid PRIMARY KEY,
    chain_id         uuid NOT NULL REFERENCES chains (id),
    channel_id       uuid NOT NULL,
    -- Id người dùng trên nền tảng (theo trang).
    platform_user_id text NOT NULL CHECK (length(platform_user_id) BETWEEN 1 AND 200),
    name             text CHECK (length(name) <= 200),
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, id),
    UNIQUE (channel_id, platform_user_id),
    FOREIGN KEY (chain_id, channel_id) REFERENCES channels (chain_id, id)
);

-- 1 cuộc trò chuyện: tin nhắn riêng (dm) hoặc 1 bình luận gốc dưới bài + các trả lời (comment).
CREATE TABLE conversations (
    id                uuid PRIMARY KEY,
    chain_id          uuid NOT NULL REFERENCES chains (id),
    channel_id        uuid NOT NULL,
    contact_id        uuid NOT NULL,
    kind              text NOT NULL CHECK (kind IN ('dm', 'comment')),
    -- dm: id cuộc trò chuyện bên Zernio; comment: id bình luận gốc.
    external_id       text NOT NULL CHECK (length(external_id) BETWEEN 1 AND 300),
    -- comment: bài đăng chứa bình luận.
    post_id           text,
    post_text         text CHECK (length(post_text) <= 2000),
    post_url          text CHECK (length(post_url) <= 1000),
    status            text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'done')),
    unread            integer NOT NULL DEFAULT 0 CHECK (unread >= 0),
    preview           text CHECK (length(preview) <= 300),
    last_message_at   timestamptz NOT NULL DEFAULT now(),
    -- Tin cuối của khách: khung 24 giờ / 7 ngày của Messenger, Instagram.
    last_customer_at  timestamptz,
    -- Người trả lời tay / trang gõ trong Facebook → agent dừng ở cuộc này tới khi bật lại.
    bot_paused        boolean NOT NULL DEFAULT false,
    bot_paused_reason text CHECK (bot_paused_reason IN ('member_reply', 'page_reply', 'manual')),
    -- Agent chuyển người / lỗi → cần người xem.
    needs_human       boolean NOT NULL DEFAULT false,
    needs_human_reason text CHECK (length(needs_human_reason) <= 300),
    -- Gom tin: agent trả lời khi khách ngừng nhắn vài giây (tối đa 25 giây từ tin đầu của cụm).
    reply_due_at      timestamptz,
    reply_batch_start timestamptz,
    -- Đã nhắn riêng cho người bình luận (Meta: 1 lần / bình luận).
    private_replied_at timestamptz,
    created_at        timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, id),
    UNIQUE (channel_id, kind, external_id),
    FOREIGN KEY (chain_id, channel_id) REFERENCES channels (chain_id, id),
    FOREIGN KEY (chain_id, contact_id) REFERENCES contacts (chain_id, id)
);
CREATE INDEX conversations_list ON conversations (chain_id, last_message_at DESC, id DESC);
CREATE INDEX conversations_due ON conversations (reply_due_at) WHERE reply_due_at IS NOT NULL;

CREATE TABLE conversation_messages (
    id              uuid PRIMARY KEY,
    chain_id        uuid NOT NULL,
    conversation_id uuid NOT NULL,
    direction       text NOT NULL CHECK (direction IN ('in', 'out')),
    -- customer: khách; member: nhân viên gửi trong app; agent: agent soạn; page: trang gõ ngoài app.
    author          text NOT NULL CHECK (author IN ('customer', 'member', 'agent', 'page')),
    -- Nhân viên gửi / agent soạn / người duyệt nháp.
    member_id       uuid,
    approved_by     uuid,
    -- message: tin nhắn / bình luận; private_reply: nhắn riêng cho người bình luận.
    kind            text NOT NULL DEFAULT 'message' CHECK (kind IN ('message', 'private_reply')),
    text            text CHECK (length(text) <= 5000),
    -- [{type, url}] — link CDN của nền tảng (có thể hết hạn).
    attachments     jsonb NOT NULL DEFAULT '[]',
    -- Id tin / bình luận trên nền tảng: chống trùng webhook, nhận lại tin mình gửi.
    external_id     text,
    status          text NOT NULL CHECK (status IN ('received', 'draft', 'sending', 'sent', 'failed', 'discarded')),
    error           text CHECK (length(error) <= 500),
    -- Gửi ngoài 24 giờ bằng thẻ HUMAN_AGENT (Facebook).
    human_agent     boolean NOT NULL DEFAULT false,
    -- Lượt chạy agent soạn tin này.
    run_id          uuid,
    created_at      timestamptz NOT NULL DEFAULT now(),
    sent_at         timestamptz,
    UNIQUE (conversation_id, external_id),
    FOREIGN KEY (chain_id, conversation_id) REFERENCES conversations (chain_id, id),
    FOREIGN KEY (chain_id, member_id) REFERENCES members (chain_id, id),
    FOREIGN KEY (chain_id, approved_by) REFERENCES members (chain_id, id)
);
CREATE INDEX conversation_messages_by_conv ON conversation_messages (conversation_id, id);
CREATE INDEX conversation_messages_drafts ON conversation_messages (conversation_id) WHERE status = 'draft';
