import { useEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute, useNavigate } from "@tanstack/react-router";
import {
  AlertTriangle,
  ArrowLeft,
  Bot,
  CheckCheck,
  ExternalLink,
  MessageCircle,
  MessagesSquare,
  Paperclip,
  Pause,
  Play,
  RefreshCw,
  RotateCcw,
  Send,
} from "lucide-react";
import { toast } from "sonner";
import { api, errorMessage, unwrap } from "@/api/client";
import { FormError, FormNotice } from "@/components/auth-layout";
import { BrandIcon } from "@/components/brand-icon";
import { ButtonLink } from "@/components/button-link";
import { PageHeader } from "@/components/page-header";
import { SimpleSelect } from "@/components/simple-select";
import { EmptyState, LoadingRows } from "@/components/states";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet";
import { Spinner } from "@/components/ui/spinner";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import { formatDateTime } from "@/lib/audit";
import {
  AUTHOR_LABEL,
  type ConversationDetail,
  type ConversationFilter,
  type ConversationView,
  type InboxHistoryView,
  type MessageView,
  conversationQuery,
  conversationsKey,
  conversationsQuery,
  inboxAgentsQuery,
} from "@/lib/inbox";
import { chainQuery } from "@/lib/org";
import { cn } from "@/lib/utils";
import { newUuid } from "@/lib/uuid";

type Search = { c?: string; f?: ConversationFilter; ch?: string };

const FILTERS: ConversationFilter[] = ["open", "attention", "done", "all"];

/** Hộp thư khách: tin nhắn + bình luận từ các kênh đã nối. */
export const Route = createFileRoute("/_app/c/$chainId/conversations")({
  validateSearch: (s: Record<string, unknown>): Search => ({
    c: typeof s.c === "string" ? s.c : undefined,
    f: FILTERS.includes(s.f as ConversationFilter) ? (s.f as ConversationFilter) : undefined,
    ch: typeof s.ch === "string" ? s.ch : undefined,
  }),
  component: ConversationsPage,
});

function ConversationsPage() {
  const { chainId } = Route.useParams();
  const { c: selected, f: filter = "open", ch } = Route.useSearch();
  const navigate = useNavigate({ from: Route.fullPath });
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const [agentsOpen, setAgentsOpen] = useState(false);
  const menu = chain.menus.find((m) => m.key === "conversations");
  if (!menu) return <p className="text-sm text-muted-foreground">Bạn không có quyền xem Hộp thư khách.</p>;

  const open = (c?: string) => navigate({ search: (s) => ({ ...s, c }) });
  return (
    <div className="space-y-4">
      <PageHeader
        title="Hộp thư khách"
        description="Tin nhắn và bình luận của khách từ các trang đã kết nối."
        actions={
          <Button variant="outline" onClick={() => setAgentsOpen(true)}>
            <Bot /> Agent trả lời
          </Button>
        }
      />
      <div className="grid gap-4 lg:grid-cols-[22rem_minmax(0,1fr)]">
        <div className={cn(selected && "hidden lg:block")}>
          <ConversationList
            chainId={chainId}
            filter={filter}
            channelId={ch}
            selected={selected}
            canEdit={menu.level === "edit"}
            onFilter={(f) => navigate({ search: (s) => ({ ...s, f: f === "open" ? undefined : f }) })}
            onChannel={(id) => navigate({ search: (s) => ({ ...s, ch: id || undefined }) })}
            onOpen={open}
          />
        </div>
        <div className={cn(!selected && "hidden lg:block")}>
          {selected ? (
            <ConversationPane key={selected} chainId={chainId} id={selected} onBack={() => open(undefined)} />
          ) : (
            <EmptyState
              icon={MessagesSquare}
              title="Chọn 1 cuộc trò chuyện"
              className="h-full min-h-64 border border-dashed"
            />
          )}
        </div>
      </div>
      <AgentsSheet chainId={chainId} open={agentsOpen} onClose={() => setAgentsOpen(false)} />
    </div>
  );
}

// ---------- Tin cũ (có từ trước khi nối) ----------

type HistoryView = InboxHistoryView;

/** Đang lấy / lỗi lấy tin cũ của từng trang. Xong thì chỉ hiện 1 dòng nhỏ kèm "Lấy lại". */
function HistoryNotices(props: { chainId: string; history: HistoryView[]; canEdit: boolean }) {
  const queryClient = useQueryClient();
  const retry = useMutation({
    mutationFn: async (channelId: string) =>
      unwrap(
        await api.POST("/api/chains/{chain_id}/inbox/history/{channel_id}", {
          params: { path: { chain_id: props.chainId, channel_id: channelId } },
        }),
      ),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: conversationsKey(props.chainId) });
      toast.success("Đang lấy lại tin cũ");
    },
    onError: (err) => toast.error(errorMessage(err)),
  });
  if (props.history.length === 0) return null;
  const count = (h: HistoryView) => `${h.conversations} cuộc, ${h.messages} tin`;
  return (
    <div className="space-y-1 border-b px-3 py-2 text-xs">
      {props.history.map((h) => (
        <div key={h.channel_id} className="flex flex-wrap items-center gap-x-2 gap-y-1">
          {(h.status === "pending" || h.status === "running") && (
            <span className="flex items-center gap-1.5 text-muted-foreground">
              <Spinner className="size-3" /> Đang lấy tin cũ của {h.channel_name}
              {h.status === "running" && ` (${count(h)})`}…
            </span>
          )}
          {h.status === "failed" && (
            <span className="text-destructive">
              {h.channel_name}: {h.error}
            </span>
          )}
          {h.status === "done" && (
            <span className="text-muted-foreground">
              Đã lấy tin cũ của {h.channel_name} ({count(h)})
            </span>
          )}
          {props.canEdit && (h.status === "failed" || h.status === "done") && (
            <Button
              variant="link"
              size="sm"
              className="h-auto p-0 text-xs"
              disabled={retry.isPending}
              onClick={() => retry.mutate(h.channel_id)}
            >
              <RefreshCw className="size-3" /> Lấy lại
            </Button>
          )}
        </div>
      ))}
    </div>
  );
}

// ---------- Danh sách ----------

const FILTER_LABEL: Record<ConversationFilter, string> = {
  open: "Đang mở",
  attention: "Cần xử lý",
  done: "Đã xong",
  all: "Tất cả",
};

function ConversationList(props: {
  chainId: string;
  filter: ConversationFilter;
  channelId?: string;
  selected?: string;
  canEdit: boolean;
  onFilter: (f: ConversationFilter) => void;
  onChannel: (id: string) => void;
  onOpen: (id: string) => void;
}) {
  const list = useQuery(conversationsQuery(props.chainId, props.filter, props.channelId));
  const agents = useQuery(inboxAgentsQuery(props.chainId));
  const channels = agents.data?.channels ?? [];
  return (
    <Card className="gap-0 py-0">
      {list.data && <HistoryNotices chainId={props.chainId} history={list.data.history} canEdit={props.canEdit} />}
      <Tabs value={props.filter} onValueChange={(v) => props.onFilter(v as ConversationFilter)} className="px-3 pt-2">
        <TabsList variant="line">
          {FILTERS.map((f) => (
            <TabsTrigger key={f} value={f}>
              {FILTER_LABEL[f]}
            </TabsTrigger>
          ))}
        </TabsList>
      </Tabs>
      {channels.length > 1 && (
        <div className="px-3 pb-2">
          <SimpleSelect
            size="sm"
            aria-label="Lọc theo trang"
            value={props.channelId ?? ""}
            onChange={props.onChannel}
            options={[
              { value: "", label: "Mọi trang" },
              ...channels.map((c) => ({ value: c.channel_id, label: c.channel_name })),
            ]}
            placeholder="Mọi trang"
          />
        </div>
      )}
      <div className="divide-y border-t">
        {list.isPending && <LoadingRows rows={4} className="grid gap-2 p-3" />}
        <FormError message={list.isError ? errorMessage(list.error) : null} />
        {list.data && list.data.items.length === 0 && (
          <p className="p-6 text-center text-sm text-muted-foreground">
            {channels.length === 0
              ? "Chưa có trang nào được kết nối. Vào Kênh kết nối để nối Facebook, Instagram…"
              : "Không có cuộc trò chuyện nào."}
          </p>
        )}
        {list.data?.items.map((c) => (
          <ConversationRow key={c.id} conv={c} active={c.id === props.selected} onOpen={() => props.onOpen(c.id)} />
        ))}
      </div>
    </Card>
  );
}

function ConversationRow({ conv: c, active, onOpen }: { conv: ConversationView; active: boolean; onOpen: () => void }) {
  return (
    <button
      type="button"
      onClick={onOpen}
      className={cn(
        "flex w-full items-start gap-3 px-3 py-3 text-left outline-none hover:bg-muted/50 focus-visible:bg-muted/50",
        active && "bg-muted",
      )}
    >
      <BrandIcon platform={c.platform} className="mt-0.5 size-4 shrink-0" />
      <div className="min-w-0 flex-1 space-y-0.5">
        <div className="flex items-center gap-2">
          <p className={cn("min-w-0 flex-1 truncate text-sm", c.unread ? "font-semibold" : "font-medium")}>
            {c.contact_name ?? "Khách"}
          </p>
          {c.unread > 0 && (
            <Badge className="h-4 min-w-4 px-1 text-[10px]" aria-label="Tin chưa đọc">
              {c.unread}
            </Badge>
          )}
        </div>
        <p className="truncate text-xs text-muted-foreground">
          {c.kind === "comment" && <MessageCircle className="mr-1 inline size-3" />}
          {c.preview ?? ""}
        </p>
        <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-muted-foreground">
          <span>{formatDateTime(c.last_message_at)}</span>
          <span>· {c.channel_name}</span>
          {c.needs_human && (
            <Badge variant="destructive" className="h-4 px-1.5 text-[10px]">
              Cần người
            </Badge>
          )}
          {c.has_draft && (
            <Badge variant="secondary" className="h-4 px-1.5 text-[10px]">
              Nháp chờ duyệt
            </Badge>
          )}
        </div>
      </div>
    </button>
  );
}

// ---------- 1 cuộc trò chuyện ----------

function ConversationPane({ chainId, id, onBack }: { chainId: string; id: string; onBack: () => void }) {
  const queryClient = useQueryClient();
  const detail = useQuery(conversationQuery(chainId, id));
  const [text, setText] = useState("");
  const bottom = useRef<HTMLDivElement>(null);
  const params = { path: { chain_id: chainId, conversation_id: id } };
  const refresh = () => queryClient.invalidateQueries({ queryKey: conversationsKey(chainId) });
  const apply = (d: ConversationDetail) => {
    queryClient.setQueryData(conversationQuery(chainId, id).queryKey, d);
    refresh();
  };

  // Mở cuộc có tin chưa đọc → đánh dấu đã đọc.
  const unread = detail.data?.conversation.unread;
  useEffect(() => {
    if (!unread) return;
    api.POST("/api/chains/{chain_id}/conversations/{conversation_id}/read", { params }).then(refresh);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [unread, id]);

  const count = detail.data?.messages.length;
  useEffect(() => {
    bottom.current?.scrollIntoView({ block: "end" });
  }, [count]);

  const send = useMutation({
    mutationFn: async (v: { text: string; clientId: string; private: boolean }) =>
      unwrap(
        v.private
          ? await api.POST("/api/chains/{chain_id}/conversations/{conversation_id}/private-reply", {
              params,
              body: { client_id: v.clientId, text: v.text },
            })
          : await api.POST("/api/chains/{chain_id}/conversations/{conversation_id}/messages", {
              params,
              body: { client_id: v.clientId, text: v.text },
            }),
      ),
    onSuccess: (d) => {
      apply(d);
      const last = d.messages[d.messages.length - 1];
      if (last?.status === "failed") toast.error(`Chưa gửi được: ${last.error ?? "lỗi"}`);
      else setText("");
    },
    onError: (err) => toast.error(errorMessage(err)),
  });

  const patch = useMutation({
    mutationFn: async (body: { status?: "open" | "done"; bot_paused?: boolean; needs_human?: boolean }) =>
      unwrap(await api.PATCH("/api/chains/{chain_id}/conversations/{conversation_id}", { params, body })),
    onSuccess: apply,
    onError: (err) => toast.error(errorMessage(err)),
  });

  if (detail.isPending) return <LoadingRows rows={4} />;
  if (detail.isError) return <FormError message={errorMessage(detail.error)} />;
  const d = detail.data;
  const c = d.conversation;
  const isComment = c.kind === "comment";
  const canPrivate = isComment && ["facebook", "instagram"].includes(c.platform) && !d.private_replied;
  const submit = (asPrivate: boolean) => {
    const t = text.trim();
    if (t && !send.isPending) send.mutate({ text: t, clientId: newUuid(), private: asPrivate });
  };

  return (
    <Card className="gap-0 py-0">
      <div className="flex flex-wrap items-start gap-3 border-b p-4">
        <Button variant="ghost" size="icon" className="-ml-2 lg:hidden" onClick={onBack} aria-label="Quay lại">
          <ArrowLeft />
        </Button>
        <div className="min-w-0 flex-1 space-y-1">
          <h2 className="font-semibold">{c.contact_name ?? "Khách"}</h2>
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground">
            <span className="flex items-center gap-1">
              <BrandIcon platform={c.platform} className="size-3.5" /> {c.channel_name}
            </span>
            <span>{isComment ? "Bình luận dưới bài" : "Tin nhắn riêng"}</span>
            {c.status === "done" && <Badge variant="outline">Đã xong</Badge>}
            {d.agent && (
              <span className="flex items-center gap-1">
                <Bot className="size-3.5" />
                {c.bot_paused ? `Agent ${d.agent.name} đang dừng ở cuộc này` : `Agent ${d.agent.name} đang trả lời`}
              </span>
            )}
          </div>
        </div>
        {d.can_reply && (
          <div className="flex flex-wrap gap-2">
            {d.agent && !isComment && (
              <Button
                variant="outline"
                size="sm"
                disabled={patch.isPending}
                onClick={() => patch.mutate({ bot_paused: !c.bot_paused })}
              >
                {c.bot_paused ? <Play /> : <Pause />} {c.bot_paused ? "Cho agent trả lời" : "Dừng agent"}
              </Button>
            )}
            {c.status === "open" ? (
              <Button size="sm" disabled={patch.isPending} onClick={() => patch.mutate({ status: "done" })}>
                <CheckCheck /> Xong
              </Button>
            ) : (
              <Button
                variant="outline"
                size="sm"
                disabled={patch.isPending}
                onClick={() => patch.mutate({ status: "open" })}
              >
                <RotateCcw /> Mở lại
              </Button>
            )}
          </div>
        )}
      </div>

      {c.needs_human && (
        <div className="border-b p-4">
          <Alert variant="destructive">
            <AlertTriangle />
            <AlertTitle>Cần người xử lý</AlertTitle>
            <AlertDescription className="flex flex-wrap items-center gap-2">
              <span>{d.needs_human_reason ?? "Agent chuyển cuộc này cho nhân viên."}</span>
              {d.can_reply && (
                <Button size="sm" variant="outline" onClick={() => patch.mutate({ needs_human: false })}>
                  Đã xem
                </Button>
              )}
            </AlertDescription>
          </Alert>
        </div>
      )}

      {isComment && (d.post_text || d.post_url) && (
        <div className="space-y-1 border-b bg-muted/30 p-4 text-sm">
          <p className="text-xs font-medium text-muted-foreground">Bài đăng</p>
          {d.post_text && <p className="line-clamp-3 whitespace-pre-wrap">{d.post_text}</p>}
          {d.post_url && (
            <a
              href={d.post_url}
              target="_blank"
              rel="noreferrer"
              className="inline-flex items-center gap-1 text-xs underline underline-offset-2"
            >
              Mở bài <ExternalLink className="size-3" />
            </a>
          )}
        </div>
      )}

      <div className="max-h-[60vh] min-h-48 space-y-3 overflow-y-auto p-4">
        {d.messages.map((m) =>
          m.status === "draft" ? (
            <DraftBubble
              key={m.id}
              chainId={chainId}
              conversationId={id}
              message={m}
              canReply={d.can_reply}
              windowClosed={d.window === "closed"}
              onDone={apply}
            />
          ) : (
            <Bubble key={m.id} message={m} />
          ),
        )}
        <div ref={bottom} />
      </div>

      {d.can_reply && (
        <div className="space-y-2 border-t p-4">
          {d.window === "human_only" && (
            <FormNotice message="Khách nhắn lần cuối đã quá 24 giờ: agent không tự trả lời, tin bạn gửi đi kèm thẻ “nhân viên hỗ trợ” của Facebook (được trong 7 ngày)." />
          )}
          {d.window === "closed" ? (
            <FormNotice message="Khách nhắn lần cuối đã quá 7 ngày: mạng xã hội không cho trang nhắn tới khi khách nhắn lại." />
          ) : (
            <form
              className="space-y-2"
              onSubmit={(e) => {
                e.preventDefault();
                submit(false);
              }}
            >
              <Textarea
                rows={3}
                maxLength={2000}
                placeholder={isComment ? "Trả lời công khai dưới bình luận…" : "Nhập tin nhắn… (Enter để gửi)"}
                value={text}
                onChange={(e) => setText(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                    e.preventDefault();
                    submit(false);
                  }
                }}
              />
              <div className="flex flex-wrap justify-end gap-2">
                {canPrivate && (
                  <Button
                    type="button"
                    variant="outline"
                    disabled={send.isPending || !text.trim()}
                    onClick={() => submit(true)}
                  >
                    <MessageCircle /> Nhắn riêng
                  </Button>
                )}
                <Button type="submit" disabled={send.isPending || !text.trim()}>
                  {send.isPending ? <Spinner /> : <Send />} {isComment ? "Trả lời" : "Gửi"}
                </Button>
              </div>
              {!d.agent && !isComment && (
                <p className="text-xs text-muted-foreground">
                  Muốn agent tự trả lời? Bấm “Agent trả lời” ở đầu trang để giao agent cho trang này.
                </p>
              )}
            </form>
          )}
        </div>
      )}
    </Card>
  );
}

function Bubble({ message: m }: { message: MessageView }) {
  const mine = m.direction === "out";
  return (
    <div className={cn("flex", mine ? "justify-end" : "justify-start")}>
      <div className={cn("max-w-[80%] space-y-1", mine && "items-end text-right")}>
        <p className="text-xs text-muted-foreground">
          <span className="font-medium text-foreground">{m.author_name ?? AUTHOR_LABEL[m.author]}</span>
          {m.author === "agent" && " (agent)"}
          {m.author === "page" && " (gõ trên mạng xã hội)"}
          {m.kind === "private_reply" && " · nhắn riêng"} · {formatDateTime(m.created_at)}
        </p>
        <div
          className={cn(
            "inline-block rounded-2xl px-3 py-2 text-left text-sm whitespace-pre-wrap",
            mine ? "bg-primary text-primary-foreground" : "bg-muted",
            m.status === "failed" && "bg-destructive/10 text-foreground ring-1 ring-destructive",
          )}
        >
          {m.text}
          {m.attachments.map((a, i) => (
            <a
              key={i}
              href={a.url}
              target="_blank"
              rel="noreferrer"
              className="mt-1 flex items-center gap-1 text-xs underline underline-offset-2"
            >
              <Paperclip className="size-3" /> {a.type === "image" ? "Ảnh" : "Tệp đính kèm"}
            </a>
          ))}
        </div>
        {m.status === "sending" && <p className="text-[11px] text-muted-foreground">Đang gửi…</p>}
        {m.status === "failed" && <p className="text-[11px] text-destructive">Chưa gửi được: {m.error}</p>}
        {m.approved_by_name && <p className="text-[11px] text-muted-foreground">Duyệt bởi {m.approved_by_name}</p>}
      </div>
    </div>
  );
}

function DraftBubble(props: {
  chainId: string;
  conversationId: string;
  message: MessageView;
  canReply: boolean;
  windowClosed: boolean;
  onDone: (d: ConversationDetail) => void;
}) {
  const [text, setText] = useState(props.message.text ?? "");
  const params = {
    path: { chain_id: props.chainId, conversation_id: props.conversationId, message_id: props.message.id },
  };
  const approve = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.POST("/api/chains/{chain_id}/conversations/{conversation_id}/messages/{message_id}/approve", {
          params,
          body: { text: text.trim() === (props.message.text ?? "") ? null : text.trim() },
        }),
      ),
    onSuccess: (d) => {
      props.onDone(d);
      toast.success("Đã gửi");
    },
    onError: (err) => toast.error(errorMessage(err)),
  });
  const discard = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.POST("/api/chains/{chain_id}/conversations/{conversation_id}/messages/{message_id}/discard", {
          params,
        }),
      ),
    onSuccess: props.onDone,
    onError: (err) => toast.error(errorMessage(err)),
  });
  return (
    <div className="ml-auto max-w-[85%] space-y-2 rounded-xl border border-dashed p-3">
      <p className="flex items-center gap-1 text-xs text-muted-foreground">
        <Bot className="size-3.5" /> Nháp của agent {props.message.author_name} · chờ duyệt
      </p>
      {props.canReply ? (
        <>
          <Textarea rows={3} maxLength={2000} value={text} onChange={(e) => setText(e.target.value)} />
          <div className="flex justify-end gap-2">
            <Button size="sm" variant="ghost" disabled={discard.isPending} onClick={() => discard.mutate()}>
              Bỏ
            </Button>
            <Button
              size="sm"
              disabled={approve.isPending || !text.trim() || props.windowClosed}
              onClick={() => approve.mutate()}
            >
              {approve.isPending ? <Spinner /> : <Send />} Duyệt và gửi
            </Button>
          </div>
        </>
      ) : (
        <p className="text-sm whitespace-pre-wrap">{props.message.text}</p>
      )}
    </div>
  );
}

// ---------- Agent trả lời từng trang ----------

function AgentsSheet({ chainId, open, onClose }: { chainId: string; open: boolean; onClose: () => void }) {
  const queryClient = useQueryClient();
  const page = useQuery({ ...inboxAgentsQuery(chainId), enabled: open });
  const set = useMutation({
    mutationFn: async (v: { channelId: string; agentId: string | null }) =>
      unwrap(
        await api.PUT("/api/chains/{chain_id}/inbox/agents/{channel_id}", {
          params: { path: { chain_id: chainId, channel_id: v.channelId } },
          body: { agent_id: v.agentId },
        }),
      ),
    onSuccess: (p) => {
      queryClient.setQueryData(inboxAgentsQuery(chainId).queryKey, p);
      queryClient.invalidateQueries({ queryKey: conversationsKey(chainId) });
      toast.success("Đã lưu");
    },
    onError: (err) => toast.error(errorMessage(err)),
  });
  const data = page.data;
  return (
    <Sheet open={open} onOpenChange={(o) => !o && onClose()}>
      <SheetContent className="w-full sm:max-w-md">
        <SheetHeader>
          <SheetTitle>Agent trả lời tin nhắn</SheetTitle>
          <SheetDescription>
            Mỗi trang chọn 1 agent trả lời tin nhắn riêng của khách. Agent để tự chủ “chờ duyệt” thì soạn nháp cho nhân
            viên duyệt ngay trong cuộc trò chuyện. Bình luận do nhân viên trả lời.
          </SheetDescription>
        </SheetHeader>
        <div className="space-y-4 px-4">
          {page.isPending && <LoadingRows rows={2} />}
          <FormError message={page.isError ? errorMessage(page.error) : null} />
          {data && data.channels.length === 0 && (
            <p className="text-sm text-muted-foreground">Chưa có trang nào được kết nối.</p>
          )}
          {data && data.channels.length > 0 && data.agents.length === 0 && (
            <div className="space-y-2 text-sm text-muted-foreground">
              <p>Chưa có agent trả lời tin nhắn (mẫu Trò chuyện).</p>
              {data.can_manage && (
                <ButtonLink size="sm" variant="outline" to="/c/$chainId/agents/new" params={{ chainId }}>
                  <Bot /> Tạo agent
                </ButtonLink>
              )}
            </div>
          )}
          {data?.channels.map((c) => (
            <div key={c.channel_id} className="space-y-1.5">
              <p className="flex items-center gap-2 text-sm font-medium">
                <BrandIcon platform={c.platform} className="size-4" /> {c.channel_name}
              </p>
              <SimpleSelect
                aria-label={`Agent cho ${c.channel_name}`}
                disabled={!data.can_manage || set.isPending}
                value={c.agent_id ?? "none"}
                onChange={(v) => set.mutate({ channelId: c.channel_id, agentId: v === "none" ? null : v })}
                options={[
                  { value: "none", label: "Không có agent (nhân viên trả lời)" },
                  ...data.agents.map((a) => ({
                    value: a.id,
                    label: a.status === "active" ? a.name : `${a.name} (đang tạm dừng)`,
                  })),
                ]}
              />
            </div>
          ))}
          {data && !data.can_manage && (
            <p className="text-xs text-muted-foreground">Chỉ chủ doanh nghiệp đổi agent của trang.</p>
          )}
        </div>
      </SheetContent>
    </Sheet>
  );
}
