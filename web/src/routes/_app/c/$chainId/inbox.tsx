import { useEffect, useRef, useState } from "react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute, useNavigate } from "@tanstack/react-router";
import {
  AlertTriangle,
  ArrowLeft,
  Bot,
  CheckCheck,
  ClipboardList,
  Inbox,
  MessageSquare,
  Plus,
  RotateCcw,
  Send,
  UserRoundPlus,
} from "lucide-react";
import { toast } from "sonner";
import { api, ensureOk, errorMessage, unwrap } from "@/api/client";
import { Field, FormError } from "@/components/auth-layout";
import { ButtonLink } from "@/components/button-link";
import { PageHeader } from "@/components/page-header";
import { SimpleSelect } from "@/components/simple-select";
import { EmptyState, LoadingRows } from "@/components/states";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  FieldContent,
  FieldDescription,
  FieldLabel,
  FieldLegend,
  FieldSet,
  FieldTitle,
  Field as UiField,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import { Spinner } from "@/components/ui/spinner";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import { formatDateTime } from "@/lib/audit";
import { chainQuery } from "@/lib/org";
import {
  KIND_LABEL,
  PRIORITY_LABEL,
  type ThreadKind,
  type ThreadPriority,
  type ThreadStatus,
  type ThreadSummary,
  invalidateThreads,
  recipientsQuery,
  threadQuery,
  threadsQuery,
} from "@/lib/threads";
import { cn } from "@/lib/utils";

type Search = { t?: string; status?: ThreadStatus };

/** Hộp thư nội bộ: chỉ luồng mình tham gia (chủ doanh nghiệp cũng vậy). */
export const Route = createFileRoute("/_app/c/$chainId/inbox")({
  validateSearch: (s: Record<string, unknown>): Search => ({
    t: typeof s.t === "string" ? s.t : undefined,
    status: s.status === "done" ? "done" : undefined,
  }),
  component: InboxPage,
});

const KIND_ICON = { message: MessageSquare, task: ClipboardList, alert: AlertTriangle } as const;

function InboxPage() {
  const { chainId } = Route.useParams();
  const { t: selected, status = "open" } = Route.useSearch();
  const navigate = useNavigate({ from: Route.fullPath });
  const [composing, setComposing] = useState(false);

  const open = (t?: string) => navigate({ search: (s) => ({ ...s, t }) });

  return (
    <div className="space-y-4">
      <PageHeader
        title="Hộp thư nội bộ"
        actions={
          <Button onClick={() => setComposing(true)}>
            <Plus /> Soạn mới
          </Button>
        }
      />
      <div className="grid gap-4 lg:grid-cols-[22rem_minmax(0,1fr)]">
        <div className={cn(selected && "hidden lg:block")}>
          <ThreadList
            chainId={chainId}
            status={status}
            selected={selected}
            onStatus={(s) => navigate({ search: { status: s === "open" ? undefined : s } })}
            onOpen={open}
          />
        </div>
        <div className={cn(!selected && "hidden lg:block")}>
          {selected ? (
            <ThreadView key={selected} chainId={chainId} threadId={selected} onBack={() => open(undefined)} />
          ) : (
            <EmptyState icon={Inbox} title="Chọn 1 luồng để xem" className="h-full min-h-64 border border-dashed" />
          )}
        </div>
      </div>
      <NewThreadDialog
        chainId={chainId}
        open={composing}
        onClose={() => setComposing(false)}
        onCreated={(id) => {
          setComposing(false);
          navigate({ search: { t: id } });
        }}
      />
    </div>
  );
}

// ---------- Danh sách ----------

function ThreadList(props: {
  chainId: string;
  status: ThreadStatus;
  selected?: string;
  onStatus: (s: ThreadStatus) => void;
  onOpen: (id: string) => void;
}) {
  const list = useInfiniteQuery(threadsQuery(props.chainId, props.status));
  const threads = list.data?.pages.flat() ?? [];
  return (
    <Card className="gap-0 py-0">
      <Tabs value={props.status} onValueChange={(v) => props.onStatus(v as ThreadStatus)} className="px-3 pt-2">
        <TabsList variant="line">
          <TabsTrigger value="open">Đang mở</TabsTrigger>
          <TabsTrigger value="done">Đã xong</TabsTrigger>
        </TabsList>
      </Tabs>
      <div className="divide-y border-t">
        {list.isPending && <LoadingRows rows={4} className="grid gap-2 p-3" />}
        <FormError message={list.isError ? errorMessage(list.error) : null} />
        {list.data && threads.length === 0 && (
          <p className="p-6 text-center text-sm text-muted-foreground">
            {props.status === "open" ? "Không có luồng nào đang mở." : "Chưa có luồng nào xong."}
          </p>
        )}
        {threads.map((t) => (
          <ThreadRow key={t.id} thread={t} active={t.id === props.selected} onOpen={() => props.onOpen(t.id)} />
        ))}
        {list.hasNextPage && (
          <div className="p-2">
            <Button
              variant="ghost"
              className="w-full"
              disabled={list.isFetchingNextPage}
              onClick={() => list.fetchNextPage()}
            >
              {list.isFetchingNextPage && <Spinner />} Xem thêm
            </Button>
          </div>
        )}
      </div>
    </Card>
  );
}

function ThreadRow({ thread: t, active, onOpen }: { thread: ThreadSummary; active: boolean; onOpen: () => void }) {
  const Icon = KIND_ICON[t.kind];
  return (
    <button
      type="button"
      onClick={onOpen}
      className={cn(
        "flex w-full items-start gap-3 px-3 py-3 text-left outline-none hover:bg-muted/50 focus-visible:bg-muted/50",
        active && "bg-muted",
      )}
    >
      <Icon
        className={cn("mt-0.5 size-4 shrink-0", t.kind === "alert" ? "text-destructive" : "text-muted-foreground")}
      />
      <div className="min-w-0 flex-1 space-y-0.5">
        <div className="flex items-center gap-2">
          <p className={cn("min-w-0 flex-1 truncate text-sm", t.unread ? "font-semibold" : "font-medium")}>
            {t.subject}
          </p>
          {t.unread && <span className="size-2 shrink-0 rounded-full bg-primary" aria-label="Chưa đọc" />}
        </div>
        <p className="truncate text-xs text-muted-foreground">
          {t.last_message ? `${t.last_message.author_name ?? "Hệ thống"}: ${t.last_message.preview}` : ""}
        </p>
        <div className="flex items-center gap-2 text-[11px] text-muted-foreground">
          <span>{formatDateTime(t.last_message_at)}</span>
          {t.priority !== "normal" && (
            <Badge variant={t.priority === "urgent" ? "destructive" : "secondary"} className="h-4 px-1.5 text-[10px]">
              {PRIORITY_LABEL[t.priority]}
            </Badge>
          )}
        </div>
      </div>
    </button>
  );
}

// ---------- 1 luồng ----------

function ThreadView({ chainId, threadId, onBack }: { chainId: string; threadId: string; onBack: () => void }) {
  const queryClient = useQueryClient();
  const detail = useQuery(threadQuery(chainId, threadId));
  const [body, setBody] = useState("");
  const [assigning, setAssigning] = useState(false);
  const bottom = useRef<HTMLDivElement>(null);
  const params = { path: { chain_id: chainId, thread_id: threadId } };
  const refresh = () => invalidateThreads(queryClient, chainId);

  // Mở luồng có tin mới → đánh dấu đã đọc.
  const unread = detail.data?.thread.unread;
  useEffect(() => {
    if (!unread) return;
    api.POST("/api/chains/{chain_id}/threads/{thread_id}/read", { params }).then(refresh);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [unread, threadId]);

  const count = detail.data?.messages.length;
  useEffect(() => {
    bottom.current?.scrollIntoView({ block: "end" });
  }, [count]);

  const send = useMutation({
    mutationFn: async (text: string) =>
      unwrap(await api.POST("/api/chains/{chain_id}/threads/{thread_id}/messages", { params, body: { body: text } })),
    onSuccess: () => {
      setBody("");
      refresh();
    },
    onError: (err) => toast.error(errorMessage(err)),
  });

  const setStatus = useMutation({
    mutationFn: async (to: "done" | "reopen") =>
      ensureOk(
        to === "done"
          ? await api.POST("/api/chains/{chain_id}/threads/{thread_id}/done", { params })
          : await api.POST("/api/chains/{chain_id}/threads/{thread_id}/reopen", { params }),
      ),
    onSuccess: (_, to) => toast.success(to === "done" ? "Đã đánh dấu xong" : "Đã mở lại"),
    onError: (err) => toast.error(errorMessage(err)),
    onSettled: refresh,
  });

  if (detail.isPending) return <LoadingRows rows={4} />;
  if (detail.isError) return <FormError message={errorMessage(detail.error)} />;
  const { thread: t, messages } = detail.data;
  const Icon = KIND_ICON[t.kind];
  const submit = () => {
    const text = body.trim();
    if (text && !send.isPending) send.mutate(text);
  };

  return (
    <Card className="gap-0 py-0">
      <div className="flex flex-wrap items-start gap-3 border-b p-4">
        <Button variant="ghost" size="icon" className="-ml-2 lg:hidden" onClick={onBack} aria-label="Quay lại">
          <ArrowLeft />
        </Button>
        <div className="min-w-0 flex-1 space-y-1">
          <h2 className="font-semibold">{t.subject}</h2>
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground">
            <span className="flex items-center gap-1">
              <Icon className="size-3.5" /> {KIND_LABEL[t.kind]}
            </span>
            {t.priority !== "normal" && (
              <Badge variant={t.priority === "urgent" ? "destructive" : "secondary"}>
                {PRIORITY_LABEL[t.priority]}
              </Badge>
            )}
            {t.status === "done" && <Badge variant="outline">Đã xong</Badge>}
            {t.assignee && <span>Người nhận việc: {t.assignee.display_name}</span>}
            <span>Trong luồng: {t.participants.map((p) => p.display_name).join(", ")}</span>
          </div>
        </div>
        <div className="flex flex-wrap gap-2">
          {t.created_by?.kind === "agent" && (
            <ButtonLink
              variant="outline"
              size="sm"
              to="/c/$chainId/agents/$agentId"
              params={{ chainId, agentId: t.created_by.id }}
            >
              <Bot /> Xem agent
            </ButtonLink>
          )}
          {t.kind !== "message" && t.status === "open" && (
            <Button variant="outline" size="sm" onClick={() => setAssigning(true)}>
              <UserRoundPlus /> Chuyển người
            </Button>
          )}
          {t.status === "open" ? (
            <Button size="sm" disabled={setStatus.isPending} onClick={() => setStatus.mutate("done")}>
              <CheckCheck /> Xong
            </Button>
          ) : (
            <Button
              variant="outline"
              size="sm"
              disabled={setStatus.isPending}
              onClick={() => setStatus.mutate("reopen")}
            >
              <RotateCcw /> Mở lại
            </Button>
          )}
        </div>
      </div>

      <div className="max-h-[60vh] min-h-48 space-y-3 overflow-y-auto p-4">
        {messages.map((m) =>
          m.kind === "event" ? (
            <p key={m.id} className="text-center text-xs text-muted-foreground">
              {m.body} · {formatDateTime(m.created_at)}
            </p>
          ) : (
            <div key={m.id} className="space-y-1">
              <p className="text-xs text-muted-foreground">
                <span className="font-medium text-foreground">{m.author?.display_name ?? "Hệ thống"}</span>
                {m.author?.kind === "agent" && " (agent)"} · {formatDateTime(m.created_at)}
              </p>
              <p className="rounded-lg border bg-muted/30 px-3 py-2 text-sm whitespace-pre-line">{m.body}</p>
            </div>
          ),
        )}
        <div ref={bottom} />
      </div>

      <form
        className="flex items-end gap-2 border-t p-3"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <Textarea
          aria-label="Trả lời"
          placeholder="Trả lời… (Ctrl + Enter để gửi)"
          rows={2}
          maxLength={4000}
          value={body}
          onChange={(e) => setBody(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
              e.preventDefault();
              submit();
            }
          }}
          className="min-h-10 flex-1 resize-none"
        />
        <Button type="submit" disabled={!body.trim() || send.isPending} aria-label="Gửi">
          {send.isPending ? <Spinner /> : <Send />}
        </Button>
      </form>

      <AssignDialog
        chainId={chainId}
        threadId={threadId}
        open={assigning}
        current={t.assignee?.id}
        onClose={() => setAssigning(false)}
        onDone={() => {
          setAssigning(false);
          refresh();
        }}
      />
    </Card>
  );
}

function AssignDialog(props: {
  chainId: string;
  threadId: string;
  open: boolean;
  current?: string;
  onClose: () => void;
  onDone: () => void;
}) {
  const recipients = useQuery({ ...recipientsQuery(props.chainId), enabled: props.open });
  const [memberId, setMemberId] = useState("");
  const assign = useMutation({
    mutationFn: async () =>
      ensureOk(
        await api.POST("/api/chains/{chain_id}/threads/{thread_id}/assign", {
          params: { path: { chain_id: props.chainId, thread_id: props.threadId } },
          body: { member_id: memberId },
        }),
      ),
    onSuccess: () => {
      toast.success("Đã chuyển việc");
      setMemberId("");
      props.onDone();
    },
  });
  const options = (recipients.data ?? [])
    .filter((m) => m.id !== props.current)
    .map((m) => ({ value: m.id, label: m.display_name }));
  return (
    <Dialog open={props.open} onOpenChange={(o) => !o && props.onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Chuyển việc cho người khác</DialogTitle>
          <DialogDescription>Người được chuyển sẽ vào luồng này và thấy toàn bộ nội dung.</DialogDescription>
        </DialogHeader>
        <Field id="assign-to" label="Người nhận việc">
          <SimpleSelect id="assign-to" value={memberId} onChange={setMemberId} options={options} />
        </Field>
        <FormError message={assign.isError ? errorMessage(assign.error) : null} />
        <DialogFooter>
          <Button variant="outline" onClick={props.onClose}>
            Huỷ
          </Button>
          <Button disabled={!memberId || assign.isPending} onClick={() => assign.mutate()}>
            {assign.isPending && <Spinner />} Chuyển
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

// ---------- Soạn mới ----------

function NewThreadDialog(props: {
  chainId: string;
  open: boolean;
  onClose: () => void;
  onCreated: (id: string) => void;
}) {
  const queryClient = useQueryClient();
  const { data: chain } = useSuspenseQuery(chainQuery(props.chainId));
  const recipients = useQuery({ ...recipientsQuery(props.chainId), enabled: props.open });
  const [kind, setKind] = useState<Exclude<ThreadKind, "alert">>("message");
  const [members, setMembers] = useState<string[]>([]);
  const [assignee, setAssignee] = useState("");
  const [priority, setPriority] = useState<ThreadPriority>("normal");
  const [subject, setSubject] = useState("");
  const [body, setBody] = useState("");

  const reset = () => {
    setKind("message");
    setMembers([]);
    setAssignee("");
    setPriority("normal");
    setSubject("");
    setBody("");
  };

  const create = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.POST("/api/chains/{chain_id}/threads", {
          params: { path: { chain_id: props.chainId } },
          body:
            kind === "message"
              ? { kind, subject, body, member_ids: members }
              : { kind, subject, body, assignee_id: assignee, priority },
        }),
      ),
    onSuccess: (detail) => {
      invalidateThreads(queryClient, props.chainId);
      toast.success(kind === "message" ? "Đã gửi tin nhắn" : "Đã giao việc");
      reset();
      props.onCreated(detail.thread.id);
    },
  });

  const others = (recipients.data ?? []).filter((m) => m.id !== chain.me.member_id);
  const ready = subject.trim() && body.trim() && (kind === "message" ? members.length > 0 : Boolean(assignee));

  return (
    <Dialog open={props.open} onOpenChange={(o) => !o && props.onClose()}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>Soạn mới</DialogTitle>
          <DialogDescription>Chỉ những người trong luồng mới đọc được nội dung.</DialogDescription>
        </DialogHeader>
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            if (ready) create.mutate();
          }}
        >
          <RadioGroup
            value={kind}
            onValueChange={(v) => setKind(v as "message" | "task")}
            className="grid gap-2 sm:grid-cols-2"
          >
            {(
              [
                ["message", "Tin nhắn", "Nhắn 1 hoặc nhiều người."],
                ["task", "Giao việc", "Giao cho 1 người, có trạng thái xong."],
              ] as const
            ).map(([value, title, hint]) => (
              <FieldLabel key={value} htmlFor={`kind-${value}`}>
                <UiField orientation="horizontal">
                  <FieldContent>
                    <FieldTitle>{title}</FieldTitle>
                    <FieldDescription>{hint}</FieldDescription>
                  </FieldContent>
                  <RadioGroupItem id={`kind-${value}`} value={value} />
                </UiField>
              </FieldLabel>
            ))}
          </RadioGroup>

          {kind === "message" ? (
            <FieldSet>
              <FieldLegend variant="label">Người nhận</FieldLegend>
              {recipients.isPending && <LoadingRows rows={2} />}
              {recipients.data && others.length === 0 && (
                <p className="text-sm text-muted-foreground">
                  Doanh nghiệp chưa có người nào khác. Mời thêm ở Đội ngũ.
                </p>
              )}
              <div className="grid max-h-48 gap-2 overflow-y-auto">
                {others.map((m) => (
                  <UiField key={m.id} orientation="horizontal">
                    <Checkbox
                      id={`to-${m.id}`}
                      checked={members.includes(m.id)}
                      onCheckedChange={(v) =>
                        setMembers((cur) => (v === true ? [...cur, m.id] : cur.filter((x) => x !== m.id)))
                      }
                    />
                    <FieldLabel htmlFor={`to-${m.id}`} className="font-normal">
                      {m.display_name}
                    </FieldLabel>
                  </UiField>
                ))}
              </div>
            </FieldSet>
          ) : (
            <div className="grid gap-4 sm:grid-cols-2">
              <Field id="task-assignee" label="Người nhận việc">
                <SimpleSelect
                  id="task-assignee"
                  value={assignee}
                  onChange={setAssignee}
                  options={(recipients.data ?? []).map((m) => ({
                    value: m.id,
                    label: m.id === chain.me.member_id ? `${m.display_name} (tôi)` : m.display_name,
                  }))}
                />
              </Field>
              <Field id="task-priority" label="Mức ưu tiên">
                <SimpleSelect
                  id="task-priority"
                  value={priority}
                  onChange={setPriority}
                  options={(Object.keys(PRIORITY_LABEL) as ThreadPriority[]).map((p) => ({
                    value: p,
                    label: PRIORITY_LABEL[p],
                  }))}
                />
              </Field>
            </div>
          )}

          <Field id="thread-subject" label="Tiêu đề">
            <Input id="thread-subject" maxLength={200} value={subject} onChange={(e) => setSubject(e.target.value)} />
          </Field>
          <Field id="thread-body" label="Nội dung">
            <Textarea
              id="thread-body"
              rows={4}
              maxLength={4000}
              value={body}
              onChange={(e) => setBody(e.target.value)}
            />
          </Field>
          <FormError message={create.isError ? errorMessage(create.error) : null} />
          <DialogFooter>
            <Button type="button" variant="outline" onClick={props.onClose}>
              Huỷ
            </Button>
            <Button type="submit" disabled={!ready || create.isPending}>
              {create.isPending && <Spinner />} {kind === "message" ? "Gửi" : "Giao việc"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
