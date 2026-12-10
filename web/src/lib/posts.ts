import { queryOptions } from "@tanstack/react-query";
import { api, unwrap } from "@/api/client";
import type { components } from "@/api/schema";

export type PostView = components["schemas"]["PostView"];
export type PostsPage = components["schemas"]["PostsPage"];
export type MediaItem = components["schemas"]["MediaItem"];
export type PagePost = components["schemas"]["PagePost"];
export type PagePostsResult = components["schemas"]["PagePostsResult"];

export const postsQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "posts"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/posts", { params: { path: { chain_id: chainId } } })),
  });

/** Bài trên 1 trang (từ Zernio, gồm cả bài đăng thẳng trên mạng xã hội). `refresh` = lấy lại, bỏ bản giữ tạm. */
export const pagePostsQuery = (chainId: string, channelId: string, page: number, refresh = false) =>
  queryOptions({
    queryKey: ["chains", chainId, "page-posts", channelId, page],
    queryFn: async () =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/posts/page-posts", {
          params: { path: { chain_id: chainId }, query: { channel_id: channelId, page, refresh } },
        }),
      ),
    staleTime: 60_000,
    retry: false,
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
