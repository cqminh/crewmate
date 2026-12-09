import { useEffect, useRef, useState } from "react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { Link, createFileRoute, useNavigate } from "@tanstack/react-router";
import { ArrowLeft, Bot, Pause, Play, RotateCcw, Send, Trash2, User } from "lucide-react";
import { ApiError, api, errorMessage, unwrap } from "@/api/client";
import { AccessFields, KnowledgePicker, OperationFields, PersonaFields } from "@/components/agent-form";
import { FormError, FormNotice } from "@/components/auth-layout";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { useWithReauth } from "@/components/reauth";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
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
import { cn } from "cn";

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
  if (agent.isPending) return <p className="text-sm text-muted-foreground">Đang tải…</p>;
  if (agent.isError) {
    const missing = agent.error instanceof ApiError && agent.error.status === 404;
    return (
      <div className="space-y-3">
        <BackLink chainId={chainId} />
        <FormError message={missing ? "Không tìm thấy agent (có thể đã bị xoá)." : errorMessage(agent.error)} />
      </div>
    );
  }
  return <AgentDetail chainId={chainId} agent={agent.data} />;
}

function BackLink({ chainId }: { chainId: string }) {
  return (
    <Link
      to="/c/$chainId/agents"
      params={{ chainId }}
      className="inline-flex items-center gap-1 text-sm text-muted-foreground hover:text-foreground"
    >
      <ArrowLeft className="size-4" /> Agent
    </Link>
  );
}

function AgentDetail({ chainId, agent: a }: { chainId: string; agent: Agent }) {
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const owner = chain.me.is_owner;
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const withReauth = useWithReauth();
  const [tab, setTab] = useState<Tab>(a.can_manage ? "test" : "settings");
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
    onSuccess: refresh,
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
      await refresh();
      void queryClient.invalidateQueries({ queryKey: ["chains", chainId, "members"] });
      void navigate({ to: "/c/$chainId/agents", params: { chainId } });
    },
  });

  return (
    <div className="max-w-4xl space-y-6">
      <div className="space-y-3">
        <BackLink chainId={chainId} />
        <div className="flex flex-wrap items-start gap-4">
          <div className="grid size-12 place-items-center rounded-full bg-muted">
            <Bot className="size-6" />
          </div>
          <div className="min-w-0 flex-1 space-y-1">
            <h1 className="flex flex-wrap items-center gap-2 text-2xl font-semibold tracking-tight">
              {a.display_name}
              {a.status === "active" ? <Badge>Đang bật</Badge> : <Badge variant="secondary">Tạm dừng</Badge>}
            </h1>
            <p className="text-sm text-muted-foreground">
              {a.template_name} · {AUTONOMY_LABEL[a.autonomy]} · Phụ trách: {a.supervisor_name ?? "—"}
            </p>
          </div>
          <div className="flex gap-2">
            {a.can_manage &&
              (a.status === "active" ? (
                <Button variant="outline" disabled={toggle.isPending} onClick={() => toggle.mutate(false)}>
                  <Pause /> Tạm dừng
                </Button>
              ) : (
                <Button disabled={toggle.isPending || !a.app_enabled} onClick={() => toggle.mutate(true)}>
                  <Play /> Bật
                </Button>
              ))}
            {owner && (
              <Button variant="ghost" size="icon" aria-label="Xoá agent" onClick={() => setDeleting(true)}>
                <Trash2 />
              </Button>
            )}
          </div>
        </div>
        {!a.app_enabled && (
          <FormError message="App của mẫu agent này đang tắt: agent tạm dừng tới khi bật lại app (Danh mục app)." />
        )}
        <FormError message={toggle.isError ? errorMessage(toggle.error) : null} />
        <FormError message={remove.isError ? errorMessage(remove.error) : null} />
      </div>

      <div role="tablist" className="flex flex-wrap gap-1 border-b">
        {TABS.filter((t) => t !== "test" || a.can_manage).map((t) => (
          <button
            key={t}
            type="button"
            role="tab"
            aria-selected={tab === t}
            onClick={() => setTab(t)}
            className={cn(
              "-mb-px border-b-2 px-3 py-2 text-sm",
              tab === t
                ? "border-primary font-medium text-foreground"
                : "border-transparent text-muted-foreground hover:text-foreground",
            )}
          >
            {TAB_LABEL[t]}
          </button>
        ))}
      </div>

      {tab === "test" && <TestChat chainId={chainId} agent={a} />}
      {tab === "settings" && <SettingsTab chainId={chainId} agent={a} owner={owner} />}
      {tab === "access" && <AccessTab chainId={chainId} agent={a} owner={owner} />}
      {tab === "sources" && <SourcesTab agent={a} />}
      {tab === "runs" && <RunsTab chainId={chainId} agentId={a.id} />}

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
  useEffect(() => bottom.current?.scrollIntoView({ block: "nearest" }), [items]);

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
      <CardHeader className="flex flex-row items-start gap-4">
        <div className="flex-1 space-y-1.5">
          <CardTitle className="text-base">Chạy thử</CardTitle>
          <CardDescription>
            Gõ như khách. Dùng dữ liệu thật của chuỗi nhưng không lưu gì, không gửi gì ra ngoài. Có tính vào mức dùng
            AI (ghi riêng "chạy thử"), không tính vào hạn mức của agent.
          </CardDescription>
        </div>
        <Button variant="outline" size="sm" disabled={items.length === 0} onClick={() => setItems([])}>
          <RotateCcw /> Làm lại
        </Button>
      </CardHeader>
      <CardContent className="space-y-4">
        {unavailable.length > 0 && (
          <FormNotice
            message={`Công cụ không dùng được: ${unavailable.map((t) => `${t.label} (${t.reason ?? ""})`).join(", ")}`}
          />
        )}
        <div className="max-h-[32rem] min-h-40 space-y-3 overflow-y-auto rounded-md border bg-muted/30 p-3">
          {items.length === 0 && (
            <p className="py-8 text-center text-sm text-muted-foreground">Gửi 1 tin như khách để bắt đầu.</p>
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
          {send.isPending && <p className="text-sm text-muted-foreground">{a.display_name} đang soạn…</p>}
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
          <Button type="submit" disabled={send.isPending || !message.trim()}>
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
          <p className="whitespace-pre-line rounded-lg border bg-background px-3 py-2 text-sm">{run.reply}</p>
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
    <details className="text-xs text-muted-foreground">
      <summary className="flex cursor-pointer flex-wrap items-center gap-2">
        <Badge variant={OUTCOME_VARIANT[run.outcome]}>{OUTCOME_LABEL[run.outcome]}</Badge>
        {run.reply && run.reason && <span>{run.reason}</span>}
        <span>
          {formatNumber(run.tokens_in)} + {formatNumber(run.tokens_out)} token · {(run.elapsed_ms / 1000).toFixed(1)}s
        </span>
        <span>Xem các bước</span>
      </summary>
      <ol className="mt-2 space-y-1.5 border-l pl-3">
        {run.steps.length === 0 && <li>Không có bước nào (không gọi AI).</li>}
        {run.steps.map((s, i) => (
          <li key={i}>
            {s.type === "knowledge" &&
              (s.hits.length === 0 ? (
                <span>Tri thức: không tìm thấy đoạn nào liên quan.</span>
              ) : (
                <span>
                  Tri thức dùng: {s.hits.map((h) => h.heading).join(" · ")}
                </span>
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
    </details>
  );
}

// ---------- Cài đặt ----------

function SettingsTab({ chainId, agent: a, owner }: { chainId: string; agent: Agent; owner: boolean }) {
  const queryClient = useQueryClient();
  const folders = useQuery(foldersQuery(chainId));
  const [value, setValue] = useState<AgentSettingsInput>(() => settingsOf(a));
  const [saved, setSaved] = useState(false);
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
      setSaved(true);
    },
  });
  return (
    <form
      className="space-y-6"
      onSubmit={(e) => {
        e.preventDefault();
        setSaved(false);
        save.mutate();
      }}
    >
      {disabled && (
        <FormNotice message="Chỉ chủ chuỗi hoặc người phụ trách agent (có quyền sửa menu Agent) sửa được." />
      )}
      <Card>
        <CardHeader>
          <CardTitle className="text-base">Nhân cách</CardTitle>
        </CardHeader>
        <CardContent>
          <PersonaFields value={value} onChange={setValue} disabled={disabled} />
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle className="text-base">Tri thức</CardTitle>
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
          <CardTitle className="text-base">Vận hành</CardTitle>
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
      {saved && <FormNotice message="Đã lưu." />}
      {!disabled && (
        <Button type="submit" disabled={save.isPending}>
          {save.isPending ? "Đang lưu…" : "Lưu cài đặt"}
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
  const [saved, setSaved] = useState(false);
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
      setSaved(true);
    },
  });

  const tools = (
    <Card>
      <CardHeader>
        <CardTitle className="text-base">Công cụ</CardTitle>
        <CardDescription>Công cụ của mẫu ∩ app đang bật ∩ quyền của agent. Tính lại ở mỗi lượt chạy.</CardDescription>
      </CardHeader>
      <CardContent>
        <ul className="divide-y text-sm">
          {a.tools.map((t) => (
            <li key={t.key} className="flex flex-wrap items-center gap-2 py-2">
              <span className="flex-1">{t.label}</span>
              {t.available ? (
                <Badge>Dùng được</Badge>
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
        <FormNotice message="Chỉ chủ chuỗi đổi được quyền, phạm vi, người phụ trách của agent." />
        {tools}
      </div>
    );
  }
  return (
    <form
      className="space-y-6"
      onSubmit={(e) => {
        e.preventDefault();
        setSaved(false);
        save.mutate();
      }}
    >
      {tools}
      <Card>
        <CardHeader>
          <CardTitle className="text-base">Quyền và người phụ trách</CardTitle>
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
      {saved && <FormNotice message="Đã lưu. Có hiệu lực từ lượt chạy tiếp theo." />}
      <Button type="submit" disabled={save.isPending}>
        {save.isPending ? "Đang lưu…" : "Lưu quyền"}
      </Button>
    </form>
  );
}

// ---------- Nguồn việc ----------

function SourcesTab({ agent: a }: { agent: Agent }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle className="text-base">Nguồn việc</CardTitle>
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
            Chuỗi chưa kết nối kênh nào, nên agent hiện chỉ nhận việc từ Chạy thử. Khi có kênh (Facebook, Zalo…),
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
        <CardTitle className="text-base">Nhật ký agent</CardTitle>
        <CardDescription>Mọi lượt chạy, mới nhất trước: đầu vào, các bước, câu trả lời, token.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        {runs.isPending && <p className="text-sm text-muted-foreground">Đang tải…</p>}
        <FormError message={runs.isError ? errorMessage(runs.error) : null} />
        {runs.data && all.length === 0 && <p className="text-sm text-muted-foreground">Chưa có lượt chạy nào.</p>}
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
