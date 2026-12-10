import { queryOptions } from "@tanstack/react-query";
import { api, unwrap } from "@/api/client";
import type { components } from "@/api/schema";

export type ChainAiKeyView = components["schemas"]["ChainAiKeyView"];
export type AiProvider = components["schemas"]["Provider"];

/** Key AI riêng của doanh nghiệp (chỉ chủ doanh nghiệp). */
export const chainAiKeyQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "ai-key"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/ai-key", { params: { path: { chain_id: chainId } } })),
  });
