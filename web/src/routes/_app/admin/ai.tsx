import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { api, errorMessage, unwrap } from "@/api/client";
import { Field, FormError, FormNotice } from "@/components/auth-layout";
import { useWithReauth } from "@/components/reauth";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { type AiSettings, aiSettingsQuery } from "@/lib/admin";
import { formatDateTime, formatNumber } from "@/lib/audit";

export const Route = createFileRoute("/_app/admin/ai")({
  component: AiPage,
});

function AiPage() {
  const settings = useQuery(aiSettingsQuery);
  if (settings.isError) return <FormError message={errorMessage(settings.error)} />;
  if (!settings.data) return null;
  return (
    <div className="max-w-3xl space-y-6">
      <AiForm key={settings.data.updated_at} current={settings.data} />
      <TestConnection />
    </div>
  );
}

function AiForm({ current }: { current: AiSettings }) {
  const queryClient = useQueryClient();
  const withReauth = useWithReauth();
  const [baseUrl, setBaseUrl] = useState(current.base_url);
  const [model, setModel] = useState(current.model);
  const [basePrompt, setBasePrompt] = useState(current.base_prompt);
  const [enabled, setEnabled] = useState(current.enabled);
  const [limit, setLimit] = useState(current.monthly_limit?.toString() ?? "");
  const [apiKey, setApiKey] = useState("");
  const [clearKey, setClearKey] = useState(false);
  const [saved, setSaved] = useState(false);

  const save = useMutation({
    mutationFn: () =>
      withReauth(async () =>
        unwrap(
          await api.PUT("/api/admin/ai", {
            body: {
              provider: "ollama",
              base_url: baseUrl,
              model,
              base_prompt: basePrompt,
              enabled,
              monthly_limit: limit.trim() ? Number(limit) : null,
              api_key: apiKey.trim() || null,
              clear_key: clearKey,
            },
          }),
        ),
      ),
    onSuccess: (data) => {
      setSaved(true);
      queryClient.setQueryData(aiSettingsQuery.queryKey, data);
    },
  });

  return (
    <Card>
      <CardHeader>
        <CardTitle>AI chung</CardTitle>
        <CardDescription>
          Dùng cho mọi chuỗi chưa nhập key riêng. Tháng này: {formatNumber(current.calls_this_month)} lượt gọi
          {current.monthly_limit ? ` / ${formatNumber(current.monthly_limit)}` : " (không giới hạn)"}.
          {current.updated_by_name && ` Sửa lần cuối bởi ${current.updated_by_name}, ${formatDateTime(current.updated_at)}.`}
        </CardDescription>
      </CardHeader>
      <CardContent>
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            setSaved(false);
            save.mutate();
          }}
        >
          <label className="flex items-center gap-2 text-sm">
            <Checkbox checked={enabled} onCheckedChange={(v) => setEnabled(v === true)} />
            Bật AI (tắt → mọi agent ngừng trả lời, việc chuyển cho người)
          </label>
          <Field id="ai-provider" label="Nhà cung cấp">
            <Input id="ai-provider" value="Ollama (Cloud hoặc tự host)" disabled />
          </Field>
          <Field id="ai-base-url" label="Địa chỉ API" hint="Ollama Cloud: https://ollama.com">
            <Input id="ai-base-url" required value={baseUrl} onChange={(e) => setBaseUrl(e.target.value)} />
          </Field>
          <Field id="ai-model" label="Model mặc định">
            <Input id="ai-model" required value={model} onChange={(e) => setModel(e.target.value)} />
          </Field>
          <Field
            id="ai-key"
            label="Key"
            hint={
              current.has_key
                ? `Đang dùng key kết thúc bằng …${current.key_hint}. Để trống = giữ key cũ.`
                : "Chưa có key. Ollama Cloud bắt buộc có key."
            }
          >
            <Input
              id="ai-key"
              type="password"
              autoComplete="off"
              placeholder={current.has_key ? `•••• ${current.key_hint}` : "Dán key vào đây"}
              value={apiKey}
              disabled={clearKey || !current.encryption_ready}
              onChange={(e) => setApiKey(e.target.value)}
            />
          </Field>
          {!current.encryption_ready && (
            <FormNotice message="Máy chủ chưa có TOKEN_ENCRYPTION_KEYS nên chưa lưu được key. Thêm khoá vào .env rồi chạy lại server." />
          )}
          {current.has_key && (
            <label className="flex items-center gap-2 text-sm">
              <Checkbox checked={clearKey} onCheckedChange={(v) => setClearKey(v === true)} />
              Xoá key đã lưu
            </label>
          )}
          <Field id="ai-limit" label="Hạn mức lượt gọi / tháng (cả hệ thống)" hint="Để trống = không giới hạn.">
            <Input
              id="ai-limit"
              type="number"
              min={1}
              value={limit}
              onChange={(e) => setLimit(e.target.value)}
            />
          </Field>
          <div className="grid gap-2">
            <Label htmlFor="ai-prompt">Prompt nền chung</Label>
            <Textarea
              id="ai-prompt"
              rows={6}
              maxLength={10000}
              value={basePrompt}
              onChange={(e) => setBasePrompt(e.target.value)}
              placeholder="Đặt trước prompt của mọi agent, vd quy tắc chung về lịch sự, không bịa thông tin…"
            />
          </div>
          <FormError message={save.isError ? errorMessage(save.error) : null} />
          {saved && <FormNotice message="Đã lưu." />}
          <div>
            <Button type="submit" disabled={save.isPending}>
              {save.isPending ? "Đang lưu…" : "Lưu"}
            </Button>
          </div>
        </form>
      </CardContent>
    </Card>
  );
}

function TestConnection() {
  const test = useMutation({
    mutationFn: async () => unwrap(await api.POST("/api/admin/ai/test")),
  });
  const r = test.data;
  return (
    <Card>
      <CardHeader>
        <CardTitle>Thử kết nối</CardTitle>
        <CardDescription>Gửi 1 câu ngắn bằng cấu hình đã lưu. Không tính vào lượng dùng.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        <Button variant="outline" disabled={test.isPending} onClick={() => test.mutate()}>
          {test.isPending ? "Đang thử…" : "Thử kết nối"}
        </Button>
        <FormError message={test.isError ? errorMessage(test.error) : r && !r.ok ? r.error : null} />
        {r?.ok && <FormNotice message={`Kết nối được (${r.latency_ms} ms). AI trả lời: “${r.reply ?? ""}”`} />}
      </CardContent>
    </Card>
  );
}
