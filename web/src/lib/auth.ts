import { queryOptions } from "@tanstack/react-query";
import { api, unwrap } from "@/api/client";
import type { components } from "@/api/schema";

export type Me = components["schemas"]["UserView"];

/** Người đang đăng nhập; `null` khi chưa đăng nhập (401). */
export const meQuery = queryOptions({
  queryKey: ["me"],
  queryFn: async (): Promise<Me | null> => {
    const res = await api.GET("/api/me");
    if (res.response.status === 401) return null;
    return unwrap(res).user;
  },
  staleTime: 60_000,
});

/** Chỉ cho chuyển hướng trong app (chống open redirect qua `?redirect=`). */
export function safeRedirect(target: unknown): string {
  if (typeof target !== "string") return "/";
  if (!target.startsWith("/") || target.startsWith("//") || target.startsWith("/\\")) return "/";
  return target;
}

export function emailSearch(search: Record<string, unknown>): { email: string } {
  return { email: typeof search.email === "string" ? search.email : "" };
}

/** `?email=` (điền sẵn) + `?redirect=` (quay lại trang đó sau khi đăng nhập, vd trang lời mời). */
export function loginSearch(search: Record<string, unknown>): { email?: string; redirect?: string } {
  return {
    ...(typeof search.email === "string" ? { email: search.email } : {}),
    ...(typeof search.redirect === "string" ? { redirect: search.redirect } : {}),
  };
}

export function verifySearch(search: Record<string, unknown>): { email: string; redirect?: string } {
  return { ...loginSearch(search), email: typeof search.email === "string" ? search.email : "" };
}
