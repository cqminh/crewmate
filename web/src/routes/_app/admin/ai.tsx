import { Outlet, createFileRoute, useLocation, useNavigate } from "@tanstack/react-router";
import { PageHeader } from "@/components/page-header";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";

export const Route = createFileRoute("/_app/admin/ai")({
  component: AiLayout,
});

const TABS = [
  { to: "/admin/ai/usage", label: "Báo cáo sử dụng" },
  { to: "/admin/ai/keys", label: "Quản lý API key" },
  { to: "/admin/ai/settings", label: "Cài đặt chung" },
] as const;

function AiLayout() {
  const { pathname } = useLocation();
  const navigate = useNavigate();
  const current = TABS.find((t) => pathname.startsWith(t.to))?.to ?? TABS[0].to;
  return (
    <div className="space-y-6">
      <PageHeader title="Quản trị AI của hệ thống" />
      <Tabs value={current} onValueChange={(v) => navigate({ to: v as (typeof TABS)[number]["to"] })}>
        <TabsList variant="line">
          {TABS.map((t) => (
            <TabsTrigger key={t.to} value={t.to}>
              {t.label}
            </TabsTrigger>
          ))}
        </TabsList>
      </Tabs>
      <Outlet />
    </div>
  );
}
