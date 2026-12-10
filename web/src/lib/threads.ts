import { infiniteQueryOptions, queryOptions, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { api, unwrap } from "@/api/client";
import type { components } from "@/api/schema";

export type ThreadSummary = components["schemas"]["ThreadSummary"];
export type ThreadDetail = components["schemas"]["ThreadDetail"];
export type ThreadKind = components["schemas"]["ThreadKind"];
export type ThreadPriority = components["schemas"]["ThreadPriority"];
export type ThreadStatus = components["schemas"]["ThreadStatus"];
export type Participant = components["schemas"]["Participant"];
export type NewThreadInput = components["schemas"]["NewThreadInput"];

export const KIND_LABEL: Record<ThreadKind, string> = {
  message: "Tin nhắn",
  task: "Việc được giao",
  alert: "Cảnh báo",
};

export const PRIORITY_LABEL: Record<ThreadPriority, string> = {
  normal: "Bình thường",
  high: "Cao",
  urgent: "Khẩn",
};

const key = (chainId: string) => ["chains", chainId, "threads"] as const;

export const threadsQuery = (chainId: string, status: ThreadStatus) =>
  infiniteQueryOptions({
    queryKey: [...key(chainId), "list", status],
    initialPageParam: undefined as string | undefined,
    queryFn: async ({ pageParam }) =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/threads", {
          params: { path: { chain_id: chainId }, query: { status, before: pageParam } },
        }),
      ),
    // Đủ 1 trang (50) thì có thể còn trang sau: lấy mốc của luồng cuối.
    getNextPageParam: (last) => (last.length >= 50 ? last[last.length - 1]?.last_message_at : undefined),
  });

export const threadQuery = (chainId: string, threadId: string) =>
  queryOptions({
    queryKey: [...key(chainId), "detail", threadId],
    queryFn: async () =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/threads/{thread_id}", {
          params: { path: { chain_id: chainId, thread_id: threadId } },
        }),
      ),
  });

export const unreadQuery = (chainId: string) =>
  queryOptions({
    queryKey: [...key(chainId), "unread"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/threads/unread", { params: { path: { chain_id: chainId } } })),
    // Dự phòng khi luồng SSE rớt: hỏi lại mỗi phút.
    refetchInterval: 60_000,
  });

export const recipientsQuery = (chainId: string) =>
  queryOptions({
    queryKey: [...key(chainId), "recipients"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/threads/recipients", { params: { path: { chain_id: chainId } } })),
  });

/** Làm mới mọi dữ liệu Hộp thư nội bộ của doanh nghiệp. */
export function invalidateThreads(queryClient: ReturnType<typeof useQueryClient>, chainId: string) {
  return queryClient.invalidateQueries({ queryKey: key(chainId) });
}

/**
 * Nghe tín hiệu thời gian thực của doanh nghiệp (SSE). Server chỉ báo "có gì mới" → làm mới dữ liệu qua API.
 * `EventSource` tự nối lại khi rớt / khi server đóng luồng định kỳ.
 */
export function useChainEvents(chainId: string | undefined) {
  const queryClient = useQueryClient();
  useEffect(() => {
    if (!chainId) return;
    const source = new EventSource(`/api/chains/${chainId}/events`);
    const refresh = () => invalidateThreads(queryClient, chainId);
    source.addEventListener("threads", refresh);
    source.addEventListener("resync", refresh);
    // Hộp thư khách: tin mới / trạng thái cuộc trò chuyện đổi → đọc lại.
    const refreshInbox = () => queryClient.invalidateQueries({ queryKey: ["chains", chainId, "conversations"] });
    source.addEventListener("conversations", refreshInbox);
    source.addEventListener("resync", refreshInbox);
    return () => source.close();
  }, [chainId, queryClient]);
}
