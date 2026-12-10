import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { AlertTriangle, CheckCircle2, KeyRound, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { api, errorMessage, unwrap } from "@/api/client";
import { AgentSectionHeader } from "@/components/agent-tabs";
import { Field, FormError } from "@/components/auth-layout";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { useWithReauth } from "@/components/reauth";
import { SimpleSelect } from "@/components/simple-select";
import { LoadingRows } from "@/components/states";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import { type AiProvider, type ChainAiKeyView, chainAiKeyQuery } from "@/lib/ai-key";
import { chainQuery } from "@/lib/org";

export const Route = createFileRoute("/_app/c/$chainId/ai-key")({
  component: AiKeyPage,
});

const when = (iso?: string | null) => (iso ? new Date(iso).toLocaleString("vi-VN") : null);

function AiKeyPage() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const view = useQuery({ ...chainAiKeyQuery(chainId), enabled: chain.me.is_owner });
  if (!chain.me.is_owner) {
    return <p className="text-sm text-muted-foreground">Chỉ chủ doanh nghiệp quản lý key AI riêng.</p>;
  }
  return (
    <div className="space-y-6">
      <AgentSectionHeader chainId={chainId} current="ai-key" />
      <FormError message={view.isError ? errorMessage(view.error) : null} />
      {view.isPending && <LoadingRows rows={2} />}
      {view.data && <AiKeyForm chainId={chainId} view={view.data} />}
    </div>
  );
}

function AiKeyForm(props: { chainId: string; view: ChainAiKeyView }) {
  const { view, chainId } = props;
  const queryClient = useQueryClient();
  const withReauth = useWithReauth();
  const saved = view.key;
  const [kind, setKind] = useState<AiProvider>(saved?.kind ?? "openai");
  const kindInfo = view.kinds.find((k) => k.kind === kind);
  const [baseUrl, setBaseUrl] = useState(saved?.kind === "openai_compatible" ? saved.base_url : "");
  const [model, setModel] = useState(saved?.model ?? kindInfo?.default_model ?? "");
  const [apiKey, setApiKey] = useState("");
  const [enabled, setEnabled] = useState(saved?.enabled ?? true);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const keepKey = Boolean(saved && saved.kind === kind);

  useEffect(() => {
    // Đổi loại → gợi ý model mặc định của loại đó.
    if (saved?.kind !== kind) setModel(view.kinds.find((k) => k.kind === kind)?.default_model ?? "");
  }, [kind, saved?.kind, view.kinds]);

  const body = () => ({
    kind,
    base_url: kind === "openai_compatible" ? baseUrl.trim() : null,
    model: model.trim(),
    api_key: apiKey.trim() || null,
  });
  const done = (v: ChainAiKeyView) => {
    queryClient.setQueryData(chainAiKeyQuery(chainId).queryKey, v);
    setApiKey("");
  };
  const save = useMutation({
    mutationFn: () =>
      withReauth(async () =>
        unwrap(
          await api.PUT("/api/chains/{chain_id}/ai-key", {
            params: { path: { chain_id: chainId } },
            body: { ...body(), enabled },
          }),
        ),
      ),
    onSuccess: (v) => {
      done(v);
      toast.success(v.key?.enabled ? "Đã lưu. Agent sẽ dùng key AI riêng." : "Đã lưu (đang tắt key riêng).");
    },
  });
  const test = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.POST("/api/chains/{chain_id}/ai-key/test", {
          params: { path: { chain_id: chainId } },
          body: body(),
        }),
      ),
  });
  const remove = useMutation({
    mutationFn: () =>
      withReauth(async () =>
        unwrap(await api.DELETE("/api/chains/{chain_id}/ai-key", { params: { path: { chain_id: chainId } } })),
      ),
    onSuccess: (v) => {
      done(v);
      setConfirmDelete(false);
      toast.success("Đã xoá key riêng. Agent dùng lại AI của hệ thống.");
    },
  });

  return (
    <div className="grid gap-6 lg:grid-cols-[1fr_20rem]">
      <Card>
        <form
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              <KeyRound className="size-4" /> Key AI riêng của doanh nghiệp
            </CardTitle>
            <CardDescription>
              Dùng key của nhà cung cấp AI bạn đã mua (OpenAI, Claude, Gemini…). Khi bật, mọi agent của doanh nghiệp gọi
              AI bằng key này: không trừ hạn mức chung của hệ thống, chi phí tính vào tài khoản của bạn.
            </CardDescription>
          </CardHeader>
          <CardContent className="grid gap-4">
            {!view.encryption_ready && (
              <FormError message="Máy chủ chưa có khoá mã hoá (TOKEN_ENCRYPTION_KEYS) nên chưa lưu được key. Báo quản trị viên." />
            )}
            <Field id="ai-kind" label="Nhà cung cấp">
              <SimpleSelect
                id="ai-kind"
                value={kind}
                onChange={setKind}
                options={view.kinds.map((k) => ({ value: k.kind, label: k.label }))}
              />
            </Field>
            {kind === "openai_compatible" && (
              <Field
                id="ai-url"
                label="Địa chỉ API"
                hint="Vd https://api.deepseek.com/v1, https://openrouter.ai/api/v1"
              >
                <Input
                  id="ai-url"
                  required
                  placeholder="https://…"
                  value={baseUrl}
                  onChange={(e) => setBaseUrl(e.target.value)}
                />
              </Field>
            )}
            <Field
              id="ai-model"
              label="Model"
              hint={kindInfo?.default_model ? `Gợi ý: ${kindInfo.default_model}` : undefined}
            >
              <Input id="ai-model" required value={model} onChange={(e) => setModel(e.target.value)} />
            </Field>
            <Field
              id="ai-key"
              label="API key"
              hint={
                keepKey
                  ? `Đang lưu key …${saved?.key_hint}. Để trống = giữ key cũ.`
                  : "Key được mã hoá, không ai xem lại được."
              }
            >
              <Input
                id="ai-key"
                type="password"
                autoComplete="off"
                required={!keepKey}
                value={apiKey}
                onChange={(e) => setApiKey(e.target.value)}
              />
            </Field>
            <div className="flex items-center gap-3">
              <Switch id="ai-enabled" checked={enabled} onCheckedChange={setEnabled} />
              <Label htmlFor="ai-enabled">Dùng key riêng cho agent</Label>
            </div>
            {test.data &&
              (test.data.ok ? (
                <Alert>
                  <CheckCircle2 />
                  <AlertTitle>Kết nối được ({test.data.latency_ms} ms)</AlertTitle>
                  <AlertDescription>AI trả lời: {test.data.reply}</AlertDescription>
                </Alert>
              ) : (
                <FormError message={`Không gọi được: ${test.data.error ?? "lỗi"}`} />
              ))}
            <FormError message={test.isError ? errorMessage(test.error) : null} />
            <FormError message={save.isError ? errorMessage(save.error) : null} />
          </CardContent>
          <CardFooter className="flex flex-wrap gap-2">
            <Button type="submit" disabled={save.isPending || !view.encryption_ready}>
              {save.isPending && <Spinner />} Lưu
            </Button>
            <Button type="button" variant="outline" disabled={test.isPending} onClick={() => test.mutate()}>
              {test.isPending && <Spinner />} Thử kết nối
            </Button>
            {saved && (
              <Button
                type="button"
                variant="ghost"
                className="ml-auto text-destructive"
                onClick={() => setConfirmDelete(true)}
              >
                <Trash2 /> Xoá key riêng
              </Button>
            )}
          </CardFooter>
        </form>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle className="text-base">Đang dùng</CardTitle>
        </CardHeader>
        <CardContent className="space-y-3 text-sm">
          {saved?.enabled ? (
            <>
              <Badge>Key riêng</Badge>
              <p>
                {view.kinds.find((k) => k.kind === saved.kind)?.label} · {saved.model} · …{saved.key_hint}
              </p>
              {saved.last_used_at && <p className="text-muted-foreground">Dùng gần nhất: {when(saved.last_used_at)}</p>}
            </>
          ) : (
            <>
              <Badge variant="secondary">AI của hệ thống</Badge>
              <p className="text-muted-foreground">Agent đang dùng AI chung do quản trị viên cấu hình (có hạn mức).</p>
            </>
          )}
          {saved?.last_error && (
            <Alert variant="destructive">
              <AlertTriangle />
              <AlertTitle>Lỗi gần nhất {when(saved.last_error_at)}</AlertTitle>
              <AlertDescription>{saved.last_error}</AlertDescription>
            </Alert>
          )}
          <p className="text-muted-foreground">
            Key riêng lỗi (hết tiền, sai key) thì agent chuyển tin cho nhân viên, không tự chuyển sang AI hệ thống.
          </p>
        </CardContent>
      </Card>
      <ConfirmDialog
        open={confirmDelete}
        title="Xoá key AI riêng?"
        description="Agent sẽ dùng lại AI của hệ thống (có hạn mức chung)."
        confirmLabel="Xoá key"
        destructive
        onConfirm={() => remove.mutate()}
        onCancel={() => setConfirmDelete(false)}
      />
    </div>
  );
}
