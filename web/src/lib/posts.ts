import { queryOptions } from "@tanstack/react-query";
import { api, unwrap } from "@/api/client";
import type { components } from "@/api/schema";

export type PostView = components["schemas"]["PostView"];
export type PostsPage = components["schemas"]["PostsPage"];
export type MediaItem = components["schemas"]["MediaItem"];

export const postsQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "posts"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/posts", { params: { path: { chain_id: chainId } } })),
  });

export const POST_STATUS: Record<
  string,
  { label: string; variant: "default" | "secondary" | "destructive" | "outline" }
> = {
  publishing: { label: "Đang đăng", variant: "secondary" },
  scheduled: { label: "Hẹn giờ", variant: "outline" },
  published: { label: "Đã đăng", variant: "default" },
  partial: { label: "Đăng một phần", variant: "destructive" },
  failed: { label: "Lỗi", variant: "destructive" },
  cancelled: { label: "Đã huỷ", variant: "secondary" },
};
