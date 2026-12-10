import { useEffect, useRef, useState } from "react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { Link, createFileRoute, useNavigate } from "@tanstack/react-router";
import { Bot, ChevronDown, MoreHorizontal, Pause, Play, RotateCcw, Send, Trash2, User } from "lucide-react";
import { toast } from "sonner";
import { ApiError, api, errorMessage, unwrap } from "@/api/client";
import {
  AccessFields,
  AgentStatusBadge,
  KnowledgePicker,
  OperationFields,
  PersonaFields,
} from "@/components/agent-form";
import { FormError, FormNotice } from "@/components/auth-layout";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { useWithReauth } from "@/components/reauth";
import { EmptyState, LoadingRows } from "@/components/states";
import { Avatar, AvatarFallback } from "@/components/ui/avatar";
import { Badge } from "@/components/ui/badge";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from "@/components/ui/breadcrumb";
import { Button } from "@/components/ui/button";
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Spinner } from "@/components/ui/spinner";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import {
  AUTONOMY_LABEL,
  OUTCOME_LABEL,
  type Agent,
  type AgentAccessInput,
  type AgentSettingsInput,
  type Outcome,
  type Run,
  type Turn,
  accessOf,
  agentQuery,
  agentRunsQuery,
  agentTemplatesQuery,
  settingsOf,
} from "@/lib/agents";
import { formatDateTime, formatNumber } from "@/lib/audit";
import { foldersQuery } from "@/lib/knowledge";
import { branchesQuery, chainQuery, membersQuery } from "@/lib/org";

export const Route = createFileRoute("/_app/c/$chainId/agents/$agentId")({
  component: AgentPage,
});

const TABS = ["test", "settings", "access", "sources", "runs"] as const;
type Tab = (typeof TABS)[number];
const TAB_LABEL: Record<Tab, string> = {
  test: "Chạy thử",
  settings: "Cài đặt",
  access: "Quyền",
  sources: "Nguồn việc",
  runs: "Nhật ký",
};

function AgentPage() {
  const { chainId, agentId } = Route.useParams();
  const agent = useQuery(agentQuery(chainId, agentId));
  if (agent.isPending) return <LoadingRows rows={4} />;
  if (agent.isError) {
    const missing = agent.error instanceof ApiError && agent.error.status === 404;
    return (
      <div className="space-y-3">
        <Crumbs chainId={chainId} />
        <FormError message={missing ? "Không tìm thấy agent (có thể đã bị xoá)." : errorMessage(agent.error)} />
      </div>
    );
  }
  return <AgentDetail chainId={chainId} agent={agent.data} />;
}

function Crumbs({ chainId, name }: { chainId: string; name?: string }) {
  return (
    <Breadcrumb>
      <BreadcrumbList>
        <BreadcrumbItem>
          <BreadcrumbLink render={<Link to="/c/$chainId/agents" params={{ chainId }} />}>Agent</BreadcrumbLink>
        </BreadcrumbItem>
        {name && (
          <>
            <BreadcrumbSeparator />
            <BreadcrumbItem>
              <BreadcrumbPage>{name}</BreadcrumbPage>
            </BreadcrumbItem>
          </>
        )}
      </BreadcrumbList>
    </Breadcrumb>
  );
}

function AgentDetail({ chainId, agent: a }: { chainId: string; agent: Agent }) {
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const owner = chain.me.is_owner;
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const withReauth = useWithReauth();
  const [tab, setTab] = useState<Tab>(a.can_manage ? "test" : "settings");
  const tabs = TABS.filter((t) => t !== "test" || a.can_manage);
  const [deleting, setDeleting] = useState(false);
  const refresh = () => queryClient.invalidateQueries({ queryKey: ["chains", chainId, "agents"] });

  const toggle = useMutation({
    mutationFn: async (on: boolean) =>
      unwrap(
        on
          ? await api.POST("/api/chains/{chain_id}/agents/{agent_id}/enable", {
              params: { path: { chain_id: chainId, agent_id: a.id } },
            })
          : await api.POST("/api/chains/{chain_id}/agents/{agent_id}/pause", {
              params: { path: { chain_id: chainId, agent_id: a.id } },
            }),
      ),
    onSuccess: (_, on) => {
      toast.success(on ? `Đã bật ${a.display_name}` : `Đã tạm dừng ${a.display_name}`);
      return refresh();
    },
    onError: (err) => toast.error(errorMessage(err)),
  });
  const remove = useMutation({
    mutationFn: () =>
      withReauth(async () =>
        unwrap(
          await api.DELETE("/api/chains/{chain_id}/agents/{agent_id}", {
            params: { path: { chain_id: chainId, agent_id: a.id } },
          }),
        ),
      ),
    onSuccess: async () => {
      toast.success(`Đã xoá agent ${a.display_name}`);
      await refresh();
      void queryClient.invalidateQueries({ queryKey: ["chains", chainId, "members"] });
      void navigate({ to: "/c/$chainId/agents", params: { chainId } });
    },
  });

  return (
    <div className="space-y-6">
      <div className="space-y-4">
        <Crumbs chainId={chainId} name={a.display_name} />
        <div className="flex flex-wrap items-start gap-4">
          <Avatar className="size-12">
            <AvatarFallback>
              <Bot className="size-6" />
            </AvatarFallback>
          </Avatar>
          <div className="min-w-0 flex-1 space-y-1">
            <h1 className="flex flex-wrap items-center gap-2 text-2xl font-semibold tracking-tight">
              {a.display_name}
              <AgentStatusBadge status={a.status} />
            </h1>
            <p className="text-sm text-muted-foreground">
              {a.template_name} · {AUTONOMY_LABEL[a.autonomy]} · Phụ trách: {a.supervisor_name ?? "—"}
            </p>
          </div>
          <div className="flex gap-2">
            {a.can_manage &&
              (a.status === "active" ? (
                <Button variant="outline" disabled={toggle.isPending} onClick={() => toggle.mutate(false)}>
                  {toggle.isPending ? <Spinner /> : <Pause />} Tạm dừng
                </Button>
              ) : (
                <Button disabled={toggle.isPending || !a.app_enabled} onClick={() => toggle.mutate(true)}>
                  {toggle.isPending ? <Spinner /> : <Play />} Bật
                </Button>
              ))}
            {owner && (
              <DropdownMenu>
                <DropdownMenuTrigger render={<Button variant="outline" size="icon" aria-label="Thêm" />}>
                  <MoreHorizontal />
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                  <DropdownMenuItem variant="destructive" onClick={() => setDeleting(true)}>
                    <Trash2 /> Xoá agent
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            )}
          </div>
        </div>
        {!a.app_enabled && (
          <FormError message="App của mẫu agent này đang tắt: agent tạm dừng tới khi bật lại app (Danh mục app)." />
        )}
        <FormError message={remove.isError ? errorMessage(remove.error) : null} />
      </div>

      <Tabs value={tab} onValueChange={(v) => setTab(v as Tab)}>
        <TabsList variant="line">
          {tabs.map((t) => (
            <TabsTrigger key={t} value={t}>
              {TAB_LABEL[t]}
            </TabsTrigger>
          ))}
        </TabsList>
        <TabsContent value="test" className="pt-4">
          <TestChat chainId={chainId} agent={a} />
        </TabsContent>
        <TabsContent value="settings" className="pt-4">
          <SettingsTab chainId={chainId} agent={a} owner={owner} />
        </TabsContent>
        <TabsContent value="access" className="pt-4">
          <AccessTab chainId={chainId} agent={a} owner={owner} />
        </TabsContent>
        <TabsContent value="sources" className="pt-4">
          <SourcesTab agent={a} />
        </TabsContent>
        <TabsContent value="runs" className="pt-4">
          <RunsTab chainId={chainId} agentId={a.id} />
        </TabsContent>
      </Tabs>

      <ConfirmDialog
        open={deleting}
        title={`Xoá agent ${a.display_name}?`}
        description="Agent ngừng làm việc ngay và rời khỏi đội ngũ. Nhật ký các lượt chạy vẫn giữ."
        confirmLabel="Xoá agent"
        destructive
        onCancel={() => setDeleting(false)}
        onConfirm={() => {
          setDeleting(false);
          remove.mutate();
        }}
      />
    </div>
  );
}

// ---------- Chạy thử ----------

type ChatItem = { role: "customer"; content: string } | { role: "agent"; run: Run };

function TestChat({ chainId, agent: a }: { chainId: string; agent: Agent }) {
  const queryClient = useQueryClient();
  const [items, setItems] = useState<ChatItem[]>([]);
  const [message, setMessage] = useState("");
  const bottom = useRef<HTMLDivElement>(null);
  useEffect(() => {
    bottom.current?.scrollIntoView({ block: "nearest" });
  }, [items]);

  const send = useMutation({
    mutationFn: async (text: string) => {
      // Lịch sử gửi lên: tin khách + câu agent đã trả lời (bỏ lượt không có câu trả lời).
      const history: Turn[] = items.flatMap((it): Turn[] => {
        if (it.role === "customer") return [{ role: "customer", content: it.content }];
        return it.run.reply ? [{ role: "agent", content: it.run.reply }] : [];
      });
      return unwrap(
        await api.POST("/api/chains/{chain_id}/agents/{agent_id}/test", {
          params: { path: { chain_id: chainId, agent_id: a.id } },
          body: { history: history.slice(-20), message: text },
        }),
      );
    },
    onMutate: (text) => {
      setItems((xs) => [...xs, { role: "customer", content: text }]);
      setMessage("");
    },
    onSuccess: (run) => {
      setItems((xs) => [...xs, { role: "agent", run }]);
      void queryClient.invalidateQueries({ queryKey: ["chains", chainId, "agents", a.id, "runs"] });
    },
  });

  const unavailable = a.tools.filter((t) => !t.available);
  return (
    <Card>
      <CardHeader>
        <CardTitle>Chạy thử</CardTitle>
        <CardDescription>
          Gõ như khách. Dùng dữ liệu thật của doanh nghiệp nhưng không lưu gì, không gửi gì ra ngoài. Có tính vào mức
          dùng AI (ghi riêng "chạy thử"), không tính vào hạn mức của agent.
        </CardDescription>
        <CardAction>
          <Button variant="outline" size="sm" disabled={items.length === 0} onClick={() => setItems([])}>
            <RotateCcw /> Làm lại
          </Button>
        </CardAction>
      </CardHeader>
      <CardContent className="space-y-4">
        {unavailable.length > 0 && (
          <FormNotice
            message={`Công cụ không dùng được: ${unavailable.map((t) => `${t.label} (${t.reason ?? ""})`).join(", ")}`}
          />
        )}
        <div className="max-h-[32rem] min-h-48 space-y-3 overflow-y-auto rounded-lg border bg-muted/30 p-3">
          {items.length === 0 && (
            <EmptyState
              icon={Bot}
              className="border-0"
              title={`Trò chuyện thử với ${a.display_name}`}
              description="Gửi 1 tin như khách để bắt đầu."
            />
          )}
          {items.map((it, i) =>
            it.role === "customer" ? (
              <div key={i} className="flex justify-end">
                <p className="max-w-[80%] whitespace-pre-line rounded-lg bg-primary px-3 py-2 text-sm text-primary-foreground">
                  {it.content}
                </p>
              </div>
            ) : (
              <AgentTurn key={i} run={it.run} />
            ),
          )}
          {send.isPending && (
            <p className="flex items-center gap-2 text-sm text-muted-foreground">
              <Spinner /> {a.display_name} đang soạn…
            </p>
          )}
          <div ref={bottom} />
        </div>
        <FormError message={send.isError ? errorMessage(send.error) : null} />
        <form
          className="flex items-end gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            if (message.trim()) send.mutate(message.trim());
          }}
        >
          <Textarea
            rows={2}
            maxLength={2000}
            value={message}
            placeholder="VD: Shop mở cửa tới mấy giờ?"
            aria-label="Tin nhắn thử"
            onChange={(e) => setMessage(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                if (message.trim() && !send.isPending) send.mutate(message.trim());
              }
            }}
          />
          <Button type="submit" size="lg" disabled={send.isPending || !message.trim()}>
            <Send /> Gửi
          </Button>
        </form>
      </CardContent>
    </Card>
  );
}

const OUTCOME_VARIANT: Record<Outcome, "default" | "secondary" | "destructive" | "outline"> = {
  sent: "default",
  draft: "outline",
  handoff: "secondary",
  skipped: "secondary",
  failed: "destructive",
};

function AgentTurn({ run }: { run: Run }) {
  return (
    <div className="flex justify-start">
      <div className="max-w-[85%] space-y-1">
        {run.reply ? (
          <p className="whitespace-pre-line rounded-lg border bg-background px-3 py-2 text-sm shadow-xs">{run.reply}</p>
        ) : (
          <p className="rounded-lg border border-dashed bg-background px-3 py-2 text-sm text-muted-foreground">
            (Không trả lời) {run.reason}
          </p>
        )}
        <RunMeta run={run} />
      </div>
    </div>
  );
}

function RunMeta({ run }: { run: Run }) {
  return (
    <Collapsible className="text-xs text-muted-foreground">
      <div className="flex flex-wrap items-center gap-2">
        <Badge variant={OUTCOME_VARIANT[run.outcome]}>{OUTCOME_LABEL[run.outcome]}</Badge>
        {run.reply && run.reason && <span>{run.reason}</span>}
        <span>
          {formatNumber(run.tokens_in)} + {formatNumber(run.tokens_out)} token · {(run.elapsed_ms / 1000).toFixed(1)}s
        </span>
        <CollapsibleTrigger render={<Button variant="ghost" size="xs" className="group text-muted-foreground" />}>
          Các bước <ChevronDown className="transition-transform group-data-panel-open:rotate-180" />
        </CollapsibleTrigger>
      </div>
      <CollapsibleContent>
        <ol className="mt-2 space-y-1.5 border-l pl-3">
          {run.steps.length === 0 && <li>Không có bước nào (không gọi AI).</li>}
          {run.steps.map((s, i) => (
            <li key={i}>
              {s.type === "knowledge" &&
                (s.hits.length === 0 ? (
                  <span>Tri thức: không tìm thấy đoạn nào liên quan.</span>
                ) : (
                  <span>Tri thức dùng: {s.hits.map((h) => h.heading).join(" · ")}</span>
                ))}
              {s.type === "llm" && (
                <span>
                  Gọi AI ({formatNumber(s.tokens_in)} + {formatNumber(s.tokens_out)} token, {s.elapsed_ms} ms)
                  {s.tool_calls.length > 0 ? ` → muốn dùng: ${s.tool_calls.join(", ")}` : " → soạn câu trả lời"}
                </span>
              )}
              {s.type === "tool" && (
                <div>
                  <span>
                    Công cụ <code>{s.name}</code>({JSON.stringify(s.arguments)})
                  </span>
                  <pre className="mt-1 max-h-40 overflow-auto whitespace-pre-wrap rounded bg-muted p-2 text-[11px]">
                    {JSON.stringify(s.result, null, 2)}
                  </pre>
                </div>
              )}
            </li>
          ))}
          {run.model && <li>Model: {run.model}</li>}
        </ol>
      </CollapsibleContent>
    </Collapsible>
  );
}

// ---------- Cài đặt ----------

function SettingsTab({ chainId, agent: a, owner }: { chainId: string; agent: Agent; owner: boolean }) {
  const queryClient = useQueryClient();
  const folders = useQuery(foldersQuery(chainId));
  const [value, setValue] = useState<AgentSettingsInput>(() => settingsOf(a));
  const disabled = !a.can_manage;
  const save = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.PATCH("/api/chains/{chain_id}/agents/{agent_id}", {
          params: { path: { chain_id: chainId, agent_id: a.id } },
          body: {
            ...value,
            persona: { ...value.persona, samples: (value.persona.samples ?? []).filter((s) => s.trim()) },
          },
        }),
      ),
    onSuccess: (agent) => {
      queryClient.setQueryData(agentQuery(chainId, a.id).queryKey, agent);
      void queryClient.invalidateQueries({ queryKey: ["chains", chainId, "agents"] });
      setValue(settingsOf(agent));
      toast.success("Đã lưu cài đặt");
    },
  });
  return (
    <form
      className="space-y-6"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate();
      }}
    >
      {disabled && (
        <FormNotice message="Chỉ chủ doanh nghiệp hoặc người phụ trách agent (có quyền sửa menu Agent) sửa được." />
      )}
      <Card>
        <CardHeader>
          <CardTitle>Nhân cách</CardTitle>
        </CardHeader>
        <CardContent>
          <PersonaFields value={value} onChange={setValue} disabled={disabled} />
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Tri thức</CardTitle>
          <CardDescription>Thư mục agent được đọc (agent cần quyền xem menu Tri thức).</CardDescription>
        </CardHeader>
        <CardContent>
          <KnowledgePicker
            folders={folders.data ?? []}
            value={value.knowledge_folder_ids ?? []}
            disabled={disabled}
            onChange={(knowledge_folder_ids) => setValue({ ...value, knowledge_folder_ids })}
          />
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Vận hành</CardTitle>
          <CardDescription>
            Hôm nay {a.replies_today} lượt · Tháng này {a.replies_this_month} lượt (không gồm chạy thử).
          </CardDescription>
        </CardHeader>
        <CardContent>
          <OperationFields
            value={value}
            onChange={setValue}
            disabled={disabled}
            caps={
              owner
                ? undefined
                : { autonomy: a.autonomy_cap, daily: a.daily_limit_cap ?? null, monthly: a.monthly_limit_cap ?? null }
            }
          />
        </CardContent>
      </Card>
      <FormError message={save.isError ? errorMessage(save.error) : null} />
      {!disabled && (
        <Button type="submit" disabled={save.isPending}>
          {save.isPending && <Spinner />} Lưu cài đặt
        </Button>
      )}
    </form>
  );
}

// ---------- Quyền ----------

function AccessTab({ chainId, agent: a, owner }: { chainId: string; agent: Agent; owner: boolean }) {
  const queryClient = useQueryClient();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const branches = useQuery(branchesQuery(chainId));
  const members = useQuery({ ...membersQuery(chainId), enabled: owner });
  const templates = useQuery(agentTemplatesQuery(chainId));
  const [value, setValue] = useState<AgentAccessInput>(() => accessOf(a));
  const save = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.PUT("/api/chains/{chain_id}/agents/{agent_id}/access", {
          params: { path: { chain_id: chainId, agent_id: a.id } },
          body: value,
        }),
      ),
    onSuccess: (agent) => {
      queryClient.setQueryData(agentQuery(chainId, a.id).queryKey, agent);
      void queryClient.invalidateQueries({ queryKey: ["chains", chainId, "agents"] });
      setValue(accessOf(agent));
      toast.success("Đã lưu quyền. Có hiệu lực từ lượt chạy tiếp theo.");
    },
  });

  const tools = (
    <Card>
      <CardHeader>
        <CardTitle>Công cụ</CardTitle>
        <CardDescription>Công cụ của mẫu ∩ app đang bật ∩ quyền của agent. Tính lại ở mỗi lượt chạy.</CardDescription>
      </CardHeader>
      <CardContent>
        <ul className="divide-y text-sm">
          {a.tools.map((t) => (
            <li key={t.key} className="flex flex-wrap items-center gap-2 py-2">
              <span className="flex-1">{t.label}</span>
              {t.available ? (
                <Badge variant="secondary">Dùng được</Badge>
              ) : (
                <span className="text-xs text-muted-foreground">{t.reason}</span>
              )}
            </li>
          ))}
        </ul>
      </CardContent>
    </Card>
  );

  if (!owner) {
    return (
      <div className="space-y-6">
        <FormNotice message="Chỉ chủ doanh nghiệp đổi được quyền, phạm vi, người phụ trách của agent." />
        {tools}
      </div>
    );
  }
  return (
    <form
      className="space-y-6"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate();
      }}
    >
      {tools}
      <Card>
        <CardHeader>
          <CardTitle>Quyền và người phụ trách</CardTitle>
        </CardHeader>
        <CardContent>
          <AccessFields
            value={value}
            onChange={setValue}
            branches={branches.data ?? []}
            menus={chain.menus}
            members={members.data ?? []}
            template={templates.data?.find((t) => t.key === a.template_key)}
          />
        </CardContent>
      </Card>
      <FormError message={save.isError ? errorMessage(save.error) : null} />
      <Button type="submit" disabled={save.isPending}>
        {save.isPending && <Spinner />} Lưu quyền
      </Button>
    </form>
  );
}

// ---------- Nguồn việc ----------

function SourcesTab({ agent: a }: { agent: Agent }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Nguồn việc</CardTitle>
        <CardDescription>Mỗi nguồn (vd 1 Page) chỉ do 1 agent phụ trách.</CardDescription>
      </CardHeader>
      <CardContent className="text-sm">
        {a.sources.length > 0 ? (
          <ul className="list-inside list-disc">
            {a.sources.map((s) => (
              <li key={s}>{s}</li>
            ))}
          </ul>
        ) : (
          <p className="text-muted-foreground">
            Doanh nghiệp chưa kết nối kênh nào, nên agent hiện chỉ nhận việc từ Chạy thử. Khi có kênh (Facebook, Zalo…),
            chọn nguồn ở đây.
          </p>
        )}
      </CardContent>
    </Card>
  );
}

// ---------- Nhật ký ----------

function RunsTab({ chainId, agentId }: { chainId: string; agentId: string }) {
  const runs = useInfiniteQuery(agentRunsQuery(chainId, agentId));
  const all = runs.data?.pages.flatMap((p) => p.runs) ?? [];
  return (
    <Card>
      <CardHeader>
        <CardTitle>Nhật ký agent</CardTitle>
        <CardDescription>Mọi lượt chạy, mới nhất trước: đầu vào, các bước, câu trả lời, token.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        {runs.isPending && <LoadingRows />}
        <FormError message={runs.isError ? errorMessage(runs.error) : null} />
        {runs.data && all.length === 0 && (
          <EmptyState title="Chưa có lượt chạy nào" description="Lượt Chạy thử và lượt làm việc thật đều ghi ở đây." />
        )}
        <ul className="divide-y">
          {all.map((r) => (
            <li key={r.id} className="space-y-1.5 py-3 text-sm">
              <p className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                <span>{formatDateTime(r.created_at)}</span>
                {r.is_test ? (
                  <Badge variant="outline">Chạy thử{r.run_by_name ? ` · ${r.run_by_name}` : ""}</Badge>
                ) : (
                  <Badge variant="outline">{r.source_key}</Badge>
                )}
              </p>
              <p className="flex items-start gap-2">
                <User className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                <span className="whitespace-pre-line">{r.input.message}</span>
              </p>
              <p className="flex items-start gap-2">
                <Bot className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                <span className="whitespace-pre-line">
                  {r.reply ?? <span className="text-muted-foreground">(Không trả lời) {r.reason}</span>}
                </span>
              </p>
              <RunMeta run={r} />
            </li>
          ))}
        </ul>
        {runs.hasNextPage && (
          <Button variant="outline" size="sm" disabled={runs.isFetchingNextPage} onClick={() => runs.fetchNextPage()}>
            Xem thêm
          </Button>
        )}
      </CardContent>
    </Card>
  );
}
