-- Tài khoản & đăng nhập. Đặc tả: docs/09-core.md mục 3.

-- Người. Email luôn lưu chữ thường.
CREATE TABLE users (
    id                uuid PRIMARY KEY,
    email             text NOT NULL UNIQUE CHECK (email = lower(email) AND length(email) <= 254),
    name              text NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    system_role       text NOT NULL DEFAULT 'user' CHECK (system_role IN ('user', 'admin')),
    status            text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'locked')),
    email_verified_at timestamptz,
    last_login_at     timestamptz,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now()
);

-- Mỗi cách đăng nhập 1 dòng: "password" hôm nay; "google", "oidc:<tên>"… sau.
-- password: subject = id của user, password_hash = chuỗi PHC của argon2id (có tham số, đổi tham số sau được).
CREATE TABLE user_identities (
    id                uuid PRIMARY KEY,
    user_id           uuid NOT NULL REFERENCES users (id),
    provider          text NOT NULL,
    subject           text NOT NULL,
    password_hash     text,
    email_at_provider text,
    created_at        timestamptz NOT NULL DEFAULT now(),
    last_used_at      timestamptz,
    UNIQUE (provider, subject),
    CHECK (provider <> 'password' OR password_hash IS NOT NULL)
);
CREATE INDEX user_identities_user_idx ON user_identities (user_id);

-- Phiên web. Chỉ lưu sha256 của token; token thật chỉ nằm trong cookie của trình duyệt.
CREATE TABLE sessions (
    id           uuid PRIMARY KEY,
    token_hash   bytea NOT NULL UNIQUE,
    user_id      uuid NOT NULL REFERENCES users (id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    last_seen_at timestamptz NOT NULL DEFAULT now(),
    expires_at   timestamptz NOT NULL,
    -- Lần gần nhất người dùng nhập lại mật khẩu (việc nhạy cảm cần xác nhận lại sau 15 phút).
    reauth_at    timestamptz NOT NULL DEFAULT now(),
    user_agent   text,
    ip           text
);
CREATE INDEX sessions_user_idx ON sessions (user_id);
CREATE INDEX sessions_expiry_idx ON sessions (expires_at);

-- Mã 6 số gửi qua email. Chỉ lưu băm (sha256 của id + mã).
CREATE TABLE email_codes (
    id         uuid PRIMARY KEY,
    email      text NOT NULL,
    purpose    text NOT NULL CHECK (purpose IN ('verify', 'reset')),
    code_hash  bytea NOT NULL,
    attempts   integer NOT NULL DEFAULT 0,
    expires_at timestamptz NOT NULL,
    sent_at    timestamptz NOT NULL DEFAULT now(),
    used_at    timestamptz
);
CREATE INDEX email_codes_lookup_idx ON email_codes (email, purpose, sent_at DESC);
