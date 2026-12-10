import { queryOptions } from "@tanstack/react-query";
import { api, unwrap } from "@/api/client";
import type { components } from "@/api/schema";

export type ChannelsPage = components["schemas"]["ChannelsPage"];
export type PlatformView = components["schemas"]["PlatformView"];
export type ChannelView = components["schemas"]["ChannelView"];
export type ZernioKey = components["schemas"]["KeyView"];
export type Feature = components["schemas"]["Feature"];

export const FEATURE_LABEL: Record<Feature, string> = {
  messages: "Tin nhắn",
  comments: "Bình luận",
  reviews: "Đánh giá",
};

/** Mạng xã hội + kênh đã nối + key Zernio (chỉ chủ doanh nghiệp thấy key). */
export const channelsQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "channels"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/channels", { params: { path: { chain_id: chainId } } })),
  });
