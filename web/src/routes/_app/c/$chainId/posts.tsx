import { useEffect, useRef, useState } from "react";
import { keepPreviousData, useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import {
  CalendarClock,
  ChevronLeft,
  ChevronRight,
  Copy,
  ExternalLink,
  ImagePlus,
  Megaphone,
  RefreshCw,
  Send,
  Sparkles,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { ApiError, api, errorMessage, unwrap } from "@/api/client";
import { Field, FormError } from "@/components/auth-layout";
import { BrandIcon } from "@/components/brand-icon";
import { ButtonLink } from "@/components/button-link";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { PageHeader } from "@/components/page-header";
import { SimpleSelect } from "@/components/simple-select";
import { EmptyState, LoadingRows } from "@/components/states";
import { Badge } from "@/components/ui/badge";
import { Button, buttonVariants } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import { formatDateTime, formatNumber } from "@/lib/audit";
import { chainQuery } from "@/lib/org";
import {
  type MediaItem,
  POST_STATUS,
  type PagePost,
  type PostView,
  type PostsPage,
  pagePostsQuery,
  postsQuery,
} from "@/lib/posts";
import { newUuid } from "@/lib/uuid";

export const Route = createFileRoute("/_app/c/$chainId/posts")({
  component: PostsRoute,
});

const MAX_CONTENT = 5000;
const MAX_UPLOAD = 25 * 1024 * 1024;

function PostsRoute() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const menu = chain.menus.find((m) => m.key === "posts");
  const page = useQuery({ ...postsQuery(chainId), enabled: Boolean(menu) });
  const [tab, setTab] = useState<"compose" | "page">("compose");
  // "Dùng lại nội dung" ở tab Bài trên trang → chép vào ô soạn (n đổi mỗi lần bấm để chép lại được cùng bài).
  const [reuse, setReuse] = useState<{ text: string; n: number } | null>(null);
  if (!menu) return <p className="text-sm text-muted-foreground">Bạn không có quyền xem Đăng bài.</p>;
  return (
    <div className="space-y-6">
      <PageHeader title="Đăng bài" description="Soạn 1 lần, đăng lên nhiều trang; đăng ngay hoặc hẹn giờ." />
      <Tabs value={tab} onValueChange={(v) => setTab(v as "compose" | "page")}>
        <TabsList variant="line">
          <TabsTrigger value="compose">Đăng bài</TabsTrigger>
          <TabsTrigger value="page">Bài trên trang</TabsTrigger>
        </TabsList>
      </Tabs>
      <FormError message={page.isError ? errorMessage(page.error) : null} />
      {page.isPending && <LoadingRows rows={3} />}
      {page.data && (
        // Giữ ô soạn khi đổi tab (không mất bài đang viết).
        <div className={tab === "compose" ? "grid gap-6 xl:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]" : "hidden"}>
          {page.data.can_edit ? (
            <Composer chainId={chainId} page={page.data} reuse={reuse} />
          ) : (
            <p className="text-sm text-muted-foreground">Bạn chỉ có quyền xem bài đã đăng.</p>
          )}
          <PostList chainId={chainId} page={page.data} />
        </div>
      )}
      {page.data && tab === "page" && (
        <PagePosts
          chainId={chainId}
          page={page.data}
          onReuse={(text) => {
            setReuse((r) => ({ text, n: (r?.n ?? 0) + 1 }));
            setTab("compose");
            toast.success("Đã chép nội dung vào ô soạn");
          }}
        />
      )}
    </div>
  );
}

/** Ảnh / video đã tải lên (kèm ảnh xem trước tại máy, vì trang không hiện ảnh từ trang ngoài). */
type Attached = MediaItem & { name: string; preview?: string };

function Composer({
  chainId,
  page,
  reuse,
}: {
  chainId: string;
  page: PostsPage;
  reuse: { text: string; n: number } | null;
}) {
  const queryClient = useQueryClient();
  const [selected, setSelected] = useState<string[]>(() => page.channels.map((c) => c.id));
  const [content, setContent] = useState("");
  const [brief, setBrief] = useState("");
  const [media, setMedia] = useState<Attached[]>([]);
  const [scheduled, setScheduled] = useState(false);
  const [at, setAt] = useState("");
  const [clientId, setClientId] = useState(newUuid);
  const fileInput = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (reuse) setContent(reuse.text.slice(0, MAX_CONTENT));
  }, [reuse]);

  const upload = useMutation({
    mutationFn: async (file: File) => {
      if (file.size > MAX_UPLOAD) throw new ApiError(413, "too_large", "Tệp tối đa 25 MB.");
      const res = await fetch(`/api/chains/${chainId}/posts/media`, {
        method: "POST",
        credentials: "same-origin",
        headers: { "content-type": file.type || "application/octet-stream" },
        body: file,
      });
      const body = await res.json().catch(() => ({}));
      if (!res.ok) throw new ApiError(res.status, body.error ?? "network", body.message ?? "Tải tệp lỗi.");
      return { ...(body as MediaItem), name: file.name, preview: URL.createObjectURL(file) } as Attached;
    },
    onSuccess: (m) => setMedia((list) => [...list, m]),
    onError: (err) => toast.error(errorMessage(err)),
  });

  const write = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.POST("/api/chains/{chain_id}/posts/ai-write", {
          params: { path: { chain_id: chainId } },
          body: { brief: brief.trim(), draft: content.trim() || null },
        }),
      ),
    onSuccess: (r) => setContent(r.content),
    onError: (err) => toast.error(errorMessage(err)),
  });

  const publish = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.POST("/api/chains/{chain_id}/posts", {
          params: { path: { chain_id: chainId } },
          body: {
            client_id: clientId,
            content,
            media: media.map(({ type, url }) => ({ type, url })),
            channel_ids: selected,
            scheduled_for: scheduled && at ? new Date(at).toISOString() : null,
          },
        }),
      ),
    onSuccess: (p) => {
      queryClient.invalidateQueries({ queryKey: postsQuery(chainId).queryKey });
      const failed = p.targets.filter((t) => t.status === "failed");
      if (failed.length) toast.error(`Chưa đăng được lên ${failed.map((t) => t.channel_name).join(", ")}`);
      else toast.success(p.status === "scheduled" ? "Đã hẹn giờ đăng" : "Đã đăng bài");
      setContent("");
      setBrief("");
      setMedia([]);
      setScheduled(false);
      setAt("");
      setClientId(newUuid());
    },
    onError: (err) => toast.error(errorMessage(err)),
  });

  if (page.channels.length === 0) {
    return (
      <EmptyState
        icon={Megaphone}
        title="Chưa có trang nào đăng được"
        description="Kết nối Facebook Page, Instagram hoặc Threads trong Kênh kết nối để đăng bài."
        action={
          <ButtonLink variant="outline" to="/c/$chainId/channels" params={{ chainId }}>
            Mở Kênh kết nối
          </ButtonLink>
        }
      />
    );
  }

  const needsMedia = page.channels.some((c) => c.needs_media && selected.includes(c.id)) && media.length === 0;
  const canPublish =
    selected.length > 0 &&
    (content.trim() || media.length > 0) &&
    !needsMedia &&
    (!scheduled || at) &&
    !upload.isPending;

  return (
    <Card>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (canPublish) publish.mutate();
        }}
      >
        <CardHeader>
          <CardTitle>Bài mới</CardTitle>
          <CardDescription>Ảnh / video tải lên kho của Zernio để đăng.</CardDescription>
        </CardHeader>
        <CardContent className="grid gap-4">
          <div className="space-y-2">
            <p className="text-sm font-medium">Đăng lên</p>
            {page.channels.map((c) => (
              <label key={c.id} className="flex items-center gap-2 text-sm">
                <Checkbox
                  checked={selected.includes(c.id)}
                  onCheckedChange={(on) => setSelected((s) => (on ? [...s, c.id] : s.filter((x) => x !== c.id)))}
                />
                <BrandIcon platform={c.platform} className="size-4" /> {c.name}
                {c.needs_media && <span className="text-xs text-muted-foreground">(cần ảnh / video)</span>}
              </label>
            ))}
          </div>

          <div className="space-y-2 rounded-lg border bg-muted/30 p-3">
            <Label htmlFor="ai-brief" className="flex items-center gap-1">
              <Sparkles className="size-4" /> AI viết giúp
            </Label>
            <div className="flex gap-2">
              <Input
                id="ai-brief"
                maxLength={1000}
                placeholder="Vd: hoa hồng Đà Lạt mới về, giảm 10% cuối tuần"
                value={brief}
                onChange={(e) => setBrief(e.target.value)}
              />
              <Button
                type="button"
                variant="outline"
                disabled={write.isPending || (!brief.trim() && !content.trim())}
                onClick={() => write.mutate()}
              >
                {write.isPending && <Spinner />} {content.trim() ? "Viết lại" : "Viết"}
              </Button>
            </div>
          </div>

          <Field id="post-content" label="Nội dung" hint={`${content.length}/${MAX_CONTENT} ký tự`}>
            <Textarea
              id="post-content"
              rows={7}
              maxLength={MAX_CONTENT}
              value={content}
              onChange={(e) => setContent(e.target.value)}
            />
          </Field>

          <div className="space-y-2">
            <div className="flex flex-wrap gap-2">
              {media.map((m, i) => (
                <div key={m.url} className="relative size-20 overflow-hidden rounded-md border bg-muted">
                  {m.type === "image" && m.preview ? (
                    <img src={m.preview} alt={m.name} className="size-full object-cover" />
                  ) : (
                    <p className="p-1 text-[10px] break-all">{m.name}</p>
                  )}
                  <button
                    type="button"
                    className="absolute top-0.5 right-0.5 rounded-full bg-background/80 p-0.5"
                    aria-label={`Bỏ ${m.name}`}
                    onClick={() => setMedia((list) => list.filter((_, j) => j !== i))}
                  >
                    <X className="size-3" />
                  </button>
                </div>
              ))}
            </div>
            <input
              ref={fileInput}
              type="file"
              accept="image/jpeg,image/png,image/webp,image/gif,video/mp4,video/quicktime"
              className="hidden"
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (file) upload.mutate(file);
                e.target.value = "";
              }}
            />
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={upload.isPending || media.length >= 10}
              onClick={() => fileInput.current?.click()}
            >
              {upload.isPending ? <Spinner /> : <ImagePlus />} Thêm ảnh / video
            </Button>
            {needsMedia && <p className="text-xs text-destructive">Instagram cần ít nhất 1 ảnh hoặc video.</p>}
          </div>

          <div className="space-y-2">
            <div className="flex items-center gap-3">
              <Switch id="post-schedule" checked={scheduled} onCheckedChange={setScheduled} />
              <Label htmlFor="post-schedule">Hẹn giờ đăng</Label>
            </div>
            {scheduled && (
              <Input
                type="datetime-local"
                aria-label="Giờ đăng"
                value={at}
                onChange={(e) => setAt(e.target.value)}
                className="w-auto"
              />
            )}
          </div>
          <FormError message={publish.isError ? errorMessage(publish.error) : null} />
        </CardContent>
        <CardFooter>
          <Button type="submit" disabled={!canPublish || publish.isPending}>
            {publish.isPending ? <Spinner /> : scheduled ? <CalendarClock /> : <Send />}{" "}
            {scheduled ? "Hẹn giờ đăng" : "Đăng ngay"}
          </Button>
        </CardFooter>
      </form>
    </Card>
  );
}

function PostList({ chainId, page }: { chainId: string; page: PostsPage }) {
  const queryClient = useQueryClient();
  const [cancelling, setCancelling] = useState<PostView | null>(null);
  const cancel = useMutation({
    mutationFn: async (id: string) =>
      unwrap(
        await api.DELETE("/api/chains/{chain_id}/posts/{post_id}", {
          params: { path: { chain_id: chainId, post_id: id } },
        }),
      ),
    onSuccess: () => {
      setCancelling(null);
      queryClient.invalidateQueries({ queryKey: postsQuery(chainId).queryKey });
      toast.success("Đã huỷ bài hẹn giờ");
    },
    onError: (err) => toast.error(errorMessage(err)),
  });
  return (
    <div className="space-y-3">
      <h2 className="text-sm font-semibold">Bài đã đăng / hẹn giờ</h2>
      {page.items.length === 0 && <p className="text-sm text-muted-foreground">Chưa có bài nào.</p>}
      {page.items.map((p) => {
        const st = POST_STATUS[p.status] ?? { label: p.status, variant: "secondary" as const };
        return (
          <Card key={p.id} className="gap-3 py-4">
            <CardContent className="space-y-2">
              <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                <Badge variant={st.variant}>{st.label}</Badge>
                {p.scheduled_for && p.status === "scheduled" && <span>Đăng lúc {formatDateTime(p.scheduled_for)}</span>}
                <span>
                  {p.created_by_name ?? "—"} · {formatDateTime(p.created_at)}
                </span>
                {p.media.length > 0 && <span>· {p.media.length} ảnh / video</span>}
              </div>
              <p className="line-clamp-4 text-sm whitespace-pre-wrap">{p.content}</p>
              <ul className="space-y-1">
                {p.targets.map((t) => (
                  <li key={t.channel_id} className="flex flex-wrap items-center gap-2 text-xs">
                    <BrandIcon platform={t.platform} className="size-3.5" />
                    <span className="font-medium">{t.channel_name}</span>
                    <span className="text-muted-foreground">{POST_STATUS[t.status]?.label ?? t.status}</span>
                    {t.url && (
                      <a
                        href={t.url}
                        target="_blank"
                        rel="noreferrer"
                        className="inline-flex items-center gap-1 underline underline-offset-2"
                      >
                        Xem bài <ExternalLink className="size-3" />
                      </a>
                    )}
                    {t.error && <span className="text-destructive">{t.error}</span>}
                  </li>
                ))}
              </ul>
              {page.can_edit && p.status === "scheduled" && (
                <Button size="sm" variant="ghost" className="text-destructive" onClick={() => setCancelling(p)}>
                  Huỷ hẹn giờ
                </Button>
              )}
            </CardContent>
          </Card>
        );
      })}
      <ConfirmDialog
        open={cancelling !== null}
        title="Huỷ bài hẹn giờ?"
        description="Bài sẽ không được đăng."
        confirmLabel="Huỷ bài"
        destructive
        onConfirm={() => cancelling && cancel.mutate(cancelling.id)}
        onCancel={() => setCancelling(null)}
      />
    </div>
  );
}

const METRICS: { key: keyof PagePost["metrics"]; label: string }[] = [
  { key: "likes", label: "thích" },
  { key: "comments", label: "bình luận" },
  { key: "shares", label: "chia sẻ" },
  { key: "views", label: "lượt xem" },
  { key: "reach", label: "tiếp cận" },
];

/** Bài của 1 trang lấy từ Zernio (gồm cả bài đăng thẳng trên mạng xã hội), chỉ xem. */
function PagePosts({ chainId, page, onReuse }: { chainId: string; page: PostsPage; onReuse: (text: string) => void }) {
  const queryClient = useQueryClient();
  const [channelId, setChannelId] = useState(page.channels[0]?.id ?? "");
  const [pageNo, setPageNo] = useState(1);
  const [refreshing, setRefreshing] = useState(false);
  const list = useQuery({
    ...pagePostsQuery(chainId, channelId, pageNo),
    enabled: Boolean(channelId),
    placeholderData: keepPreviousData,
  });

  if (page.channels.length === 0) {
    return (
      <EmptyState
        icon={Megaphone}
        title="Chưa có trang nào"
        description="Kết nối Facebook Page, Instagram hoặc Threads trong Kênh kết nối để xem bài trên trang."
        action={
          <ButtonLink variant="outline" to="/c/$chainId/channels" params={{ chainId }}>
            Mở Kênh kết nối
          </ButtonLink>
        }
      />
    );
  }

  const refresh = async () => {
    setRefreshing(true);
    try {
      await queryClient.fetchQuery({ ...pagePostsQuery(chainId, channelId, pageNo, true), staleTime: 0 });
    } catch (err) {
      toast.error(errorMessage(err));
    } finally {
      setRefreshing(false);
    }
  };
  const data = list.data;

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <SimpleSelect
          aria-label="Trang"
          className="w-72 max-w-full"
          value={channelId}
          onChange={(v) => {
            setChannelId(v);
            setPageNo(1);
          }}
          options={page.channels.map((c) => ({ value: c.id, label: c.name }))}
        />
        <Button variant="outline" size="sm" disabled={refreshing || list.isFetching} onClick={refresh}>
          {refreshing ? <Spinner /> : <RefreshCw />} Làm mới
        </Button>
        {data && (
          <span className="text-xs text-muted-foreground">
            {data.stale ? "Zernio đang bận, đây là bản lấy lúc " : "Cập nhật lúc "}
            {formatDateTime(data.fetched_at)}
          </span>
        )}
      </div>
      <p className="text-xs text-muted-foreground">
        Gồm cả bài đăng thẳng trên mạng xã hội. Số liệu do Zernio cung cấp, có thể chậm vài giờ.
      </p>
      <FormError message={list.isError ? errorMessage(list.error) : null} />
      {list.isPending && <LoadingRows rows={4} />}
      {data && data.items.length === 0 && (
        <p className="text-sm text-muted-foreground">{pageNo === 1 ? "Trang chưa có bài nào." : "Hết bài."}</p>
      )}
      <div className="grid gap-3 lg:grid-cols-2">
        {data?.items.map((p) => (
          <Card key={p.id} className="gap-3 py-4">
            <CardContent className="space-y-2">
              <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                <span>{formatDateTime(p.published_at)}</span>
                {p.media_count > 0 && <span>· {p.media_count} ảnh / video</span>}
              </div>
              <p className="line-clamp-5 text-sm whitespace-pre-wrap">
                {p.content || <span className="text-muted-foreground">(Bài không có chữ)</span>}
              </p>
              <div className="flex flex-wrap gap-x-3 gap-y-1 text-xs text-muted-foreground">
                {METRICS.filter((m) => p.metrics[m.key] != null).map((m) => (
                  <span key={m.key}>
                    <span className="font-medium text-foreground">{formatNumber(p.metrics[m.key]!)}</span> {m.label}
                  </span>
                ))}
              </div>
              <div className="flex flex-wrap gap-2">
                {p.url && (
                  <a
                    className={buttonVariants({ variant: "ghost", size: "sm" })}
                    href={p.url}
                    target="_blank"
                    rel="noreferrer"
                  >
                    Xem bài <ExternalLink />
                  </a>
                )}
                {page.can_edit && p.content && (
                  <Button variant="ghost" size="sm" onClick={() => onReuse(p.content)}>
                    <Copy /> Dùng lại nội dung
                  </Button>
                )}
              </div>
            </CardContent>
          </Card>
        ))}
      </div>
      {data && (pageNo > 1 || data.has_more) && (
        <div className="flex items-center justify-center gap-2">
          <Button
            variant="outline"
            size="sm"
            disabled={pageNo === 1 || list.isFetching}
            onClick={() => setPageNo((n) => n - 1)}
          >
            <ChevronLeft /> Mới hơn
          </Button>
          <span className="text-sm text-muted-foreground">Trang {pageNo}</span>
          <Button
            variant="outline"
            size="sm"
            disabled={!data.has_more || list.isFetching}
            onClick={() => setPageNo((n) => n + 1)}
          >
            Cũ hơn <ChevronRight />
          </Button>
        </div>
      )}
    </div>
  );
}
