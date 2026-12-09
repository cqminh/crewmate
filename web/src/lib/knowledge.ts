import { queryOptions } from "@tanstack/react-query";
import { api, unwrap } from "@/api/client";
import type { components } from "@/api/schema";

export type Folder = components["schemas"]["FolderView"];
export type DocSummary = components["schemas"]["DocSummary"];
export type Doc = components["schemas"]["DocView"];
export type DocKind = components["schemas"]["DocKind"];
export type SearchHit = components["schemas"]["SearchHit"];

/** Giới hạn độ dài 1 tài liệu (server kiểm lại). */
export const MAX_CONTENT = 50_000;

export const KIND_LABEL: Record<DocKind, string> = { faq: "Hỏi đáp", policy: "Chính sách", info: "Thông tin" };

export const foldersQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "knowledge", "folders"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/knowledge/folders", { params: { path: { chain_id: chainId } } })),
  });

export const docsQuery = (chainId: string, folderId: string | null) =>
  queryOptions({
    queryKey: ["chains", chainId, "knowledge", "docs", folderId],
    queryFn: async () =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/knowledge/docs", {
          params: { path: { chain_id: chainId }, query: { folder_id: folderId ?? undefined } },
        }),
      ),
  });

export const docQuery = (chainId: string, docId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "knowledge", "doc", docId],
    queryFn: async () =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/knowledge/docs/{doc_id}", {
          params: { path: { chain_id: chainId, doc_id: docId } },
        }),
      ),
  });
