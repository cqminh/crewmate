-- Nhật ký thao tác: ai làm gì, với đối tượng nào, lúc nào, từ IP nào. Chỉ thêm, không sửa / xoá.
-- `changes` không bao giờ chứa bí mật (mật khẩu, mã, token, key).
CREATE TABLE audit_log (
    id          uuid PRIMARY KEY,
    chain_id    uuid,
    actor_kind  text NOT NULL CHECK (actor_kind IN ('anonymous', 'user', 'member', 'admin', 'system')),
    actor_id    uuid,
    action      text NOT NULL,
    target_type text,
    target_id   uuid,
    changes     jsonb NOT NULL DEFAULT '{}',
    ip          text,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX audit_log_chain_idx ON audit_log (chain_id, created_at DESC) WHERE chain_id IS NOT NULL;
CREATE INDEX audit_log_actor_idx ON audit_log (actor_kind, actor_id, created_at DESC);
