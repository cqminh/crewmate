import { useQuery, useSuspenseQuery } from "@tanstack/react-query";
import { Link, createFileRoute } from "@tanstack/react-router";
import { Bot, Plus } from "lucide-react";
import { errorMessage } from "@/api/client";
import { FormError } from "@/components/auth-layout";
import { ButtonLink } from "@/components/button-link";
import { Badge } from "@/components/ui/badge";
import { PageHeader } from "@/components/page-header";
import { EmptyState, LoadingRows } from "@/components/states";
import { Avatar, AvatarFallback } from "@/components/ui/avatar";
import { Card, CardContent } from "@/components/ui/card";
import { AUTONOMY_LABEL, type Agent, agentsQuery } from "@/lib/agents";
import { AgentStatusBadge } from "@/components/agent-form";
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
    <div className="space-y-6">
      <PageHeader
        title="Agent"
        description="Agent là thành viên của đội ngũ: làm việc theo quyền được cấp, chỉ trả lời theo tri thức được gán."
        actions={
          chain.me.is_owner && (
            <ButtonLink to="/c/$chainId/agents/new" params={{ chainId }}>
              <Plus /> Tạo agent
            </ButtonLink>
          )
        }
      />
      <FormError message={agents.isError ? errorMessage(agents.error) : null} />
      {agents.isPending && <LoadingRows rows={2} className="grid gap-3 lg:grid-cols-2" />}
      {agents.data?.length === 0 && (
        <EmptyState
          icon={Bot}
          title="Chưa có agent nào"
          description={
            chain.me.is_owner
              ? "Tạo agent từ mẫu (vd Trò chuyện: trả lời khách theo tri thức), chạy thử rồi mới bật."
              : "Chủ doanh nghiệp chưa tạo agent nào."
          }
          action={
            chain.me.is_owner && (
              <ButtonLink to="/c/$chainId/agents/new" params={{ chainId }}>
                <Plus /> Tạo agent đầu tiên
              </ButtonLink>
            )
          }
        />
      )}
      <div className="grid gap-3 lg:grid-cols-2">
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
      <Card size="sm" className="h-full transition-colors hover:bg-muted/40">
        <CardContent className="flex items-start gap-4">
          <Avatar className="size-10">
            <AvatarFallback>
              <Bot className="size-5" />
            </AvatarFallback>
          </Avatar>
          <div className="min-w-0 flex-1 space-y-1">
            <p className="flex flex-wrap items-center gap-2 font-medium">
              {a.display_name}
              <Badge variant="outline">{a.template_name}</Badge>
              <AgentStatusBadge status={a.status} />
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
