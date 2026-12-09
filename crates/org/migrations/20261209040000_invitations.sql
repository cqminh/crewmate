-- Lời mời nhân viên. Đặc tả: docs/09-core.md mục 6.
-- Token chỉ lưu sha256; link dùng 1 lần, hạn 7 ngày, gắn đúng email được mời.

CREATE TABLE invitations (
    id           uuid PRIMARY KEY,
    chain_id     uuid NOT NULL REFERENCES chains (id),
    -- Chữ thường (đã chuẩn hoá như email đăng nhập).
    email        text NOT NULL CHECK (length(email) BETWEEN 3 AND 254),
    token_hash   bytea NOT NULL UNIQUE,
    all_branches boolean NOT NULL,
    -- {"menu_key": "view" | "edit"}
    permissions  jsonb NOT NULL DEFAULT '{}',
    -- Hết hạn không đổi status: "hết hạn" = pending + expires_at đã qua.
    status       text NOT NULL DEFAULT 'pending'
                 CHECK (status IN ('pending', 'accepted', 'declined', 'revoked')),
    invited_by   uuid NOT NULL,
    expires_at   timestamptz NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    responded_at timestamptz,
    -- Thành viên được tạo / mở lại khi nhận lời mời.
    member_id    uuid,
    UNIQUE (chain_id, id),
    FOREIGN KEY (chain_id, invited_by) REFERENCES members (chain_id, id),
    FOREIGN KEY (chain_id, member_id) REFERENCES members (chain_id, id)
);
-- Mỗi email tối đa 1 lời mời đang chờ trong 1 chuỗi (mời lại → huỷ lời mời cũ).
CREATE UNIQUE INDEX invitations_one_pending ON invitations (chain_id, email) WHERE status = 'pending';
CREATE INDEX invitations_by_email ON invitations (email) WHERE status = 'pending';

-- Chi nhánh của lời mời khi all_branches = false.
CREATE TABLE invitation_branches (
    chain_id      uuid NOT NULL,
    invitation_id uuid NOT NULL,
    branch_id     uuid NOT NULL,
    PRIMARY KEY (invitation_id, branch_id),
    FOREIGN KEY (chain_id, invitation_id) REFERENCES invitations (chain_id, id) ON DELETE CASCADE,
    FOREIGN KEY (chain_id, branch_id) REFERENCES branches (chain_id, id)
);
