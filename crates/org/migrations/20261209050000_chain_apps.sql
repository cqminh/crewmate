-- App đã cài của từng chuỗi. Danh sách app nằm trong code (crate `apps`), không trong DB.
-- Gỡ app = tắt (status = 'disabled'), dữ liệu của app giữ nguyên. App lõi luôn coi là bật dù có dòng hay không.
CREATE TABLE chain_apps (
    chain_id     uuid NOT NULL REFERENCES chains (id),
    app_id       text NOT NULL CHECK (length(app_id) BETWEEN 1 AND 100),
    status       text NOT NULL CHECK (status IN ('enabled', 'disabled')),
    installed_at timestamptz NOT NULL DEFAULT now(),
    installed_by uuid NOT NULL,
    changed_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (chain_id, app_id),
    FOREIGN KEY (chain_id, installed_by) REFERENCES members (chain_id, id)
);
