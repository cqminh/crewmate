-- Kênh kết nối (mạng xã hội qua Zernio). Đặc tả: CLAUDE.md mục "Kênh kết nối".

-- Key Zernio của doanh nghiệp: chủ doanh nghiệp thêm bao nhiêu cũng được (mỗi tài khoản Zernio miễn phí
-- 2 kết nối). Kết nối mới tự chọn key còn chỗ. Key + secret webhook mã hoá (kernel::cipher), không trả về web.
CREATE TABLE zernio_keys (
    id                 uuid PRIMARY KEY,
    chain_id           uuid NOT NULL REFERENCES chains (id),
    name               text NOT NULL CHECK (length(name) BETWEEN 1 AND 60),
    key_enc            text NOT NULL,
    -- sha256 của key: chặn thêm trùng 1 key trong cùng doanh nghiệp.
    fingerprint        bytea NOT NULL,
    key_hint           text NOT NULL,
    -- Profile Zernio của doanh nghiệp trong workspace của key (tạo lúc kết nối lần đầu).
    profile_id         text,
    webhook_id         text,
    webhook_url        text,
    webhook_secret_enc text NOT NULL,
    -- Lỗi đăng ký nhận tin (null = đang nhận tin bình thường hoặc chưa thử).
    webhook_error      text,
    -- invalid: Zernio từ chối key (bị xoá / đổi bên Zernio) → không dùng để kết nối mới.
    status             text NOT NULL DEFAULT 'ok' CHECK (status IN ('ok', 'invalid')),
    -- Lần cuối Zernio báo hết kết nối miễn phí (402): ưu tiên key khác.
    full_at            timestamptz,
    created_by         uuid NOT NULL,
    created_at         timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, id),
    UNIQUE (chain_id, fingerprint),
    FOREIGN KEY (chain_id, created_by) REFERENCES members (chain_id, id)
);

-- 1 tài khoản mạng xã hội đã nối (Facebook Page, tài khoản Instagram…). Ngắt kết nối = status
-- 'disconnected' (giữ dòng: hội thoại / bình luận cũ vẫn trỏ vào); nối lại cùng trang → dùng lại dòng.
CREATE TABLE channels (
    id            uuid PRIMARY KEY,
    chain_id      uuid NOT NULL REFERENCES chains (id),
    -- Xoá key → kênh của key đó đã ngắt bên Zernio, giữ dòng với key_id null.
    key_id        uuid,
    platform      text NOT NULL,
    -- Id tài khoản bên Zernio.
    account_id    text NOT NULL,
    -- Id trên nền tảng (vd id Page Facebook) nếu Zernio trả: chặn 1 trang nối vào 2 doanh nghiệp.
    platform_ref  text,
    name          text NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    username      text,
    avatar_url    text,
    status        text NOT NULL DEFAULT 'connected' CHECK (status IN ('connected', 'error', 'disconnected')),
    status_detail text,
    connected_by  uuid NOT NULL,
    connected_at  timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, id),
    FOREIGN KEY (chain_id, key_id) REFERENCES zernio_keys (chain_id, id) ON DELETE SET NULL (key_id),
    FOREIGN KEY (chain_id, connected_by) REFERENCES members (chain_id, id),
    CHECK (status = 'disconnected' OR key_id IS NOT NULL)
);
CREATE INDEX channels_by_chain ON channels (chain_id, platform) WHERE status <> 'disconnected';
-- Tài khoản Zernio đang dùng thuộc đúng 1 kênh (webhook định tuyến theo key + account).
CREATE UNIQUE INDEX channels_live_account ON channels (key_id, account_id) WHERE status <> 'disconnected';
-- 1 trang chỉ thuộc 1 doanh nghiệp (nếu không, tin của khách về 2 nơi).
CREATE UNIQUE INDEX channels_live_ref ON channels (platform, platform_ref)
    WHERE status <> 'disconnected' AND platform_ref IS NOT NULL;

-- Phiên kết nối đang chờ người dùng cấp quyền bên mạng xã hội (dùng 1 lần, hết hạn 30 phút).
CREATE TABLE channel_connects (
    token_hash bytea PRIMARY KEY,
    chain_id   uuid NOT NULL,
    key_id     uuid NOT NULL,
    member_id  uuid NOT NULL,
    user_id    uuid NOT NULL REFERENCES users (id),
    platform   text NOT NULL,
    expires_at timestamptz NOT NULL,
    FOREIGN KEY (chain_id, key_id) REFERENCES zernio_keys (chain_id, id) ON DELETE CASCADE,
    FOREIGN KEY (chain_id, member_id) REFERENCES members (chain_id, id)
);
CREATE INDEX channel_connects_expiry ON channel_connects (expires_at);

-- Sự kiện Zernio gửi về (đã kiểm chữ ký). Lưu trước, xử lý sau; trùng id → bỏ qua.
-- Hộp thư khách đọc các sự kiện 'pending' (tin nhắn, bình luận) khi có.
CREATE TABLE channel_events (
    id          uuid PRIMARY KEY,
    chain_id    uuid NOT NULL REFERENCES chains (id),
    key_id      uuid NOT NULL,
    event_id    text NOT NULL,
    event_type  text NOT NULL,
    account_id  text,
    payload     jsonb NOT NULL,
    state       text NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'done', 'skipped', 'failed')),
    error       text,
    received_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (key_id, event_id),
    FOREIGN KEY (chain_id, key_id) REFERENCES zernio_keys (chain_id, id) ON DELETE CASCADE
);
CREATE INDEX channel_events_pending ON channel_events (received_at) WHERE state = 'pending';
