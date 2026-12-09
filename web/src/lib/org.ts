import { queryOptions } from "@tanstack/react-query";
import { api, unwrap } from "@/api/client";
import type { components } from "@/api/schema";

export type ChainSummary = components["schemas"]["ChainSummary"];
export type ChainDetail = components["schemas"]["ChainDetail"];
export type Branch = components["schemas"]["BranchView"];
export type BranchInput = components["schemas"]["BranchInput"];
export type DayHours = components["schemas"]["DayHours"];
export type Niche = components["schemas"]["Niche"];
export type MenuView = components["schemas"]["MenuView"];
export type Permission = components["schemas"]["Permission"];
export type Level = components["schemas"]["Level"];
export type Member = components["schemas"]["MemberView"];
export type Invitation = components["schemas"]["InvitationView"];
export type InvitationPreview = components["schemas"]["InvitationPreview"];
export type Role = components["schemas"]["RoleView"];
export type AppManifest = components["schemas"]["AppManifest"];
export type AppCategory = components["schemas"]["Category"];
export type ChainApp = components["schemas"]["ChainAppView"];
export type AppStatus = components["schemas"]["AppStatus"];

/** Chuỗi tôi là thành viên. */
export const chainsQuery = queryOptions({
  queryKey: ["chains"],
  queryFn: async () => unwrap(await api.GET("/api/chains")),
});

/** Chuỗi + quyền của tôi + menu được thấy. */
export const chainQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId],
    queryFn: async () => unwrap(await api.GET("/api/chains/{chain_id}", { params: { path: { chain_id: chainId } } })),
  });

export const branchesQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "branches"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/branches", { params: { path: { chain_id: chainId } } })),
  });

export const membersQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "members"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/members", { params: { path: { chain_id: chainId } } })),
  });

export const invitationsQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "invitations"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/invitations", { params: { path: { chain_id: chainId } } })),
  });

export const rolesQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "roles"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/roles", { params: { path: { chain_id: chainId } } })),
  });

/** Lời mời đang chờ gửi tới email của tôi. */
export const myInvitationsQuery = queryOptions({
  queryKey: ["my-invitations"],
  queryFn: async () => unwrap(await api.GET("/api/me/invitations")),
});

export const nichesQuery = queryOptions({
  queryKey: ["niches"],
  queryFn: async () => unwrap(await api.GET("/api/niches")),
  staleTime: Infinity,
});

/** Danh mục app của hệ thống (theo thứ tự phụ thuộc). */
export const appsQuery = queryOptions({
  queryKey: ["apps"],
  queryFn: async () => unwrap(await api.GET("/api/apps")),
  staleTime: Infinity,
});

/** Trạng thái mọi app của chuỗi (chỉ chủ chuỗi). */
export const chainAppsQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "apps"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/apps", { params: { path: { chain_id: chainId } } })),
  });

export const CATEGORY_LABEL: Record<AppCategory, string> = {
  core: "App lõi",
  sales: "Bán hàng",
  booking: "Đặt lịch",
  customer_care: "Chăm sóc khách",
  operations: "Vận hành",
};

/** `ids` + mọi app chúng cần (đệ quy). */
export function withDependencies(apps: AppManifest[], ids: Iterable<string>): Set<string> {
  const out = new Set<string>();
  const stack = [...ids];
  while (stack.length > 0) {
    const id = stack.pop()!;
    if (out.has(id)) continue;
    out.add(id);
    stack.push(...(apps.find((a) => a.id === id)?.depends_on ?? []));
  }
  return out;
}

/** App trong `selected` cần `id` (trực tiếp / gián tiếp). */
export function dependentsOf(apps: AppManifest[], id: string, selected: Iterable<string>): AppManifest[] {
  return apps.filter((a) => a.id !== id && [...selected].includes(a.id) && withDependencies(apps, [a.id]).has(id));
}

export const WEEKDAYS = ["Thứ Hai", "Thứ Ba", "Thứ Tư", "Thứ Năm", "Thứ Sáu", "Thứ Bảy", "Chủ nhật"];

export function defaultHours(): DayHours[] {
  return WEEKDAYS.map(() => ({ closed: false, open: "08:00", close: "21:00" }));
}

/** Tóm tắt giờ mở cửa 1 dòng: "T2–T6 08:00–21:00 · T7, CN nghỉ". */
export function summarizeHours(days: DayHours[]): string {
  const short = ["T2", "T3", "T4", "T5", "T6", "T7", "CN"];
  const label = (d: DayHours) => (d.closed ? "nghỉ" : `${d.open}–${d.close}`);
  const groups: { from: number; to: number; text: string }[] = [];
  days.forEach((d, i) => {
    const text = label(d);
    const last = groups.at(-1);
    if (last && last.text === text && last.to === i - 1) last.to = i;
    else groups.push({ from: i, to: i, text });
  });
  const [only] = groups;
  if (groups.length === 1 && only) return `Mọi ngày ${only.text}`;
  return groups
    .map((g) => `${g.from === g.to ? short[g.from] : `${short[g.from]}–${short[g.to]}`} ${g.text}`)
    .join(" · ");
}

const LAST_CHAIN_KEY = "crewmate.lastChain";

/** Chuỗi mở gần nhất (để vào thẳng lần sau). Chỉ là gợi ý: quyền vẫn kiểm ở server. */
export const lastChain = {
  get: (): string | null => {
    try {
      return localStorage.getItem(LAST_CHAIN_KEY);
    } catch {
      return null;
    }
  },
  set: (id: string) => {
    try {
      localStorage.setItem(LAST_CHAIN_KEY, id);
    } catch {
      // trình duyệt chặn localStorage: bỏ qua
    }
  },
};
