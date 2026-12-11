import { keepPreviousData, queryOptions } from "@tanstack/react-query";
import { api, unwrap } from "@/api/client";
import type { components } from "@/api/schema";

export type StockPage = components["schemas"]["StockPage"];
export type StockRow = components["schemas"]["StockRow"];
export type LevelView = components["schemas"]["LevelView"];
export type StockReason = components["schemas"]["StockReason"];
export type MoveView = components["schemas"]["MoveView"];
export type HaravanView = components["schemas"]["HaravanView"];

export type StockFilter = {
  branchId: string;
  q: string;
  filter: "all" | "low" | "out" | "untracked";
  page: number;
};

export const stockQuery = (chainId: string, f: StockFilter) =>
  queryOptions({
    queryKey: ["chains", chainId, "inventory", "stock", f],
    queryFn: async () =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/inventory", {
          params: {
            path: { chain_id: chainId },
            query: { branch_id: f.branchId || undefined, q: f.q || undefined, filter: f.filter, page: f.page },
          },
        }),
      ),
    placeholderData: keepPreviousData,
  });

export const movesQuery = (chainId: string, branchId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "inventory", "moves", branchId],
    queryFn: async () =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/inventory/moves", {
          params: { path: { chain_id: chainId }, query: { branch_id: branchId || undefined } },
        }),
      ),
  });

export const haravanQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "inventory", "haravan"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/haravan", { params: { path: { chain_id: chainId } } })),
    // Đang đồng bộ → hỏi lại mỗi 3 giây tới khi xong.
    refetchInterval: (q) => (q.state.data?.syncing ? 3000 : false),
  });

/** Lý do người chọn được (bỏ "sync" — chỉ hệ thống ghi). */
export const REASONS: { value: Exclude<StockReason, "sync">; label: string }[] = [
  { value: "newproduct", label: "Nhập hàng" },
  { value: "count", label: "Kiểm kê" },
  { value: "returned", label: "Hàng trả lại" },
  { value: "productionofgoods", label: "Sản xuất / làm thêm" },
  { value: "damaged", label: "Hàng hỏng" },
  { value: "shrinkage", label: "Hao hụt" },
  { value: "promotion", label: "Khuyến mãi / tặng" },
];

export const REASON_LABEL: Record<StockReason, string> = {
  ...(Object.fromEntries(REASONS.map((r) => [r.value, r.label])) as Record<Exclude<StockReason, "sync">, string>),
  sync: "Đồng bộ Haravan",
};
