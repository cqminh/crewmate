import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { api, errorMessage, unwrap } from "@/api/client";
import { toast } from "sonner";
import { Field, FormError } from "@/components/auth-layout";
import { LoadingRows } from "@/components/states";
import { useWithReauth } from "@/components/reauth";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { FieldContent, FieldLabel, Field as UiField } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { type AiSettings, aiSettingsQuery } from "@/lib/admin";
import { formatDateTime, formatNumber } from "@/lib/audit";

export const Route = createFileRoute("/_app/admin/ai/settings")({
  component: SettingsPage,
});

function SettingsPage() {
  const settings = useQuery(aiSettingsQuery);
  if (settings.isError) return <FormError message={errorMessage(settings.error)} />;
  if (!settings.data) return <LoadingRows rows={4} />;
  return <SettingsForm key={settings.data.updated_at} current={settings.data} />;
}

function SettingsForm({ current }: { current: AiSettings }) {
  const queryClient = useQueryClient();
  const withReauth = useWithReauth();
  const [basePrompt, setBasePrompt] = useState(current.base_prompt);
  const [enabled, setEnabled] = useState(current.enabled);
  const [limit, setLimit] = useState(current.monthly_limit?.toString() ?? "");

  const save = useMutation({
    mutationFn: () =>
      withReauth(async () =>
        unwrap(
          await api.PUT("/api/admin/ai/settings", {
            body: { base_prompt: basePrompt, enabled, monthly_limit: limit.trim() ? Number(limit) : null },
          }),
        ),
      ),
    onSuccess: (data) => {
      toast.success("Đã lưu cài đặt AI");
      queryClient.setQueryData(aiSettingsQuery.queryKey, data);
    },
  });

  return (
    <Card className="max-w-3xl">
      <CardHeader>
        <CardTitle>Cài đặt chung</CardTitle>
        <CardDescription>
          Tháng này: {formatNumber(current.calls_this_month)} lượt gọi
          {current.monthly_limit ? ` / ${formatNumber(current.monthly_limit)}` : " (không giới hạn)"}.
          {current.updated_by_name &&
            ` Sửa lần cuối bởi ${current.updated_by_name}, ${formatDateTime(current.updated_at)}.`}
        </CardDescription>
      </CardHeader>
      <CardContent>
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <UiField orientation="horizontal" className="rounded-lg border p-3">
            <FieldContent>
              <FieldLabel htmlFor="ai-enabled">Bật AI</FieldLabel>
            </FieldContent>
            <Switch id="ai-enabled" checked={enabled} onCheckedChange={setEnabled} />
          </UiField>
          <Field id="ai-limit" label="Hạn mức lượt gọi / tháng (cả hệ thống)">
            <Input id="ai-limit" type="number" min={1} value={limit} onChange={(e) => setLimit(e.target.value)} />
          </Field>
          <Field id="ai-prompt" label="Prompt nền chung">
            <Textarea
              id="ai-prompt"
              rows={8}
              maxLength={10000}
              value={basePrompt}
              onChange={(e) => setBasePrompt(e.target.value)}
              placeholder="Vd quy tắc chung về lịch sự, không bịa thông tin…"
            />
          </Field>
          <FormError message={save.isError ? errorMessage(save.error) : null} />
          <div>
            <Button type="submit" disabled={save.isPending}>
              {save.isPending && <Spinner />} Lưu
            </Button>
          </div>
        </form>
      </CardContent>
    </Card>
  );
}
