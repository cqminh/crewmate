import { keepPreviousData, queryOptions } from "@tanstack/react-query";
import { api, unwrap } from "@/api/client";
import type { components } from "@/api/schema";

export type Product = components["schemas"]["ProductView"];
export type Variant = components["schemas"]["VariantView"];
export type ProductInput = components["schemas"]["ProductInput"];
export type ProductStatus = components["schemas"]["ProductStatus"];

export type ProductFilter = {
  q: string;
  status: "active" | "hidden" | "all";
  source: "" | "haravan" | "local";
  page: number;
};

export const productsQuery = (chainId: string, f: ProductFilter) =>
  queryOptions({
    queryKey: ["chains", chainId, "products", f],
    queryFn: async () =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/products", {
          params: {
            path: { chain_id: chainId },
            query: { q: f.q || undefined, status: f.status, source: f.source || undefined, page: f.page },
          },
        }),
      ),
    placeholderData: keepPreviousData,
  });

const vnd = new Intl.NumberFormat("vi-VN");

/** 150000 → "150.000đ". */
export function formatPrice(n: number): string {
  return `${vnd.format(n)}đ`;
}

/** Khoảng giá của các phiên bản đang bán. */
export function priceRange(p: Product): string {
  const prices = p.variants.filter((v) => v.status === "active").map((v) => v.price);
  if (!prices.length) return "—";
  const min = Math.min(...prices);
  const max = Math.max(...prices);
  return min === max ? formatPrice(min) : `${formatPrice(min)} – ${formatPrice(max)}`;
}

/** Nhãn nguồn quản lý bên ngoài. */
export function sourceLabel(source: string | null | undefined): string | null {
  if (!source) return null;
  return source === "haravan" ? "Haravan" : source;
}
