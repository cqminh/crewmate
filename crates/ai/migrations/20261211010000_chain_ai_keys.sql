-- Key AI riêng của doanh nghiệp (BYOK): chủ doanh nghiệp nhập key của nhà cung cấp AI của họ.
-- Có key đang bật → agent của doanh nghiệp chỉ gọi bằng key này (không trừ hạn mức hệ thống, vẫn đếm).
CREATE TABLE chain_ai_keys (
    chain_id      uuid PRIMARY KEY REFERENCES chains (id),
    kind          text NOT NULL CHECK (kind IN ('ollama', 'openai', 'anthropic', 'gemini', 'openai_compatible')),
    base_url      text NOT NULL CHECK (length(base_url) BETWEEN 1 AND 200),
    model         text NOT NULL CHECK (length(model) BETWEEN 1 AND 100),
    -- Mã hoá AES-256-GCM (kernel::cipher), web chỉ thấy key_hint (4 ký tự cuối).
    key_enc       text NOT NULL,
    key_hint      text NOT NULL CHECK (length(key_hint) <= 4),
    enabled       boolean NOT NULL DEFAULT true,
    last_used_at  timestamptz,
    last_error    text CHECK (length(last_error) <= 300),
    last_error_at timestamptz,
    updated_by    uuid REFERENCES users (id),
    updated_at    timestamptz NOT NULL DEFAULT now()
);

-- Lượt gọi bằng key riêng: vẫn đếm theo doanh nghiệp, không tính vào hạn mức tháng của hệ thống.
ALTER TABLE ai_usage ADD COLUMN byok boolean NOT NULL DEFAULT false;
ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_dims_key;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_dims_key
    UNIQUE NULLS NOT DISTINCT (chain_id, branch_id, agent_member_id, month, is_test, byok);
