import { queryOptions } from "@tanstack/react-query";
import { api, unwrap } from "@/api/client";
import type { components } from "@/api/schema";

export type AiProvidersPage = components["schemas"]["AiProvidersPage"];
export type AiProvider = components["schemas"]["AiProviderView"];
export type AiKey = components["schemas"]["AiKeyView"];
export type AiProviderKind = components["schemas"]["Provider"];
type S = components["schemas"];

/** Các thao tác trên nhà cung cấp AI + key: cùng giao diện cho AI hệ thống (admin) và key riêng của doanh nghiệp. */
export type ProvidersApi = {
  queryKey: readonly unknown[];
  create(body: S["AiProviderInput"]): Promise<AiProvidersPage>;
  update(id: string, body: S["AiProviderUpdate"]): Promise<AiProvidersPage>;
  remove(id: string): Promise<AiProvidersPage>;
  move(id: string, direction: "up" | "down"): Promise<AiProvidersPage>;
  test(id: string, keyId: string | null): Promise<S["AiTestResult"]>;
  addKey(id: string, body: S["AiKeyInput"]): Promise<AiProvidersPage>;
  patchKey(id: string, keyId: string, body: S["AiKeyPatch"]): Promise<AiProvidersPage>;
  deleteKey(id: string, keyId: string): Promise<AiProvidersPage>;
};

// ---------- AI hệ thống (admin) ----------

export const aiProvidersQuery = queryOptions({
  queryKey: ["admin", "ai", "providers"],
  queryFn: async () => unwrap(await api.GET("/api/admin/ai/providers")),
});

const p = (provider_id: string) => ({ params: { path: { provider_id } } });
const k = (provider_id: string, key_id: string) => ({ params: { path: { provider_id, key_id } } });

export const adminProvidersApi: ProvidersApi = {
  queryKey: aiProvidersQuery.queryKey,
  create: async (body) => unwrap(await api.POST("/api/admin/ai/providers", { body })),
  update: async (id, body) => unwrap(await api.PUT("/api/admin/ai/providers/{provider_id}", { ...p(id), body })),
  remove: async (id) => unwrap(await api.DELETE("/api/admin/ai/providers/{provider_id}", p(id))),
  move: async (id, direction) =>
    unwrap(await api.POST("/api/admin/ai/providers/{provider_id}/move", { ...p(id), body: { direction } })),
  test: async (id, key_id) =>
    unwrap(await api.POST("/api/admin/ai/providers/{provider_id}/test", { ...p(id), body: { key_id } })),
  addKey: async (id, body) => unwrap(await api.POST("/api/admin/ai/providers/{provider_id}/keys", { ...p(id), body })),
  patchKey: async (id, keyId, body) =>
    unwrap(await api.PATCH("/api/admin/ai/providers/{provider_id}/keys/{key_id}", { ...k(id, keyId), body })),
  deleteKey: async (id, keyId) =>
    unwrap(await api.DELETE("/api/admin/ai/providers/{provider_id}/keys/{key_id}", k(id, keyId))),
};

// ---------- Key AI riêng của doanh nghiệp (chủ) ----------

export const chainProvidersQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "ai-providers"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/ai/providers", { params: { path: { chain_id: chainId } } })),
  });

export function chainProvidersApi(chainId: string): ProvidersApi {
  const cp = (provider_id: string) => ({ params: { path: { chain_id: chainId, provider_id } } });
  const ck = (provider_id: string, key_id: string) => ({
    params: { path: { chain_id: chainId, provider_id, key_id } },
  });
  return {
    queryKey: chainProvidersQuery(chainId).queryKey,
    create: async (body) =>
      unwrap(await api.POST("/api/chains/{chain_id}/ai/providers", { params: { path: { chain_id: chainId } }, body })),
    update: async (id, body) =>
      unwrap(await api.PUT("/api/chains/{chain_id}/ai/providers/{provider_id}", { ...cp(id), body })),
    remove: async (id) => unwrap(await api.DELETE("/api/chains/{chain_id}/ai/providers/{provider_id}", cp(id))),
    move: async (id, direction) =>
      unwrap(
        await api.POST("/api/chains/{chain_id}/ai/providers/{provider_id}/move", { ...cp(id), body: { direction } }),
      ),
    test: async (id, key_id) =>
      unwrap(await api.POST("/api/chains/{chain_id}/ai/providers/{provider_id}/test", { ...cp(id), body: { key_id } })),
    addKey: async (id, body) =>
      unwrap(await api.POST("/api/chains/{chain_id}/ai/providers/{provider_id}/keys", { ...cp(id), body })),
    patchKey: async (id, keyId, body) =>
      unwrap(
        await api.PATCH("/api/chains/{chain_id}/ai/providers/{provider_id}/keys/{key_id}", { ...ck(id, keyId), body }),
      ),
    deleteKey: async (id, keyId) =>
      unwrap(await api.DELETE("/api/chains/{chain_id}/ai/providers/{provider_id}/keys/{key_id}", ck(id, keyId))),
  };
}
