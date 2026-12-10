import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { AlertTriangle, ExternalLink, KeyRound, Link2, Plus, RefreshCw, Trash2, Unplug } from "lucide-react";
import { toast } from "sonner";
import { ApiError, api, errorMessage, unwrap } from "@/api/client";
import { Field, FormError, FormNotice } from "@/components/auth-layout";
import { BrandIcon } from "@/components/brand-icon";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { PageHeader } from "@/components/page-header";
import { useWithReauth } from "@/components/reauth";
import { RowMenu } from "@/components/row-menu";
import { LoadingRows } from "@/components/states";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Avatar, AvatarFallback } from "@/components/ui/avatar";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import {
  type ChannelView,
  type ChannelsPage,
  FEATURE_LABEL,
  type PlatformView,
  type ZernioAccount,
  type ZernioKey,
  channelsQuery,
  zernioAccountsQuery,
} from "@/lib/channels";
import { chainQuery } from "@/lib/org";

type Search = { connected?: string; connect_error?: string };

/**
 * Kênh kết nối: người dùng chỉ thấy mạng xã hội, bấm "Kết nối" → trang cấp quyền của mạng xã hội → quay về.
 * Key Zernio (mục cuối trang, chỉ chủ doanh nghiệp): thêm bao nhiêu cũng được, hệ thống tự chọn key còn chỗ.
 */
export const Route = createFileRoute("/_app/c/$chainId/channels")({
  validateSearch: (s: Record<string, unknown>): Search => ({
    connected: typeof s.connected === "string" ? s.connected : undefined,
    connect_error: typeof s.connect_error === "string" ? s.connect_error : undefined,
  }),
  component: ChannelsRoute,
});

function ChannelsRoute() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  if (!chain.menus.some((m) => m.key === "channels")) {
    return <FormNotice message="Bạn không có quyền xem Kênh kết nối." />;
  }
  return <ChannelsScreen chainId={chainId} />;
}

/** Thêm key xong thì làm tiếp việc đang dở (kết nối nền tảng vừa bấm). */
type KeyPrompt = { reason?: string; then?: string };

function ChannelsScreen({ chainId }: { chainId: string }) {
  const search = Route.useSearch();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const page = useQuery(channelsQuery(chainId));
  const [keyPrompt, setKeyPrompt] = useState<KeyPrompt | null>(null);
  const [disconnecting, setDisconnecting] = useState<ChannelView | null>(null);
  const owner = page.data?.can_manage ?? false;
  // Trang đã nối sẵn trên Zernio (từ trước / ứng dụng khác) → hiện để dùng luôn, và biết chỗ miễn phí đang bị ai chiếm.
  const existing = useQuery({ ...zernioAccountsQuery(chainId), enabled: owner && (page.data?.keys.length ?? 0) > 0 });
  const existingAccounts = existing.data?.accounts ?? [];

  const setPage = (data: ChannelsPage) => {
    queryClient.setQueryData(channelsQuery(chainId).queryKey, data);
    void queryClient.invalidateQueries({ queryKey: zernioAccountsQuery(chainId).queryKey });
  };

  // Mạng xã hội đưa về (?connected= / ?connect_error=) → báo 1 lần rồi xoá khỏi địa chỉ.
  useEffect(() => {
    if (!search.connected && !search.connect_error) return;
    if (search.connected) {
      const name = page.data?.platforms.find((p) => p.key === search.connected)?.name ?? search.connected;
      toast.success(`Đã kết nối ${name}.`, { id: "connect-result" });
    }
    if (search.connect_error) toast.error(search.connect_error, { id: "connect-result", duration: 10_000 });
    navigate({ to: "/c/$chainId/channels", params: { chainId }, search: {}, replace: true });
  }, [search.connected, search.connect_error, page.data, navigate, chainId]);

  const connect = useMutation({
    mutationFn: async (platform: string) =>
      unwrap(
        await api.POST("/api/chains/{chain_id}/channels/connect", {
          params: { path: { chain_id: chainId } },
          body: { platform },
        }),
      ),
    // Cả trang sang mạng xã hội; cấp quyền xong quay về trang này.
    onSuccess: ({ url }) => window.location.assign(url),
    onError: (err, platform) => {
      if (err instanceof ApiError && (err.code === "no_key" || err.code === "no_capacity")) {
        setKeyPrompt({ reason: err.message, then: platform });
        return;
      }
      toast.error(errorMessage(err));
    },
  });

  const disconnect = useMutation({
    mutationFn: async (c: ChannelView) =>
      unwrap(
        await api.DELETE("/api/chains/{chain_id}/channels/{channel_id}", {
          params: { path: { chain_id: chainId, channel_id: c.id } },
        }),
      ),
    onSuccess: (data, c) => {
      setPage(data);
      toast.success(`Đã ngắt ${c.name}.`);
    },
    onError: (err) => toast.error(errorMessage(err)),
  });

  const adopt = useMutation({
    mutationFn: async (a: ZernioAccount) =>
      unwrap(
        await api.POST("/api/chains/{chain_id}/channels/use-existing", {
          params: { path: { chain_id: chainId } },
          body: { key_id: a.key_id, account_id: a.account_id },
        }),
      ),
    onSuccess: (data, a) => {
      setPage(data);
      toast.success(`Đã kết nối ${a.name}.`);
    },
    onError: (err) => {
      toast.error(errorMessage(err));
      void existing.refetch();
    },
  });

  const data = page.data;
  const startConnect = (platform: string) => {
    // Chưa có key nào → hướng dẫn thêm key trước, thêm xong tự kết nối tiếp.
    if (data && data.keys.length === 0) setKeyPrompt({ then: platform });
    else connect.mutate(platform);
  };

  return (
    <div className="space-y-6">
      <PageHeader
        title="Kênh kết nối"
        description="Kết nối mạng xã hội để gom tin nhắn, bình luận của khách về một nơi."
      />
      {page.isPending && <LoadingRows rows={3} />}
      <FormError message={page.isError ? errorMessage(page.error) : null} />
      {data && (
        <>
          {!owner && <FormNotice message="Chỉ chủ doanh nghiệp kết nối hoặc ngắt kết nối kênh." />}
          {owner && !data.receiving_ready && (
            <Alert>
              <AlertTriangle />
              <AlertTitle>Máy chủ chưa nhận được tin từ mạng xã hội</AlertTitle>
              <AlertDescription>
                Kết nối vẫn làm được, nhưng tin nhắn chỉ về khi máy chủ có địa chỉ https công khai (PUBLIC_BASE_URL).
              </AlertDescription>
            </Alert>
          )}
          <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
            {data.platforms.map((p) => (
              <PlatformCard
                key={p.key}
                platform={p}
                owner={owner}
                busy={connect.isPending && connect.variables === p.key}
                disabled={connect.isPending}
                onConnect={() => startConnect(p.key)}
                onDisconnect={setDisconnecting}
                existing={existingAccounts.filter((a) => a.platform === p.key)}
                using={adopt.isPending ? adopt.variables?.account_id : undefined}
                onUseExisting={(a) => adopt.mutate(a)}
              />
            ))}
          </div>
          {owner && existing.data && existing.data.failed_keys.length > 0 && (
            <FormNotice
              message={`Chưa đọc được danh sách trang trên Zernio của key: ${existing.data.failed_keys.join(", ")}.`}
            />
          )}
          {owner && <KeysSection chainId={chainId} page={data} onPage={setPage} onAdd={() => setKeyPrompt({})} />}
        </>
      )}

      {keyPrompt && data && (
        <AddKeyDialog
          chainId={chainId}
          prompt={keyPrompt}
          occupied={keyPrompt.then ? existingAccounts : []}
          freePerKey={data.free_per_key}
          encryptionReady={data.encryption_ready}
          onCancel={() => setKeyPrompt(null)}
          onDone={(next) => {
            const count = (pg: ChannelsPage) => pg.platforms.reduce((n, p) => n + p.channels.length, 0);
            const loaded = count(next) - count(data);
            const target = (pg: ChannelsPage) =>
              pg.platforms.find((p) => p.key === keyPrompt.then)?.channels.length ?? 0;
            setPage(next);
            setKeyPrompt(null);
            toast.success(
              loaded > 0 ? `Đã thêm key Zernio, tải về ${loaded} trang đã kết nối sẵn.` : "Đã thêm key Zernio.",
            );
            // Key mang theo sẵn trang của nền tảng vừa bấm → hiện trang đó, không mở cấp quyền nữa
            // (muốn thêm trang khác thì bấm "Thêm tài khoản").
            if (keyPrompt.then && target(next) === target(data)) connect.mutate(keyPrompt.then);
          }}
        />
      )}

      <ConfirmDialog
        open={disconnecting !== null}
        title={`Ngắt kết nối ${disconnecting?.name ?? ""}?`}
        description="Tin nhắn, bình luận mới của tài khoản này sẽ không về nữa. Hội thoại cũ vẫn giữ. Kết nối lại bất cứ lúc nào."
        confirmLabel="Ngắt kết nối"
        destructive
        onCancel={() => setDisconnecting(null)}
        onConfirm={() => {
          if (disconnecting) disconnect.mutate(disconnecting);
          setDisconnecting(null);
        }}
      />
    </div>
  );
}

function PlatformCard(props: {
  platform: PlatformView;
  owner: boolean;
  busy: boolean;
  disabled: boolean;
  onConnect: () => void;
  onDisconnect: (c: ChannelView) => void;
  existing: ZernioAccount[];
  /** account_id đang được "Dùng trang này". */
  using?: string;
  onUseExisting: (a: ZernioAccount) => void;
}) {
  const p = props.platform;
  const has = p.channels.length > 0;
  return (
    <Card className={p.available ? undefined : "opacity-70"}>
      <CardHeader>
        <div className="flex items-start gap-3">
          <BrandIcon platform={p.key} />
          <div className="min-w-0 space-y-1">
            <CardTitle className="flex flex-wrap items-center gap-2">
              {p.name}
              {!p.available && <Badge variant="secondary">Sắp có</Badge>}
              {has && <Badge variant="outline">{p.channels.length} đã nối</Badge>}
            </CardTitle>
            <CardDescription>{p.summary}</CardDescription>
          </div>
        </div>
      </CardHeader>
      <CardContent className="grid flex-1 content-start gap-3">
        <div className="flex flex-wrap gap-1.5">
          {p.features.map((f) => (
            <Badge key={f} variant="secondary" className="font-normal">
              {FEATURE_LABEL[f]}
            </Badge>
          ))}
        </div>
        {p.channels.map((c) => (
          <ChannelRow
            key={c.id}
            channel={c}
            owner={props.owner}
            onReconnect={props.onConnect}
            onDisconnect={() => props.onDisconnect(c)}
          />
        ))}
        {props.owner && props.existing.length > 0 && (
          <div className="grid gap-2">
            <p className="text-xs font-medium text-muted-foreground">Đã kết nối sẵn trên Zernio</p>
            {props.existing.map((a) => (
              <ExistingRow
                key={`${a.key_id}:${a.account_id}`}
                account={a}
                busy={props.using === a.account_id}
                disabled={props.using !== undefined}
                onUse={() => props.onUseExisting(a)}
              />
            ))}
          </div>
        )}
      </CardContent>
      {props.owner && p.available && (
        <CardFooter>
          <Button variant={has ? "outline" : "default"} disabled={props.disabled} onClick={props.onConnect}>
            {props.busy ? <Spinner /> : has ? <Plus /> : <ExternalLink />}
            {has ? "Thêm tài khoản" : "Kết nối"}
          </Button>
        </CardFooter>
      )}
    </Card>
  );
}

function ChannelRow(props: {
  channel: ChannelView;
  owner: boolean;
  onReconnect: () => void;
  onDisconnect: () => void;
}) {
  const c = props.channel;
  const lost = c.status === "error";
  return (
    <div className="flex items-center gap-3 rounded-lg border p-2.5">
      <Avatar className="size-8">
        <AvatarFallback>{c.name.slice(0, 1).toUpperCase()}</AvatarFallback>
      </Avatar>
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm font-medium">{c.name}</p>
        {lost ? (
          <p className="text-xs text-destructive">{c.status_detail ?? "Mất kết nối"}</p>
        ) : (
          c.username && <p className="truncate text-xs text-muted-foreground">@{c.username}</p>
        )}
      </div>
      {lost && <Badge variant="destructive">Mất kết nối</Badge>}
      {props.owner && (
        <RowMenu label={`Thao tác với ${c.name}`}>
          {lost && (
            <DropdownMenuItem onClick={props.onReconnect}>
              <RefreshCw /> Kết nối lại
            </DropdownMenuItem>
          )}
          <DropdownMenuItem variant="destructive" onClick={props.onDisconnect}>
            <Unplug /> Ngắt kết nối
          </DropdownMenuItem>
        </RowMenu>
      )}
    </div>
  );
}

function ExistingRow(props: { account: ZernioAccount; busy: boolean; disabled: boolean; onUse: () => void }) {
  const a = props.account;
  return (
    <div className="flex items-center gap-3 rounded-lg border border-dashed p-2.5">
      <Avatar className="size-8">
        <AvatarFallback>{a.name.slice(0, 1).toUpperCase()}</AvatarFallback>
      </Avatar>
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm font-medium">{a.name}</p>
        <p className="truncate text-xs text-muted-foreground">
          {a.taken ? "Đang dùng ở doanh nghiệp khác" : `Key ${a.key_name} · chưa dùng ở đây`}
        </p>
      </div>
      {!a.taken && (
        <Button size="sm" variant="outline" disabled={props.disabled} onClick={props.onUse}>
          {props.busy ? <Spinner /> : <Link2 />} Dùng trang này
        </Button>
      )}
    </div>
  );
}

function KeysSection(props: {
  chainId: string;
  page: ChannelsPage;
  onPage: (p: ChannelsPage) => void;
  onAdd: () => void;
}) {
  const withReauth = useWithReauth();
  const [removing, setRemoving] = useState<ZernioKey | null>(null);
  const params = (k: ZernioKey) => ({ path: { chain_id: props.chainId, key_id: k.id } });

  const remove = useMutation({
    mutationFn: (k: ZernioKey) =>
      withReauth(async () =>
        unwrap(await api.DELETE("/api/chains/{chain_id}/zernio-keys/{key_id}", { params: params(k) })),
      ),
    onSuccess: (data, k) => {
      props.onPage(data);
      toast.success(`Đã gỡ key ${k.name}.`);
    },
    onError: (err) => toast.error(errorMessage(err)),
  });
  const retry = useMutation({
    mutationFn: async (k: ZernioKey) =>
      unwrap(await api.POST("/api/chains/{chain_id}/zernio-keys/{key_id}/webhook", { params: params(k) })),
    onSuccess: (data, k) => {
      props.onPage(data);
      const fresh = data.keys.find((x) => x.id === k.id);
      if (fresh?.receiving) toast.success("Đã đăng ký nhận tin.");
      else toast.error(fresh?.webhook_error ?? "Chưa đăng ký nhận tin được.");
    },
    onError: (err) => toast.error(errorMessage(err)),
  });

  const keys = props.page.keys;
  return (
    <section className="space-y-3">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div className="space-y-1">
          <h2 className="text-lg font-semibold">Key Zernio</h2>
          <p className="text-sm text-muted-foreground">
            Mạng xã hội kết nối qua Zernio. Mỗi tài khoản Zernio miễn phí {props.page.free_per_key} kết nối; cần thêm
            thì thêm key của tài khoản khác, hệ thống tự chọn key còn chỗ.
          </p>
        </div>
        <Button variant="outline" onClick={props.onAdd}>
          <Plus /> Thêm key
        </Button>
      </div>
      {keys.length === 0 ? (
        <p className="rounded-lg border border-dashed p-4 text-sm text-muted-foreground">
          Chưa có key nào. Bấm "Kết nối" ở một mạng xã hội, hệ thống sẽ hướng dẫn thêm key.
        </p>
      ) : (
        <div className="overflow-hidden rounded-lg border">
          <Table>
            <TableHeader>
              <TableRow className="bg-muted/50 hover:bg-muted/50">
                <TableHead className="pl-4">Key</TableHead>
                <TableHead>Đang dùng</TableHead>
                <TableHead>Nhận tin</TableHead>
                <TableHead className="w-12" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {keys.map((k) => (
                <TableRow key={k.id}>
                  <TableCell className="pl-4">
                    <div className="flex items-center gap-3">
                      <KeyRound className="size-4 shrink-0 text-muted-foreground" />
                      <div className="min-w-0">
                        <p className="flex items-center gap-2 font-medium">
                          {k.name}
                          {k.status === "invalid" && <Badge variant="destructive">Zernio từ chối</Badge>}
                        </p>
                        <p className="font-mono text-xs text-muted-foreground">••••{k.key_hint}</p>
                      </div>
                    </div>
                  </TableCell>
                  <TableCell>
                    <span className="flex items-center gap-2">
                      {k.channel_count} kết nối
                      {k.full && <Badge variant="secondary">Hết chỗ miễn phí</Badge>}
                    </span>
                  </TableCell>
                  <TableCell className="max-w-72 whitespace-normal">
                    {k.receiving ? (
                      <Badge variant="outline">Đang nhận tin</Badge>
                    ) : (
                      <span className="text-xs text-destructive">{k.webhook_error ?? "Chưa nhận tin"}</span>
                    )}
                  </TableCell>
                  <TableCell className="pr-4 text-right">
                    <RowMenu label={`Thao tác với ${k.name}`}>
                      {!k.receiving && (
                        <DropdownMenuItem disabled={retry.isPending} onClick={() => retry.mutate(k)}>
                          <RefreshCw /> Thử đăng ký nhận tin lại
                        </DropdownMenuItem>
                      )}
                      <DropdownMenuItem variant="destructive" onClick={() => setRemoving(k)}>
                        <Trash2 /> Gỡ key
                      </DropdownMenuItem>
                    </RowMenu>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      )}
      <ConfirmDialog
        open={removing !== null}
        title={`Gỡ key ${removing?.name ?? ""}?`}
        description={
          removing && removing.channel_count > 0
            ? `${removing.channel_count} kênh đang dùng key này sẽ bị ngắt kết nối. Hội thoại cũ vẫn giữ.`
            : "Key sẽ bị xoá khỏi hệ thống."
        }
        confirmLabel="Gỡ key"
        destructive
        onCancel={() => setRemoving(null)}
        onConfirm={() => {
          if (removing) remove.mutate(removing);
          setRemoving(null);
        }}
      />
    </section>
  );
}

function AddKeyDialog(props: {
  chainId: string;
  prompt: KeyPrompt;
  /** Trang có sẵn trên Zernio đang chiếm chỗ miễn phí của các key. */
  occupied: ZernioAccount[];
  freePerKey: number;
  encryptionReady: boolean;
  onCancel: () => void;
  onDone: (page: ChannelsPage) => void;
}) {
  const withReauth = useWithReauth();
  const [name, setName] = useState("");
  const [key, setKey] = useState("");
  const save = useMutation({
    mutationFn: () =>
      withReauth(async () =>
        unwrap(
          await api.POST("/api/chains/{chain_id}/zernio-keys", {
            params: { path: { chain_id: props.chainId } },
            body: { name: name.trim() || "Tài khoản Zernio", api_key: key.trim() },
          }),
        ),
      ),
    onSuccess: props.onDone,
  });
  return (
    <Dialog open onOpenChange={(open) => !open && props.onCancel()}>
      <DialogContent className="sm:max-w-lg">
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <DialogHeader>
            <DialogTitle>{props.prompt.then ? "Cần 1 bước trước khi kết nối" : "Thêm key Zernio"}</DialogTitle>
            <DialogDescription>
              {props.prompt.reason ?? "Mạng xã hội kết nối qua Zernio, chỉ cần làm 1 lần."}
            </DialogDescription>
          </DialogHeader>
          {props.occupied.length > 0 && (
            <Alert>
              <AlertTriangle />
              <AlertTitle>Chỗ miễn phí đang dùng cho</AlertTitle>
              <AlertDescription>
                {props.occupied.map((a) => a.name).join(", ")}. Nếu là trang của bạn, đóng hộp này và bấm "Dùng trang
                này" ở thẻ mạng xã hội; hoặc gỡ bớt trên zernio.com rồi kết nối lại.
              </AlertDescription>
            </Alert>
          )}
          <ol className="list-decimal space-y-1 pl-5 text-sm text-muted-foreground">
            <li>
              Tạo tài khoản miễn phí ở{" "}
              <a
                className="font-medium text-foreground underline underline-offset-2"
                href="https://zernio.com"
                target="_blank"
                rel="noreferrer"
              >
                zernio.com
              </a>{" "}
              (mỗi tài khoản {props.freePerKey} kết nối miễn phí).
            </li>
            <li>Vào API Keys → tạo key có quyền đầy đủ → sao chép.</li>
            <li>Dán vào đây. Key được mã hoá, không ai xem lại được.</li>
          </ol>
          {!props.encryptionReady && (
            <FormError message="Máy chủ chưa có khoá mã hoá (TOKEN_ENCRYPTION_KEYS) nên chưa lưu được key. Báo quản trị viên." />
          )}
          <Field id="zernio-key" label="API key">
            <Input
              id="zernio-key"
              type="password"
              autoComplete="off"
              required
              placeholder="sk_…"
              value={key}
              onChange={(e) => setKey(e.target.value)}
            />
          </Field>
          <Field id="zernio-name" label="Tên gợi nhớ" hint="Không bắt buộc, vd email tài khoản Zernio.">
            <Input id="zernio-name" maxLength={60} value={name} onChange={(e) => setName(e.target.value)} />
          </Field>
          <FormError message={save.isError ? errorMessage(save.error) : null} />
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={props.onCancel}>
              Huỷ
            </Button>
            <Button type="submit" disabled={save.isPending || !props.encryptionReady}>
              {save.isPending && <Spinner />} {props.prompt.then ? "Lưu và kết nối" : "Lưu key"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
