-- Lấy tin nhắn / bình luận có từ trước khi nối kênh (đọc từ Zernio), mỗi kênh 1 dòng.
-- Đặc tả: CLAUDE.md mục "Hộp thư khách".
CREATE TABLE inbox_history_imports (
    channel_id    uuid PRIMARY KEY,
    chain_id      uuid NOT NULL,
    -- pending: chờ chạy; running: đang chạy; done / failed: xong / lỗi (bấm "Lấy lại" → pending).
    status        text NOT NULL CHECK (status IN ('pending', 'running', 'done', 'failed')),
    -- `channels.connected_at` lúc lấy: nối lại sau khi ngắt (giá trị đổi) → lấy lại phần bị lỡ.
    connected_at  timestamptz NOT NULL,
    conversations integer NOT NULL DEFAULT 0,
    messages      integer NOT NULL DEFAULT 0,
    error         text CHECK (length(error) <= 500),
    started_at    timestamptz,
    finished_at   timestamptz,
    created_at    timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (chain_id, channel_id) REFERENCES channels (chain_id, id)
);
CREATE INDEX inbox_history_imports_pending ON inbox_history_imports (created_at) WHERE status IN ('pending', 'running');
