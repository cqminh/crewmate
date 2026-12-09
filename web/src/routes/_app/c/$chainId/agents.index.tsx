import { useQuery, useSuspenseQuery } from "@tanstack/react-query";
import { Link, createFileRoute } from "@tanstack/react-router";
import { Bot, Plus } from "lucide-react";
import { errorMessage } from "@/api/client";
import { FormError } from "@/components/auth-layout";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { AUTONOMY_LABEL, type Agent, agentsQuery } from "@/lib/agents";
import { chainQuery } from "@/lib/org";

export const Route = createFileRoute("/_app/c/$chainId/agents/")({
  component: AgentsPage,
});

function AgentsPage() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const menu = chain.menus.find((m) => m.key === "agents");
  const agents = useQuery({ ...agentsQuery(chainId), enabled: Boolean(menu) });
  if (!menu) return <p className="text-sm text-muted-foreground">Bạn không có quyền xem Agent.</p>;
  return (
    <div className="max-w-4xl space-y-6">
      <div className="flex flex-wrap items-start gap-4">
        <div className="flex-1 space-y-1">
          <h1 className="text-2xl font-semibold tracking-tight">Agent</h1>
          <p className="text-sm text-muted-foreground">
            Agent là thành viên của đội ngũ: làm việc theo quyền được cấp, chỉ trả lời theo tri thức được gán.
          </p>
        </div>
        {chain.me.is_owner && (
          <Button asChild>
            <Link to="/c/$chainId/agents/new" params={{ chainId }}>
              <Plus /> Tạo agent
            </Link>
          </Button>
        )}
      </div>
      <FormError message={agents.isError ? errorMessage(agents.error) : null} />
      {agents.isPending && <p className="text-sm text-muted-foreground">Đang tải…</p>}
      {agents.data?.length === 0 && (
        <Card>
          <CardHeader>
            <CardTitle className="text-base">Chưa có agent nào</CardTitle>
            <CardDescription>
              {chain.me.is_owner
                ? "Tạo agent từ mẫu (vd Trò chuyện: trả lời khách theo tri thức), chạy thử rồi mới bật."
                : "Chủ chuỗi chưa tạo agent nào."}
            </CardDescription>
          </CardHeader>
        </Card>
      )}
      <div className="grid gap-3">
        {agents.data?.map((a) => (
          <AgentCard key={a.id} chainId={chainId} agent={a} />
        ))}
      </div>
    </div>
  );
}

function AgentCard({ chainId, agent: a }: { chainId: string; agent: Agent }) {
  const unavailable = a.tools.filter((t) => !t.available);
  return (
    <Link to="/c/$chainId/agents/$agentId" params={{ chainId, agentId: a.id }} className="block">
      <Card className="transition-colors hover:bg-muted/40">
        <CardContent className="flex flex-wrap items-start gap-4 py-4">
          <div className="grid size-10 place-items-center rounded-full bg-muted">
            <Bot className="size-5" />
          </div>
          <div className="min-w-0 flex-1 space-y-1">
            <p className="flex flex-wrap items-center gap-2 font-medium">
              {a.display_name}
              <Badge variant="outline">{a.template_name}</Badge>
              {a.status === "active" ? <Badge>Đang bật</Badge> : <Badge variant="secondary">Tạm dừng</Badge>}
              {!a.app_enabled && <Badge variant="destructive">App đang tắt</Badge>}
            </p>
            <p className="text-sm text-muted-foreground">
              {AUTONOMY_LABEL[a.autonomy]} · Phụ trách: {a.supervisor_name ?? "—"}
            </p>
            <p className="text-xs text-muted-foreground">
              Hôm nay {a.replies_today}
              {a.daily_limit ? ` / ${a.daily_limit}` : ""} lượt · Tháng này {a.replies_this_month}
              {a.monthly_limit ? ` / ${a.monthly_limit}` : ""} lượt
              {unavailable.length > 0 && ` · ${unavailable.length} công cụ không dùng được`}
            </p>
          </div>
        </CardContent>
      </Card>
    </Link>
  );
}
