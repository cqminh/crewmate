import { queryOptions } from "@tanstack/react-query";
import { api, unwrap } from "@/api/client";
import type { components } from "@/api/schema";

export type ConversationView = components["schemas"]["ConversationView"];
export type ConversationDetail = components["schemas"]["ConversationDetail"];
export type MessageView = components["schemas"]["ConversationMessage"];
export type InboxAgentsPage = components["schemas"]["InboxAgentsPage"];
export type InboxHistoryView = components["schemas"]["HistoryView"];
export type ConversationFilter = "open" | "attention" | "done" | "all";

export const conversationsKey = (chainId: string) => ["chains", chainId, "conversations"] as const;

/** Danh sách cuộc trò chuyện theo bộ lọc. */
export const conversationsQuery = (chainId: string, filter: ConversationFilter, channelId?: string) =>
  queryOptions({
    queryKey: [...conversationsKey(chainId), "list", filter, channelId ?? ""],
    queryFn: async () =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/conversations", {
          params: {
            path: { chain_id: chainId },
            query: {
              status: filter === "attention" ? "open" : filter,
              attention: filter === "attention" ? true : undefined,
              channel_id: channelId || undefined,
            },
          },
        }),
      ),
  });

export const conversationQuery = (chainId: string, id: string) =>
  queryOptions({
    queryKey: [...conversationsKey(chainId), "detail", id],
    queryFn: async () =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/conversations/{conversation_id}", {
          params: { path: { chain_id: chainId, conversation_id: id } },
        }),
      ),
  });

export const inboxAgentsQuery = (chainId: string) =>
  queryOptions({
    queryKey: [...conversationsKey(chainId), "agents"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/inbox/agents", { params: { path: { chain_id: chainId } } })),
  });

export const AUTHOR_LABEL: Record<string, string> = {
  customer: "Khách",
  member: "Nhân viên",
  agent: "Agent",
  page: "Trang",
};
