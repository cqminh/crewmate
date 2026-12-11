-- Sản phẩm + phiên bản (size, màu…). Mỗi phiên bản 1 mã SKU + giá riêng; tồn kho do app Kho mở rộng.
-- Không xoá, chỉ ẩn (đơn cũ, lịch sử kho vẫn trỏ vào).

CREATE TABLE products (
    id          uuid PRIMARY KEY,
    chain_id    uuid NOT NULL REFERENCES chains (id),
    name        text NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    category    text NOT NULL DEFAULT '' CHECK (length(category) <= 100),
    description text NOT NULL DEFAULT '' CHECK (length(description) <= 5000),
    -- Đơn vị tính: "bó", "cái", "hộp"…
    unit        text NOT NULL DEFAULT '' CHECK (length(unit) <= 30),
    status      text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'hidden')),
    -- Nguồn quản lý bên ngoài (vd 'haravan'): tên, giá, mã, trạng thái do nguồn đó quyết định, web khoá.
    managed_by  text CHECK (length(managed_by) BETWEEN 1 AND 30),
    -- Web gửi kèm khi tạo: bấm 2 lần / mạng gửi lại → vẫn 1 sản phẩm.
    request_id  uuid,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, id),
    UNIQUE (chain_id, request_id)
);
CREATE INDEX products_by_chain ON products (chain_id, lower(name));

CREATE TABLE product_variants (
    id         uuid PRIMARY KEY,
    chain_id   uuid NOT NULL,
    product_id uuid NOT NULL,
    -- '' = phiên bản duy nhất của sản phẩm.
    name       text NOT NULL DEFAULT '' CHECK (length(name) <= 100),
    sku        text CHECK (length(sku) BETWEEN 1 AND 64),
    -- Đồng (VND), số nguyên.
    price      bigint NOT NULL CHECK (price BETWEEN 0 AND 100000000000),
    position   integer NOT NULL DEFAULT 0,
    status     text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'hidden')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, id),
    FOREIGN KEY (chain_id, product_id) REFERENCES products (chain_id, id)
);
CREATE INDEX product_variants_by_product ON product_variants (chain_id, product_id, position);
-- Mã SKU không trùng trong doanh nghiệp (không phân biệt hoa thường).
CREATE UNIQUE INDEX product_variants_sku ON product_variants (chain_id, lower(sku)) WHERE sku IS NOT NULL;
