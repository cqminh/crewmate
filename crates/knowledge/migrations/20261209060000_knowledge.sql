-- Tri thức: thư mục → tài liệu → đoạn (để tìm kiếm). Đặc tả: docs/09-core.md mục 10.

-- unaccent() không IMMUTABLE nên không dùng được trong cột sinh / chỉ mục: bọc lại với từ điển cố định.
-- Bỏ dấu tiếng Việt (gồm đ → d) để "giao hang" tìm ra "giao hàng".
CREATE FUNCTION kn_normalize(t text) RETURNS text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT
    AS $$ SELECT lower(public.unaccent('public.unaccent'::regdictionary, t)) $$;

CREATE TABLE knowledge_folders (
    id         uuid PRIMARY KEY,
    chain_id   uuid NOT NULL REFERENCES chains (id),
    name       text NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, id)
);
CREATE UNIQUE INDEX knowledge_folders_name ON knowledge_folders (chain_id, lower(name));

CREATE TABLE knowledge_docs (
    id         uuid PRIMARY KEY,
    chain_id   uuid NOT NULL REFERENCES chains (id),
    -- Không CASCADE: xoá thư mục còn tài liệu bị chặn, phải chuyển / xoá tài liệu trước.
    folder_id  uuid NOT NULL,
    title      text NOT NULL CHECK (length(title) BETWEEN 1 AND 200),
    kind       text NOT NULL CHECK (kind IN ('faq', 'policy', 'info')),
    content    text NOT NULL CHECK (length(content) BETWEEN 1 AND 50000),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_by uuid NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, id),
    FOREIGN KEY (chain_id, folder_id) REFERENCES knowledge_folders (chain_id, id),
    FOREIGN KEY (chain_id, updated_by) REFERENCES members (chain_id, id)
);
CREATE INDEX knowledge_docs_by_folder ON knowledge_docs (chain_id, folder_id);

-- Đoạn cắt từ tài liệu (≤ ~1.200 ký tự), ghi lại mỗi lần lưu tài liệu. Embedding thêm vào bảng này sau.
CREATE TABLE knowledge_chunks (
    chain_id    uuid NOT NULL,
    doc_id      uuid NOT NULL,
    no          integer NOT NULL,
    -- "Tiêu đề tài liệu › Mục" (để đoạn tự đủ nghĩa khi đưa vào prompt).
    heading     text NOT NULL,
    content     text NOT NULL,
    search_text text GENERATED ALWAYS AS (kn_normalize(heading || E'\n' || content)) STORED,
    tsv         tsvector GENERATED ALWAYS AS (to_tsvector('simple', kn_normalize(heading || E'\n' || content))) STORED,
    PRIMARY KEY (doc_id, no),
    FOREIGN KEY (chain_id, doc_id) REFERENCES knowledge_docs (chain_id, id) ON DELETE CASCADE
);
CREATE INDEX knowledge_chunks_tsv ON knowledge_chunks USING gin (tsv);
CREATE INDEX knowledge_chunks_trgm ON knowledge_chunks USING gin (search_text gin_trgm_ops);
CREATE INDEX knowledge_chunks_by_chain ON knowledge_chunks (chain_id);
