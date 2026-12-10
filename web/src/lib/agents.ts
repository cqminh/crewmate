import { infiniteQueryOptions, queryOptions } from "@tanstack/react-query";
import { api, unwrap } from "@/api/client";
import type { components } from "@/api/schema";
import type { Permission } from "@/lib/org";

export type Agent = components["schemas"]["AgentView"];
export type AgentTemplate = components["schemas"]["TemplateView"];
export type Autonomy = components["schemas"]["Autonomy"];
export type Persona = components["schemas"]["Persona"];
export type AgentSettingsInput = components["schemas"]["AgentSettingsInput"];
export type AgentAccessInput = components["schemas"]["AgentAccessInput"];
export type Run = components["schemas"]["RunView"];
export type RunStep = components["schemas"]["RunStep"];
export type Outcome = components["schemas"]["Outcome"];
export type Turn = components["schemas"]["Turn"];

export const AUTONOMY_LABEL: Record<Autonomy, string> = {
  auto: "Tự trả lời",
  draft: "Soạn nháp chờ duyệt",
  off: "Tắt (chuyển hết cho người)",
};

export const AUTONOMY_HINT: Record<Autonomy, string> = {
  auto: "Agent gửi câu trả lời cho khách ngay.",
  draft: "Agent soạn sẵn, người duyệt rồi mới gửi.",
  off: "Agent không trả lời, mọi việc chuyển cho người.",
};

export const AUTONOMY_ORDER: Autonomy[] = ["off", "draft", "auto"];

export const OUTCOME_LABEL: Record<Outcome, string> = {
  sent: "Trả lời",
  draft: "Nháp chờ duyệt",
  handoff: "Chuyển người",
  skipped: "Bỏ qua",
  failed: "Lỗi",
};

export const agentTemplatesQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "agent-templates"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/agent-templates", { params: { path: { chain_id: chainId } } })),
  });

export const agentsQuery = (chainId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "agents"],
    queryFn: async () =>
      unwrap(await api.GET("/api/chains/{chain_id}/agents", { params: { path: { chain_id: chainId } } })),
  });

export const agentQuery = (chainId: string, agentId: string) =>
  queryOptions({
    queryKey: ["chains", chainId, "agents", agentId],
    queryFn: async () =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/agents/{agent_id}", {
          params: { path: { chain_id: chainId, agent_id: agentId } },
        }),
      ),
  });

export const agentRunsQuery = (chainId: string, agentId: string) =>
  infiniteQueryOptions({
    queryKey: ["chains", chainId, "agents", agentId, "runs"],
    initialPageParam: undefined as string | undefined,
    queryFn: async ({ pageParam }) =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/agents/{agent_id}/runs", {
          params: { path: { chain_id: chainId, agent_id: agentId }, query: { before: pageParam } },
        }),
      ),
    getNextPageParam: (last) => last.next_before ?? undefined,
  });

/** Quyền tối thiểu cho công cụ của mẫu (gợi ý sẵn lúc tạo agent). */
export function minimalPermissions(template: AgentTemplate): Permission[] {
  const out: Permission[] = [];
  for (const t of template.tools) {
    if (!t.menu) continue;
    const existing = out.find((p) => p.menu === t.menu);
    if (!existing) out.push({ menu: t.menu, level: t.level });
    else if (t.level === "edit") existing.level = "edit";
  }
  return out;
}

/** Công cụ của mẫu sẽ không dùng được với bộ quyền này (thiếu quyền menu). */
export function missingTools(template: AgentTemplate, permissions: Permission[]) {
  return template.tools.filter((t) => {
    if (!t.menu) return false;
    const level = permissions.find((p) => p.menu === t.menu)?.level;
    return !level || (t.level === "edit" && level !== "edit");
  });
}

/** Nhân cách mặc định khi tạo agent. */
export function defaultPersona(): Persona {
  return { self_name: "em", customer_term: "anh/chị", voice: "", samples: [] };
}

/** Đầu vào phần cài đặt từ agent hiện có. */
export function settingsOf(a: Agent): AgentSettingsInput {
  return {
    display_name: a.display_name,
    persona: a.persona,
    knowledge_folder_ids: a.knowledge_folder_ids,
    autonomy: a.autonomy,
    daily_limit: a.daily_limit ?? null,
    monthly_limit: a.monthly_limit ?? null,
    schedule: a.schedule ?? null,
  };
}

export function accessOf(a: Agent): AgentAccessInput {
  return {
    all_branches: a.all_branches,
    branch_ids: a.branch_ids,
    permissions: a.permissions,
    supervisor_id: a.supervisor_id ?? null,
    autonomy_cap: a.autonomy_cap,
    daily_limit_cap: a.daily_limit_cap ?? null,
    monthly_limit_cap: a.monthly_limit_cap ?? null,
  };
}
