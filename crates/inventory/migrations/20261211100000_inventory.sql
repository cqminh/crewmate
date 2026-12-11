-- App Kho: tồn kho theo phiên bản sản phẩm × chi nhánh, lịch sử nhập / xuất, kết nối Haravan.
-- Mở rộng bảng của app Sản phẩm kiểu Odoo (bảng riêng nối 1-1), không sửa bảng của nó.

-- Phiên bản có theo dõi tồn kho không (không có dòng = có theo dõi).
-- Không theo dõi = bán không giới hạn (dịch vụ, hàng đặt làm, Haravan "không quản lý tồn kho").
CREATE TABLE stock_items (
    chain_id   uuid NOT NULL,
    variant_id uuid PRIMARY KEY,
    tracked    boolean NOT NULL DEFAULT true,
    updated_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (chain_id, variant_id) REFERENCES product_variants (chain_id, id)
);

-- Số lượng của 1 phiên bản tại 1 chi nhánh. Có thể bán = on_hand - committed.
CREATE TABLE stock_levels (
    chain_id      uuid NOT NULL,
    variant_id    uuid NOT NULL,
    branch_id     uuid NOT NULL,
    -- Tồn thực tế trong kho (Haravan cho phép âm khi bán âm).
    on_hand       integer NOT NULL DEFAULT 0,
    -- Đang giữ cho đơn chưa giao.
    committed     integer NOT NULL DEFAULT 0 CHECK (committed >= 0),
    -- Đang về (đơn nhập chưa nhận).
    incoming      integer NOT NULL DEFAULT 0 CHECK (incoming >= 0),
    -- Có thể bán ≤ ngưỡng này → "sắp hết". NULL = không cảnh báo.
    reorder_point integer CHECK (reorder_point >= 0),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (variant_id, branch_id),
    FOREIGN KEY (chain_id, variant_id) REFERENCES product_variants (chain_id, id),
    FOREIGN KEY (chain_id, branch_id) REFERENCES branches (chain_id, id)
);
CREATE INDEX stock_levels_by_branch ON stock_levels (chain_id, branch_id);

-- Lịch sử thay đổi tồn thực tế (on_hand). Không sửa / xoá.
CREATE TABLE stock_moves (
    id            uuid PRIMARY KEY,
    chain_id      uuid NOT NULL,
    variant_id    uuid NOT NULL,
    branch_id     uuid NOT NULL,
    delta         integer NOT NULL,
    on_hand_after integer,
    reason        text NOT NULL CHECK (reason IN (
        'newproduct', 'returned', 'productionofgoods', 'damaged', 'shrinkage', 'promotion', 'count', 'sync')),
    note          text NOT NULL DEFAULT '' CHECK (length(note) <= 300),
    -- Người / agent điều chỉnh; NULL = đồng bộ từ Haravan.
    member_id     uuid,
    -- 'app' = điều chỉnh trong Crewmate (chỉ trong Crewmate); 'haravan' = đã ghi lên Haravan / đọc về từ Haravan.
    source        text NOT NULL CHECK (source IN ('app', 'haravan')),
    -- Ghi lên Haravan: 'pending' trước khi gọi, 'done' khi Haravan nhận, 'failed' khi Haravan từ chối.
    status        text NOT NULL DEFAULT 'done' CHECK (status IN ('pending', 'done', 'failed')),
    -- Web gửi kèm: bấm 2 lần / mạng gửi lại → không điều chỉnh 2 lần.
    request_id    uuid,
    created_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (chain_id, request_id),
    FOREIGN KEY (chain_id, variant_id) REFERENCES product_variants (chain_id, id),
    FOREIGN KEY (chain_id, branch_id) REFERENCES branches (chain_id, id),
    FOREIGN KEY (chain_id, member_id) REFERENCES members (chain_id, id)
);
CREATE INDEX stock_moves_by_chain ON stock_moves (chain_id, created_at DESC);
CREATE INDEX stock_moves_by_variant ON stock_moves (chain_id, variant_id, created_at DESC);

-- 1 cửa hàng Haravan mỗi doanh nghiệp. Token (private app) mã hoá, không bao giờ trả về web.
CREATE TABLE haravan_shops (
    chain_id      uuid PRIMARY KEY REFERENCES chains (id),
    token_enc     text NOT NULL,
    token_hint    text NOT NULL,
    shop_id       bigint NOT NULL,
    shop_name     text NOT NULL,
    shop_domain   text NOT NULL DEFAULT '',
    -- Lần đồng bộ xong gần nhất / lỗi gần nhất (giữ tới khi đồng bộ xong lần sau).
    synced_at     timestamptz,
    sync_error    text,
    -- Lịch đồng bộ riêng từng doanh nghiệp: tới hạn → máy chủ nhận việc (giữ chỗ tới locked_until).
    next_sync_at  timestamptz NOT NULL DEFAULT now(),
    locked_until  timestamptz,
    sync_failures integer NOT NULL DEFAULT 0,
    connected_by  uuid NOT NULL,
    connected_at  timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (chain_id, connected_by) REFERENCES members (chain_id, id)
);
CREATE INDEX haravan_shops_due ON haravan_shops (next_sync_at);

-- Sản phẩm / phiên bản của mình ↔ id bên Haravan. Gỡ kết nối → xoá liên kết, sản phẩm giữ (thành tự quản lý).
CREATE TABLE haravan_products (
    chain_id           uuid NOT NULL,
    haravan_product_id bigint NOT NULL,
    product_id         uuid NOT NULL,
    PRIMARY KEY (chain_id, haravan_product_id),
    UNIQUE (chain_id, product_id),
    FOREIGN KEY (chain_id, product_id) REFERENCES products (chain_id, id)
);

CREATE TABLE haravan_variants (
    chain_id           uuid NOT NULL,
    haravan_variant_id bigint NOT NULL,
    haravan_product_id bigint NOT NULL,
    variant_id         uuid NOT NULL,
    PRIMARY KEY (chain_id, haravan_variant_id),
    UNIQUE (chain_id, variant_id),
    FOREIGN KEY (chain_id, variant_id) REFERENCES product_variants (chain_id, id)
);

-- Kho / địa điểm của Haravan ↔ chi nhánh. Chỉ địa điểm đã gắn chi nhánh mới đồng bộ tồn kho.
CREATE TABLE haravan_locations (
    chain_id            uuid NOT NULL,
    haravan_location_id bigint NOT NULL,
    name                text NOT NULL,
    is_primary          boolean NOT NULL DEFAULT false,
    branch_id           uuid,
    PRIMARY KEY (chain_id, haravan_location_id),
    FOREIGN KEY (chain_id, branch_id) REFERENCES branches (chain_id, id)
);
CREATE UNIQUE INDEX haravan_locations_branch ON haravan_locations (chain_id, branch_id) WHERE branch_id IS NOT NULL;
