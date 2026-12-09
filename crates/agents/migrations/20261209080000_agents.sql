-- Agent: phần riêng của thành viên kind=agent (tên, phạm vi chi nhánh, quyền menu, người phụ trách, trạng thái
-- nằm ở members / member_branches / member_permissions như nhân viên). Đặc tả: docs/09-core.md mục 9.

CREATE TABLE agents (
    member_id         uuid PRIMARY KEY,
    chain_id          uuid NOT NULL,
    -- Mẫu agent (trong code, do app khai báo), vd 'core.chat'.
    template_key      text NOT NULL CHECK (length(template_key) BETWEEN 1 AND 100),
    -- Nhân cách: {self_name, customer_term, voice, samples[]}.
    persona           jsonb NOT NULL DEFAULT '{}',
    autonomy          text NOT NULL CHECK (autonomy IN ('off', 'draft', 'auto')),
    -- Hạn mức lượt trả lời / ngày, / tháng (giờ VN). NULL = không giới hạn.
    daily_limit       integer CHECK (daily_limit > 0),
    monthly_limit     integer CHECK (monthly_limit > 0),
    -- Trần chủ chuỗi đặt: người phụ trách chỉnh tự chủ / hạn mức không vượt được. NULL = không trần.
    autonomy_cap      text NOT NULL DEFAULT 'auto' CHECK (autonomy_cap IN ('off', 'draft', 'auto')),
    daily_limit_cap   integer CHECK (daily_limit_cap > 0),
    monthly_limit_cap integer CHECK (monthly_limit_cap > 0),
    -- Giờ hoạt động: 7 ngày {closed, open, close} giờ VN. NULL = luôn hoạt động.
    schedule          jsonb,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, member_id),
    FOREIGN KEY (chain_id, member_id) REFERENCES members (chain_id, id)
);

-- Thư mục tri thức agent được đọc. Xoá thư mục → tự gỡ khỏi agent.
CREATE TABLE agent_knowledge (
    chain_id        uuid NOT NULL,
    agent_member_id uuid NOT NULL,
    folder_id       uuid NOT NULL,
    PRIMARY KEY (agent_member_id, folder_id),
    FOREIGN KEY (chain_id, agent_member_id) REFERENCES agents (chain_id, member_id) ON DELETE CASCADE,
    FOREIGN KEY (chain_id, folder_id) REFERENCES knowledge_folders (chain_id, id) ON DELETE CASCADE
);

-- Nguồn việc (vd 'page:<id>'): mỗi nguồn chỉ 1 agent phụ trách.
CREATE TABLE agent_sources (
    chain_id        uuid NOT NULL,
    source_key      text NOT NULL CHECK (length(source_key) BETWEEN 1 AND 200),
    agent_member_id uuid NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (chain_id, source_key),
    FOREIGN KEY (chain_id, agent_member_id) REFERENCES agents (chain_id, member_id) ON DELETE CASCADE
);
CREATE INDEX agent_sources_by_agent ON agent_sources (chain_id, agent_member_id);

-- Nhật ký mỗi lượt chạy (cả Chạy thử). Admin không xem được (chứa tin nhắn khách).
CREATE TABLE agent_runs (
    id              uuid PRIMARY KEY,
    chain_id        uuid NOT NULL,
    agent_member_id uuid NOT NULL,
    source_key      text,
    is_test         boolean NOT NULL,
    -- Chạy thử: thành viên bấm chạy.
    run_by          uuid,
    -- {history: [{role, content}], message}
    input           jsonb NOT NULL,
    -- Các bước: tri thức tìm được, lượt gọi LLM, công cụ + kết quả.
    steps           jsonb NOT NULL DEFAULT '[]',
    reply           text,
    model           text,
    tokens_in       bigint NOT NULL DEFAULT 0,
    tokens_out      bigint NOT NULL DEFAULT 0,
    elapsed_ms      integer NOT NULL DEFAULT 0,
    outcome         text NOT NULL CHECK (outcome IN ('sent', 'draft', 'handoff', 'skipped', 'failed')),
    -- Vì sao chuyển người / bỏ qua / lỗi.
    reason          text,
    created_at      timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (chain_id, agent_member_id) REFERENCES agents (chain_id, member_id),
    FOREIGN KEY (chain_id, run_by) REFERENCES members (chain_id, id)
);
CREATE INDEX agent_runs_by_agent ON agent_runs (chain_id, agent_member_id, id DESC);
-- Đếm hạn mức ngày / tháng (chỉ lượt thật có trả lời).
CREATE INDEX agent_runs_quota ON agent_runs (agent_member_id, created_at)
    WHERE NOT is_test AND outcome IN ('sent', 'draft');
