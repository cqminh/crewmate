-- Phần mở rộng Postgres dùng chung.
-- unaccent + pg_trgm: tìm kiếm tiếng Việt không dấu (tri thức, khách hàng, sản phẩm).
CREATE EXTENSION IF NOT EXISTS unaccent;
CREATE EXTENSION IF NOT EXISTS pg_trgm;
