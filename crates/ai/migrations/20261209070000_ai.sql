-- AI chung (admin cấu hình) + đếm lượng dùng. Đặc tả: docs/09-core.md mục 8.

-- 1 dòng cho cả hệ thống. Key mã hoá AES-256-GCM (kernel::cipher), web chỉ thấy key_hint (4 ký tự cuối).
CREATE TABLE ai_settings (
    id            boolean PRIMARY KEY DEFAULT true CHECK (id),
    provider      text NOT NULL DEFAULT 'ollama' CHECK (provider IN ('ollama')),
    base_url      text NOT NULL DEFAULT 'https://ollama.com' CHECK (length(base_url) BETWEEN 1 AND 200),
    model         text NOT NULL DEFAULT 'glm-5.3-flash' CHECK (length(model) BETWEEN 1 AND 100),
    api_key_enc   text,
    key_hint      text CHECK (length(key_hint) <= 4),
    -- Prompt nền chung, đặt trước prompt của mọi agent.
    base_prompt   text NOT NULL DEFAULT '' CHECK (length(base_prompt) <= 10000),
    -- Công tắc tổng: tắt → không agent nào gọi LLM, việc chuyển cho người.
    enabled       boolean NOT NULL DEFAULT true,
    -- Hạn mức tổng số lượt gọi LLM / tháng (giờ VN) của cả hệ thống. NULL = không giới hạn.
    monthly_limit bigint CHECK (monthly_limit > 0),
    updated_by    uuid REFERENCES users (id),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    CHECK ((api_key_enc IS NULL) = (key_hint IS NULL))
);
INSERT INTO ai_settings DEFAULT VALUES;

-- Lượng dùng theo chuỗi × chi nhánh × agent × tháng (ngày 1 của tháng, giờ VN). Chỉ cộng dồn.
-- branch_id / agent_member_id NULL = không gắn chi nhánh / agent (vd Chạy thử của chủ chuỗi).
CREATE TABLE ai_usage (
    chain_id        uuid NOT NULL REFERENCES chains (id),
    branch_id       uuid,
    agent_member_id uuid,
    month           date NOT NULL CHECK (extract(day FROM month) = 1),
    replies         bigint NOT NULL DEFAULT 0,
    calls           bigint NOT NULL DEFAULT 0,
    tokens_in       bigint NOT NULL DEFAULT 0,
    tokens_out      bigint NOT NULL DEFAULT 0,
    UNIQUE NULLS NOT DISTINCT (chain_id, branch_id, agent_member_id, month),
    FOREIGN KEY (chain_id, branch_id) REFERENCES branches (chain_id, id),
    FOREIGN KEY (chain_id, agent_member_id) REFERENCES members (chain_id, id)
);
CREATE INDEX ai_usage_month_idx ON ai_usage (month);
