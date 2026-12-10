-- Đăng bài lên các kênh đã nối (qua Zernio): đăng ngay hoặc hẹn giờ. Đặc tả: CLAUDE.md mục "Đăng bài".

CREATE TABLE posts (
    id            uuid PRIMARY KEY,
    chain_id      uuid NOT NULL REFERENCES chains (id),
    content       text NOT NULL CHECK (length(content) <= 10000),
    -- [{type: image|video, url}] — link https (ảnh tải lên kho của Zernio hoặc link dán vào).
    media         jsonb NOT NULL DEFAULT '[]',
    -- NULL = đăng ngay.
    scheduled_for timestamptz,
    status        text NOT NULL CHECK (status IN ('publishing', 'scheduled', 'published', 'partial', 'failed', 'cancelled')),
    created_by    uuid NOT NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, id),
    FOREIGN KEY (chain_id, created_by) REFERENCES members (chain_id, id)
);
CREATE INDEX posts_list ON posts (chain_id, created_at DESC, id DESC);

-- Bài trên từng kênh (mỗi key Zernio 1 bài bên Zernio, nhiều kênh cùng key chung 1 bài).
CREATE TABLE post_targets (
    post_id        uuid NOT NULL,
    chain_id       uuid NOT NULL,
    channel_id     uuid NOT NULL,
    zernio_post_id text,
    status         text NOT NULL CHECK (status IN ('publishing', 'scheduled', 'published', 'failed', 'cancelled')),
    url            text CHECK (length(url) <= 1000),
    error          text CHECK (length(error) <= 500),
    updated_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (post_id, channel_id),
    FOREIGN KEY (chain_id, post_id) REFERENCES posts (chain_id, id) ON DELETE CASCADE,
    FOREIGN KEY (chain_id, channel_id) REFERENCES channels (chain_id, id)
);
