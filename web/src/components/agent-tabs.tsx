import { useSuspenseQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { PageHeader } from "@/components/page-header";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { chainQuery } from "@/lib/org";

const TABS = [
  { key: "agents", label: "Agent", to: "/c/$chainId/agents" },
  { key: "knowledge", label: "Tri thức", to: "/c/$chainId/knowledge" },
  { key: "ai-key", label: "Key AI riêng", to: "/c/$chainId/ai-key" },
] as const;

/** Đầu trang chung của mục Agent: tiêu đề + tab Agent / Tri thức / Key AI riêng (tab hiện theo quyền). */
export function AgentSectionHeader(props: {
  chainId: string;
  current: (typeof TABS)[number]["key"];
  actions?: ReactNode;
}) {
  const navigate = useNavigate();
  const { data: chain } = useSuspenseQuery(chainQuery(props.chainId));
  // Key AI riêng: chỉ chủ doanh nghiệp (không phải menu phân quyền).
  const tabs = TABS.filter((t) => (t.key === "ai-key" ? chain.me.is_owner : chain.menus.some((m) => m.key === t.key)));
  return (
    <div className="space-y-4">
      <PageHeader title="Agent" actions={props.actions} />
      {tabs.length > 1 && (
        <Tabs
          value={props.current}
          onValueChange={(v) => {
            const tab = tabs.find((t) => t.key === v);
            if (tab) navigate({ to: tab.to, params: { chainId: props.chainId } });
          }}
        >
          <TabsList variant="line">
            {tabs.map((t) => (
              <TabsTrigger key={t.key} value={t.key}>
                {t.label}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
      )}
    </div>
  );
}
