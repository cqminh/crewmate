-- Nhiều nhà cung cấp AI, mỗi nhà cung cấp nhiều key (thay cho 1 provider + 1 key trong ai_settings).
-- Thứ tự dùng: nhà cung cấp theo `position` (nhỏ trước = chính, sau = dự phòng); trong 1 nhà cung cấp, key xoay vòng
-- (key lâu chưa dùng nhất trước). Gọi lỗi (mạng / 5xx / 429 / sai key) → thử key / nhà cung cấp kế tiếp.

CREATE TABLE ai_providers (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    kind       text NOT NULL CHECK (kind IN ('ollama', 'openai', 'anthropic', 'gemini', 'openai_compatible')),
    name       text NOT NULL CHECK (length(name) BETWEEN 1 AND 60),
    base_url   text NOT NULL CHECK (length(base_url) BETWEEN 1 AND 200),
    model      text NOT NULL CHECK (length(model) BETWEEN 1 AND 100),
    enabled    boolean NOT NULL DEFAULT true,
    position   integer NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- Key mã hoá AES-256-GCM (kernel::cipher, cùng mục đích AAD với key cũ để key đã lưu vẫn đọc được).
CREATE TABLE ai_provider_keys (
    id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    provider_id   uuid NOT NULL REFERENCES ai_providers (id) ON DELETE CASCADE,
    label         text NOT NULL CHECK (length(label) BETWEEN 1 AND 60),
    key_enc       text NOT NULL,
    key_hint      text NOT NULL CHECK (length(key_hint) <= 4),
    enabled       boolean NOT NULL DEFAULT true,
    last_used_at  timestamptz,
    last_error    text CHECK (length(last_error) <= 300),
    last_error_at timestamptz,
    created_by    uuid REFERENCES users (id),
    created_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ai_provider_keys_provider_idx ON ai_provider_keys (provider_id);

-- Lượng dùng theo nhà cung cấp × key × tháng (giờ VN), tính cả lượt lỗi. Không khoá ngoại: xoá nhà cung cấp / key
-- vẫn giữ số liệu; tên lưu kèm để báo cáo đọc được.
CREATE TABLE ai_provider_usage (
    provider_id    uuid NOT NULL,
    key_id         uuid,
    month          date NOT NULL CHECK (extract(day FROM month) = 1),
    provider_label text NOT NULL,
    key_label      text,
    calls          bigint NOT NULL DEFAULT 0,
    errors         bigint NOT NULL DEFAULT 0,
    tokens_in      bigint NOT NULL DEFAULT 0,
    tokens_out     bigint NOT NULL DEFAULT 0,
    UNIQUE NULLS NOT DISTINCT (provider_id, key_id, month)
);

-- Chuyển cấu hình cũ sang.
INSERT INTO ai_providers (kind, name, base_url, model, position)
SELECT 'ollama', 'Ollama', base_url, model, 1 FROM ai_settings;
INSERT INTO ai_provider_keys (provider_id, label, key_enc, key_hint)
SELECT p.id, 'Key 1', s.api_key_enc, s.key_hint
FROM ai_settings s CROSS JOIN ai_providers p
WHERE s.api_key_enc IS NOT NULL;

ALTER TABLE ai_settings
    DROP COLUMN provider,
    DROP COLUMN base_url,
    DROP COLUMN model,
    DROP COLUMN api_key_enc,
    DROP COLUMN key_hint;
