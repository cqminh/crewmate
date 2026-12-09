-- Bộ đếm giới hạn tần suất (cửa sổ cố định). Lưu trong Postgres để chạy được khi có nhiều bản server.
-- key ví dụ: "login:ip:1.2.3.4", "code:60s:verify:a@b.vn".
CREATE TABLE rate_limits (
    key          text PRIMARY KEY,
    window_start timestamptz NOT NULL,
    count        integer     NOT NULL
);
CREATE INDEX rate_limits_window_idx ON rate_limits (window_start);
