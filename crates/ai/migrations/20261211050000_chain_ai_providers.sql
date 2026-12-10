-- Key AI riêng của doanh nghiệp giống AI hệ thống: nhiều nhà cung cấp, mỗi nhà cung cấp nhiều key, có thứ tự
-- chính → dự phòng. Dùng chung `ai_providers` / `ai_provider_keys`: `chain_id` NULL = của hệ thống (admin),
-- có giá trị = của doanh nghiệp đó (thay bảng `chain_ai_keys` chỉ cho 1 key).

ALTER TABLE ai_providers ADD COLUMN chain_id uuid REFERENCES chains (id);
CREATE INDEX ai_providers_scope_idx ON ai_providers (chain_id, position);

-- Lượng dùng theo key của doanh nghiệp: báo cáo của admin chỉ xem dòng `chain_id IS NULL`.
ALTER TABLE ai_provider_usage ADD COLUMN chain_id uuid;

-- Chuyển key riêng đã nhập sang: 1 nhà cung cấp + 1 key (bật / tắt theo key cũ).
INSERT INTO ai_providers (chain_id, kind, name, base_url, model, enabled, position)
SELECT chain_id, kind,
       CASE kind
           WHEN 'openai' THEN 'OpenAI'
           WHEN 'anthropic' THEN 'Anthropic (Claude)'
           WHEN 'gemini' THEN 'Google Gemini'
           WHEN 'ollama' THEN 'Ollama'
           ELSE 'Tương thích OpenAI'
       END,
       base_url, model, enabled, 1
FROM chain_ai_keys;
INSERT INTO ai_provider_keys (provider_id, label, key_enc, key_hint, last_used_at, last_error, last_error_at, created_by)
SELECT p.id, 'Key 1', c.key_enc, c.key_hint, c.last_used_at, c.last_error, c.last_error_at, c.updated_by
FROM chain_ai_keys c JOIN ai_providers p ON p.chain_id = c.chain_id;

DROP TABLE chain_ai_keys;
