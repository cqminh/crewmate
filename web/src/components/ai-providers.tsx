import { createContext, useContext, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { errorMessage } from "@/api/client";
import { ArrowDown, ArrowUp, KeyRound, Pencil, Plug, Plus, Server, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { Field, FormError, FormNotice } from "@/components/auth-layout";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { useWithReauth } from "@/components/reauth";
import { RowMenu } from "@/components/row-menu";
import { SimpleSelect } from "@/components/simple-select";
import { EmptyState } from "@/components/states";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { DropdownMenuItem, DropdownMenuSeparator } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { AiKey, AiProvider, AiProviderKind, AiProvidersPage, ProvidersApi } from "@/lib/ai-providers";
import { formatDateTime, formatNumber } from "@/lib/audit";

/** Quản lý nhà cung cấp AI + key: dùng chung cho AI hệ thống (admin) và key AI riêng của doanh nghiệp (chủ). */
const ApiContext = createContext<ProvidersApi | null>(null);

function useProvidersApi(): ProvidersApi {
  const v = useContext(ApiContext);
  if (!v) throw new Error("thiếu ProvidersApi");
  return v;
}

type Confirm = { kind: "provider"; provider: AiProvider } | { kind: "key"; provider: AiProvider; key: AiKey };

/** Gọi API đổi dữ liệu (hỏi lại mật khẩu khi cần), cập nhật danh sách bằng dữ liệu server trả về. */
function useProvidersMutation<T>(fn: (input: T) => Promise<AiProvidersPage>, success: (input: T) => string) {
  const queryClient = useQueryClient();
  const withReauth = useWithReauth();
  const { queryKey } = useProvidersApi();
  return useMutation({
    mutationFn: (input: T) => withReauth(() => fn(input)),
    onSuccess: (data, input) => {
      queryClient.setQueryData(queryKey, data);
      toast.success(success(input));
    },
    onError: (err) => toast.error(errorMessage(err)),
  });
}

export function AiProvidersManager(props: {
  api: ProvidersApi;
  data: AiProvidersPage;
  /** Câu khi chưa có nhà cung cấp nào. */
  emptyHint: string;
}) {
  return (
    <ApiContext.Provider value={props.api}>
      <Manager data={props.data} emptyHint={props.emptyHint} />
    </ApiContext.Provider>
  );
}

function Manager({ data, emptyHint }: { data: AiProvidersPage; emptyHint: string }) {
  const api = useProvidersApi();
  const [editing, setEditing] = useState<AiProvider | "new" | null>(null);
  const [addingKey, setAddingKey] = useState<AiProvider | null>(null);
  const [confirm, setConfirm] = useState<Confirm | null>(null);

  const remove = useProvidersMutation(
    (c: Confirm) => (c.kind === "provider" ? api.remove(c.provider.id) : api.deleteKey(c.provider.id, c.key.id)),
    (c) => (c.kind === "provider" ? `Đã xoá ${c.provider.name}` : `Đã xoá key ${c.key.label}`),
  );

  return (
    <div className="space-y-4">
      <div className="flex justify-end">
        <Button onClick={() => setEditing("new")}>
          <Plus /> Thêm nhà cung cấp
        </Button>
      </div>
      {!data.encryption_ready && (
        <FormNotice message="Máy chủ chưa có TOKEN_ENCRYPTION_KEYS nên chưa lưu được key. Thêm khoá vào .env rồi chạy lại server." />
      )}
      {data.providers.length === 0 && (
        <EmptyState icon={Server} title="Chưa có nhà cung cấp nào" description={emptyHint} />
      )}
      {data.providers.map((p, i) => (
        <ProviderCard
          key={p.id}
          provider={p}
          index={i}
          count={data.providers.length}
          encryptionReady={data.encryption_ready}
          onEdit={() => setEditing(p)}
          onAddKey={() => setAddingKey(p)}
          onDelete={() => setConfirm({ kind: "provider", provider: p })}
          onDeleteKey={(k) => setConfirm({ kind: "key", provider: p, key: k })}
        />
      ))}

      {editing && (
        <ProviderDialog
          kinds={data.kinds}
          fixedBaseUrl={data.fixed_base_url}
          editing={editing === "new" ? null : editing}
          onClose={() => setEditing(null)}
        />
      )}
      {addingKey && <KeyDialog provider={addingKey} onClose={() => setAddingKey(null)} />}
      <ConfirmDialog
        open={confirm !== null}
        title={
          confirm?.kind === "provider" ? `Xoá nhà cung cấp ${confirm.provider.name}?` : `Xoá key ${confirm?.key.label}?`
        }
        description={
          confirm?.kind === "provider"
            ? "Mọi key của nhà cung cấp này bị xoá theo. Số liệu sử dụng cũ vẫn giữ trong báo cáo."
            : "Key bị xoá khỏi hệ thống, không khôi phục được. Số liệu sử dụng cũ vẫn giữ trong báo cáo."
        }
        confirmLabel="Xoá"
        destructive
        onCancel={() => setConfirm(null)}
        onConfirm={() => {
          if (confirm) remove.mutate(confirm);
          setConfirm(null);
        }}
      />
    </div>
  );
}

function ProviderCard(props: {
  provider: AiProvider;
  index: number;
  count: number;
  encryptionReady: boolean;
  onEdit: () => void;
  onAddKey: () => void;
  onDelete: () => void;
  onDeleteKey: (key: AiKey) => void;
}) {
  const p = props.provider;
  const api = useProvidersApi();

  const toggle = useProvidersMutation(
    (enabled: boolean) => api.update(p.id, { name: p.name, base_url: p.base_url, model: p.model, enabled }),
    (enabled) => (enabled ? `Đã bật ${p.name}` : `Đã tắt ${p.name}`),
  );
  const move = useProvidersMutation(
    (direction: "up" | "down") => api.move(p.id, direction),
    () => "Đã đổi thứ tự dùng",
  );
  const test = useTest(p);

  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex flex-wrap items-center gap-2">
          {p.name}
          <Badge variant="outline">{p.kind_label}</Badge>
          {!p.enabled ? (
            <Badge variant="secondary">Đang tắt</Badge>
          ) : !p.usable ? (
            <Badge variant="destructive">Chưa có key</Badge>
          ) : props.index === 0 ? (
            <Badge>Chính</Badge>
          ) : (
            <Badge variant="secondary">Dự phòng {props.index}</Badge>
          )}
        </CardTitle>
        <CardDescription className="break-all">
          Model <span className="font-medium text-foreground">{p.model}</span> · {p.base_url}
        </CardDescription>
        <CardAction className="flex items-center gap-2">
          <Switch
            aria-label={p.enabled ? "Tắt nhà cung cấp" : "Bật nhà cung cấp"}
            checked={p.enabled}
            disabled={toggle.isPending}
            onCheckedChange={(v) => toggle.mutate(v)}
          />
          <RowMenu label={`Thao tác với ${p.name}`}>
            <DropdownMenuItem onClick={props.onEdit}>
              <Pencil /> Sửa
            </DropdownMenuItem>
            <DropdownMenuItem onClick={() => test.mutate(null)}>
              <Plug /> Thử kết nối
            </DropdownMenuItem>
            <DropdownMenuItem disabled={props.index === 0} onClick={() => move.mutate("up")}>
              <ArrowUp /> Dùng trước
            </DropdownMenuItem>
            <DropdownMenuItem disabled={props.index === props.count - 1} onClick={() => move.mutate("down")}>
              <ArrowDown /> Dùng sau
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem variant="destructive" onClick={props.onDelete}>
              <Trash2 /> Xoá
            </DropdownMenuItem>
          </RowMenu>
        </CardAction>
      </CardHeader>
      <CardContent>
        {p.keys.length === 0 ? (
          <p className="rounded-lg border border-dashed px-4 py-6 text-center text-sm text-muted-foreground">
            {p.keyless_ok
              ? "Ollama tự host: chạy được không cần key."
              : "Chưa có key. Thêm ít nhất 1 key để dùng nhà cung cấp này."}
          </p>
        ) : (
          <div className="overflow-hidden rounded-lg border">
            <Table>
              <TableHeader>
                <TableRow className="bg-muted/50 hover:bg-muted/50">
                  <TableHead className="pl-4">Key</TableHead>
                  <TableHead className="text-right">Lượt gọi tháng này</TableHead>
                  <TableHead className="text-right">Token</TableHead>
                  <TableHead>Dùng lần cuối</TableHead>
                  <TableHead>Bật</TableHead>
                  <TableHead />
                </TableRow>
              </TableHeader>
              <TableBody>
                {p.keys.map((k) => (
                  <KeyRow key={k.id} provider={p} k={k} onDelete={() => props.onDeleteKey(k)} />
                ))}
              </TableBody>
            </Table>
          </div>
        )}
      </CardContent>
      <CardFooter className="flex flex-wrap items-center justify-between gap-2">
        <Button variant="outline" size="sm" disabled={!props.encryptionReady} onClick={props.onAddKey}>
          <KeyRound /> Thêm key
        </Button>
        <span className="text-xs text-muted-foreground tabular-nums">
          Tháng này: {formatNumber(p.calls_this_month)} lượt · {formatNumber(p.tokens_this_month)} token
          {test.isPending && (
            <>
              {" "}
              · <Spinner className="inline size-3" /> đang thử…
            </>
          )}
        </span>
      </CardFooter>
    </Card>
  );
}

function KeyRow({ provider, k, onDelete }: { provider: AiProvider; k: AiKey; onDelete: () => void }) {
  const api = useProvidersApi();
  const toggle = useProvidersMutation(
    (enabled: boolean) => api.patchKey(provider.id, k.id, { enabled }),
    (enabled) => (enabled ? `Đã bật key ${k.label}` : `Đã tắt key ${k.label}`),
  );
  const test = useTest(provider);
  return (
    <TableRow>
      <TableCell className="pl-4">
        <div className="font-medium">{k.label}</div>
        <div className="font-mono text-xs text-muted-foreground">•••• {k.key_hint}</div>
      </TableCell>
      <TableCell className="text-right tabular-nums">
        {formatNumber(k.calls_this_month)}
        {k.errors_this_month > 0 && (
          <div className="text-xs text-destructive">{formatNumber(k.errors_this_month)} lỗi</div>
        )}
      </TableCell>
      <TableCell className="text-right tabular-nums">{formatNumber(k.tokens_this_month)}</TableCell>
      <TableCell className="max-w-64 text-sm">
        <div className="text-muted-foreground">{k.last_used_at ? formatDateTime(k.last_used_at) : "Chưa dùng"}</div>
        {k.last_error && k.last_error_at && (
          <div className="truncate text-xs text-destructive" title={k.last_error}>
            Lỗi {formatDateTime(k.last_error_at)}: {k.last_error}
          </div>
        )}
      </TableCell>
      <TableCell>
        <Switch
          aria-label={k.enabled ? "Tắt key" : "Bật key"}
          checked={k.enabled}
          disabled={toggle.isPending}
          onCheckedChange={(v) => toggle.mutate(v)}
        />
      </TableCell>
      <TableCell className="pr-4 text-right">
        {test.isPending ? (
          <Spinner className="ml-auto" />
        ) : (
          <RowMenu label={`Thao tác với key ${k.label}`}>
            <DropdownMenuItem onClick={() => test.mutate(k.id)}>
              <Plug /> Thử kết nối
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem variant="destructive" onClick={onDelete}>
              <Trash2 /> Xoá key
            </DropdownMenuItem>
          </RowMenu>
        )}
      </TableCell>
    </TableRow>
  );
}

/** Thử kết nối (không tính vào lượng dùng); kết quả báo bằng toast. */
function useTest(provider: AiProvider) {
  const api = useProvidersApi();
  return useMutation({
    mutationFn: (keyId: string | null) => api.test(provider.id, keyId),
    onSuccess: (r) =>
      r.ok
        ? toast.success(`Kết nối được (${r.latency_ms} ms)`, { description: `AI trả lời: “${r.reply ?? ""}”` })
        : toast.error("Không kết nối được", { description: r.error ?? undefined }),
    onError: (err) => toast.error(errorMessage(err)),
  });
}

function ProviderDialog(props: {
  kinds: AiProvidersPage["kinds"];
  /** Key riêng của doanh nghiệp: chỉ "Tương thích OpenAI" tự nhập địa chỉ API. */
  fixedBaseUrl: boolean;
  editing: AiProvider | null;
  onClose: () => void;
}) {
  const e = props.editing;
  const api = useProvidersApi();
  const first = props.kinds[0];
  const [kind, setKind] = useState<AiProviderKind>(e?.kind ?? first?.kind ?? "ollama");
  const [name, setName] = useState(e?.name ?? first?.label ?? "");
  const [baseUrl, setBaseUrl] = useState(e?.base_url ?? first?.default_base_url ?? "");
  const [model, setModel] = useState(e?.model ?? first?.default_model ?? "");
  const queryClient = useQueryClient();
  const withReauth = useWithReauth();
  const urlEditable = !props.fixedBaseUrl || kind === "openai_compatible";

  const pickKind = (k: AiProviderKind) => {
    const info = props.kinds.find((x) => x.kind === k);
    setKind(k);
    if (info) {
      setName(info.label);
      setBaseUrl(info.default_base_url);
      setModel(info.default_model);
    }
  };

  const save = useMutation({
    mutationFn: () =>
      withReauth(() =>
        e
          ? api.update(e.id, { name, base_url: baseUrl, model, enabled: e.enabled })
          : api.create({ kind, name, base_url: baseUrl, model, enabled: true }),
      ),
    onSuccess: (data) => {
      queryClient.setQueryData(api.queryKey, data);
      toast.success(e ? "Đã lưu nhà cung cấp" : "Đã thêm nhà cung cấp");
      props.onClose();
    },
  });

  return (
    <Dialog open onOpenChange={(open) => !open && props.onClose()}>
      <DialogContent className="sm:max-w-lg">
        <form
          className="grid gap-4"
          onSubmit={(ev) => {
            ev.preventDefault();
            save.mutate();
          }}
        >
          <DialogHeader>
            <DialogTitle>{e ? `Sửa ${e.name}` : "Thêm nhà cung cấp AI"}</DialogTitle>
            <DialogDescription>
              {e ? "Loại nhà cung cấp không đổi được." : "Thêm xong thì thêm key cho nhà cung cấp này."}
            </DialogDescription>
          </DialogHeader>
          {!e && (
            <Field id="ai-kind" label="Loại">
              <SimpleSelect
                id="ai-kind"
                value={kind}
                onChange={pickKind}
                options={props.kinds.map((k) => ({ value: k.kind, label: k.label }))}
              />
            </Field>
          )}
          <Field id="ai-name" label="Tên hiển thị">
            <Input id="ai-name" required maxLength={60} value={name} onChange={(ev) => setName(ev.target.value)} />
          </Field>
          {urlEditable ? (
            <Field
              id="ai-base-url"
              label="Địa chỉ API"
              hint={
                kind === "openai_compatible" ? "Vd https://api.deepseek.com, https://openrouter.ai/api/v1" : undefined
              }
            >
              <Input id="ai-base-url" required value={baseUrl} onChange={(ev) => setBaseUrl(ev.target.value)} />
            </Field>
          ) : (
            <p className="text-sm text-muted-foreground">
              Địa chỉ API: <span className="break-all">{baseUrl}</span> (địa chỉ chính thức)
            </p>
          )}
          <Field id="ai-model" label="Model" hint="Tên model đúng như nhà cung cấp đặt.">
            <Input id="ai-model" required value={model} onChange={(ev) => setModel(ev.target.value)} />
          </Field>
          <FormError message={save.isError ? errorMessage(save.error) : null} />
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={props.onClose}>
              Huỷ
            </Button>
            <Button type="submit" disabled={save.isPending}>
              {save.isPending && <Spinner />} {e ? "Lưu" : "Thêm"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function KeyDialog({ provider, onClose }: { provider: AiProvider; onClose: () => void }) {
  const api = useProvidersApi();
  const [label, setLabel] = useState(`Key ${provider.keys.length + 1}`);
  const [key, setKey] = useState("");
  const queryClient = useQueryClient();
  const withReauth = useWithReauth();
  const save = useMutation({
    mutationFn: () => withReauth(() => api.addKey(provider.id, { label, api_key: key })),
    onSuccess: (data) => {
      queryClient.setQueryData(api.queryKey, data);
      toast.success(`Đã thêm key cho ${provider.name}`);
      onClose();
    },
  });
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="sm:max-w-md">
        <form
          className="grid gap-4"
          onSubmit={(ev) => {
            ev.preventDefault();
            save.mutate();
          }}
        >
          <DialogHeader>
            <DialogTitle>Thêm key cho {provider.name}</DialogTitle>
            <DialogDescription>Key được mã hoá khi lưu; sau đó chỉ hiện 4 ký tự cuối.</DialogDescription>
          </DialogHeader>
          <Field id="key-label" label="Tên key" hint="Để phân biệt, vd tài khoản nào / ai cấp.">
            <Input id="key-label" required maxLength={60} value={label} onChange={(ev) => setLabel(ev.target.value)} />
          </Field>
          <Field id="key-value" label="Key">
            <Input
              id="key-value"
              type="password"
              autoComplete="off"
              required
              placeholder="Dán key vào đây"
              value={key}
              onChange={(ev) => setKey(ev.target.value)}
            />
          </Field>
          <FormError message={save.isError ? errorMessage(save.error) : null} />
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={onClose}>
              Huỷ
            </Button>
            <Button type="submit" disabled={save.isPending}>
              {save.isPending && <Spinner />} Thêm key
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
