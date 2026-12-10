import { keepPreviousData, queryOptions } from "@tanstack/react-query";
import { api, unwrap } from "@/api/client";
import type { components } from "@/api/schema";

export type AdminUser = components["schemas"]["AdminUserView"];
export type AdminChain = components["schemas"]["AdminChainView"];
export type AiSettings = components["schemas"]["AiSettingsView"];
export type AiProvidersPage = components["schemas"]["AiProvidersPage"];
export type AiProvider = components["schemas"]["AiProviderView"];
export type AiKey = components["schemas"]["AiKeyView"];
export type AiProviderKind = components["schemas"]["Provider"];

export const adminUsersQuery = (q: string, page: number) =>
  queryOptions({
    queryKey: ["admin", "users", q, page],
    queryFn: async () => unwrap(await api.GET("/api/admin/users", { params: { query: { q: q || undefined, page } } })),
    placeholderData: keepPreviousData,
  });

export const adminUserQuery = (id: string) =>
  queryOptions({
    queryKey: ["admin", "user", id],
    queryFn: async () => unwrap(await api.GET("/api/admin/users/{user_id}", { params: { path: { user_id: id } } })),
  });

export const adminChainsQuery = (q: string, page: number) =>
  queryOptions({
    queryKey: ["admin", "chains", q, page],
    queryFn: async () => unwrap(await api.GET("/api/admin/chains", { params: { query: { q: q || undefined, page } } })),
    placeholderData: keepPreviousData,
  });

export const adminAuditQuery = (q: string, page: number) =>
  queryOptions({
    queryKey: ["admin", "audit", q, page],
    queryFn: async () => unwrap(await api.GET("/api/admin/audit", { params: { query: { q: q || undefined, page } } })),
    placeholderData: keepPreviousData,
  });

export const aiSettingsQuery = queryOptions({
  queryKey: ["admin", "ai", "settings"],
  queryFn: async () => unwrap(await api.GET("/api/admin/ai/settings")),
});

export const aiProvidersQuery = queryOptions({
  queryKey: ["admin", "ai", "providers"],
  queryFn: async () => unwrap(await api.GET("/api/admin/ai/providers")),
});

export const aiUsageQuery = (month: string | null) =>
  queryOptions({
    queryKey: ["admin", "ai", "usage", month],
    queryFn: async () => unwrap(await api.GET("/api/admin/ai/usage", { params: { query: month ? { month } : {} } })),
    placeholderData: keepPreviousData,
  });
