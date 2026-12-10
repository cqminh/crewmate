-- Hộp thư nội bộ: luồng giữa thành viên (người ↔ người, agent / hệ thống → người).
-- Chỉ người tham gia luồng thấy luồng (chủ doanh nghiệp cũng vậy). Admin hệ thống không có route đọc.

CREATE TABLE threads (
    id              uuid PRIMARY KEY,
    chain_id        uuid NOT NULL REFERENCES chains (id),
    -- message = tin nhắn; task = việc được giao; alert = cảnh báo của hệ thống.
    kind            text NOT NULL CHECK (kind IN ('message', 'task', 'alert')),
    subject         text NOT NULL CHECK (length(subject) BETWEEN 1 AND 200),
    priority        text NOT NULL DEFAULT 'normal' CHECK (priority IN ('normal', 'high', 'urgent')),
    status          text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'done')),
    -- Người phụ trách việc (task / alert).
    assignee_id     uuid,
    -- Thành viên tạo (người hoặc agent); null = hệ thống.
    created_by      uuid,
    -- Đối tượng gốc, vd ('agent_run', id lượt chạy). Sau: cuộc chat khách, đơn…
    ref_type        text CHECK (length(ref_type) <= 40),
    ref_id          text CHECK (length(ref_id) <= 100),
    done_by         uuid,
    done_at         timestamptz,
    created_at      timestamptz NOT NULL DEFAULT now(),
    last_message_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, id),
    FOREIGN KEY (chain_id, assignee_id) REFERENCES members (chain_id, id),
    FOREIGN KEY (chain_id, created_by) REFERENCES members (chain_id, id),
    FOREIGN KEY (chain_id, done_by) REFERENCES members (chain_id, id),
    CHECK ((ref_type IS NULL) = (ref_id IS NULL))
);

CREATE TABLE thread_participants (
    chain_id     uuid NOT NULL,
    thread_id    uuid NOT NULL,
    member_id    uuid NOT NULL,
    -- Đọc tới lúc nào (null = chưa mở lần nào).
    last_read_at timestamptz,
    added_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (thread_id, member_id),
    FOREIGN KEY (chain_id, thread_id) REFERENCES threads (chain_id, id) ON DELETE CASCADE,
    FOREIGN KEY (chain_id, member_id) REFERENCES members (chain_id, id)
);
CREATE INDEX thread_participants_by_member ON thread_participants (chain_id, member_id);

CREATE TABLE thread_messages (
    id         uuid PRIMARY KEY,
    chain_id   uuid NOT NULL,
    thread_id  uuid NOT NULL,
    -- null = hệ thống.
    author_id  uuid,
    -- text = nội dung; event = dòng trạng thái ("Lan đã đánh dấu xong").
    kind       text NOT NULL DEFAULT 'text' CHECK (kind IN ('text', 'event')),
    body       text NOT NULL CHECK (length(body) BETWEEN 1 AND 4000),
    created_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (chain_id, thread_id) REFERENCES threads (chain_id, id) ON DELETE CASCADE,
    FOREIGN KEY (chain_id, author_id) REFERENCES members (chain_id, id)
);
CREATE INDEX thread_messages_by_thread ON thread_messages (thread_id, created_at);
