-- Chuỗi, chi nhánh, thành viên, quyền, vai mẫu. Đặc tả: docs/09-core.md mục 4–5.
-- Bảng con nối bảng cha bằng khoá ngoại kép (chain_id, x_id): DB không cho nối dữ liệu của 2 chuỗi khác nhau.

CREATE TABLE chains (
    id                uuid PRIMARY KEY,
    name              text NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    phone             text CHECK (length(phone) <= 20),
    niche_key         text NOT NULL,
    status            text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'locked')),
    created_by        uuid NOT NULL REFERENCES users (id),
    -- Web gửi kèm khi tạo chuỗi: bấm 2 lần / mạng gửi lại → vẫn 1 chuỗi.
    create_request_id uuid NOT NULL,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    UNIQUE (created_by, create_request_id)
);

CREATE TABLE branches (
    id            uuid PRIMARY KEY,
    chain_id      uuid NOT NULL REFERENCES chains (id),
    name          text NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    address       text NOT NULL DEFAULT '' CHECK (length(address) <= 300),
    phone         text CHECK (length(phone) <= 20),
    -- 7 phần tử, thứ Hai → Chủ nhật: {closed, open "HH:MM", close "HH:MM"}. Giờ Việt Nam.
    opening_hours jsonb NOT NULL,
    -- Không xoá chi nhánh (đơn, lịch hẹn cũ vẫn trỏ vào), chỉ đóng.
    status        text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'closed')),
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, id)
);

CREATE TABLE members (
    id            uuid PRIMARY KEY,
    chain_id      uuid NOT NULL REFERENCES chains (id),
    kind          text NOT NULL CHECK (kind IN ('human', 'agent', 'integration')),
    user_id       uuid REFERENCES users (id),
    display_name  text NOT NULL CHECK (length(display_name) BETWEEN 1 AND 100),
    is_owner      boolean NOT NULL DEFAULT false,
    -- true = mọi chi nhánh, kể cả chi nhánh mở sau này.
    all_branches  boolean NOT NULL DEFAULT false,
    supervisor_id uuid,
    status        text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'paused', 'removed')),
    created_by    uuid REFERENCES users (id),
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, id),
    FOREIGN KEY (chain_id, supervisor_id) REFERENCES members (chain_id, id),
    CHECK ((kind = 'human') = (user_id IS NOT NULL)),
    CHECK (NOT is_owner OR (kind = 'human' AND all_branches AND status = 'active'))
);
-- Đúng 1 chủ mỗi chuỗi; 1 người tối đa 1 dòng thành viên mỗi chuỗi (gỡ rồi mời lại → dùng lại dòng cũ).
CREATE UNIQUE INDEX members_one_owner ON members (chain_id) WHERE is_owner;
CREATE UNIQUE INDEX members_one_per_user ON members (chain_id, user_id) WHERE user_id IS NOT NULL;
CREATE INDEX members_by_user ON members (user_id) WHERE status = 'active';

-- Chi nhánh của thành viên khi all_branches = false.
CREATE TABLE member_branches (
    chain_id  uuid NOT NULL,
    member_id uuid NOT NULL,
    branch_id uuid NOT NULL,
    PRIMARY KEY (member_id, branch_id),
    FOREIGN KEY (chain_id, member_id) REFERENCES members (chain_id, id) ON DELETE CASCADE,
    FOREIGN KEY (chain_id, branch_id) REFERENCES branches (chain_id, id)
);

-- Quyền theo menu. Không có dòng = không thấy menu đó.
CREATE TABLE member_permissions (
    chain_id  uuid NOT NULL,
    member_id uuid NOT NULL,
    menu_key  text NOT NULL,
    level     text NOT NULL CHECK (level IN ('view', 'edit')),
    PRIMARY KEY (member_id, menu_key),
    FOREIGN KEY (chain_id, member_id) REFERENCES members (chain_id, id) ON DELETE CASCADE
);

-- Vai mẫu: cách điền nhanh quyền lúc mời / sửa quyền. Đổi vai mẫu không đổi quyền người đã gán.
CREATE TABLE role_templates (
    id           uuid PRIMARY KEY,
    chain_id     uuid NOT NULL REFERENCES chains (id),
    name         text NOT NULL CHECK (length(name) BETWEEN 1 AND 50),
    all_branches boolean NOT NULL DEFAULT true,
    -- {"menu_key": "view" | "edit"}
    permissions  jsonb NOT NULL DEFAULT '{}',
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, id),
    UNIQUE (chain_id, name)
);
