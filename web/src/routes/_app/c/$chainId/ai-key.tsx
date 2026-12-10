import { useMemo } from "react";
import { useQuery, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { errorMessage } from "@/api/client";
import { AgentSectionHeader } from "@/components/agent-tabs";
import { AiProvidersManager } from "@/components/ai-providers";
import { FormError } from "@/components/auth-layout";
import { LoadingRows } from "@/components/states";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { chainProvidersApi, chainProvidersQuery } from "@/lib/ai-providers";
import { chainQuery } from "@/lib/org";

export const Route = createFileRoute("/_app/c/$chainId/ai-key")({
  component: AiKeyPage,
});

function AiKeyPage() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const page = useQuery({ ...chainProvidersQuery(chainId), enabled: chain.me.is_owner });
  const api = useMemo(() => chainProvidersApi(chainId), [chainId]);
  if (!chain.me.is_owner) {
    return <p className="text-sm text-muted-foreground">Chỉ chủ doanh nghiệp quản lý key AI riêng.</p>;
  }
  const own = page.data?.providers.some((p) => p.usable) ?? false;
  return (
    <div className="space-y-6">
      <AgentSectionHeader chainId={chainId} current="ai-key" />
      {page.data && (
        <Alert>
          <AlertTitle className="flex items-center gap-2">
            Agent đang dùng {own ? <Badge>Key AI riêng</Badge> : <Badge variant="secondary">AI của hệ thống</Badge>}
          </AlertTitle>
          <AlertDescription>
            Thêm nhà cung cấp AI bạn đã mua (OpenAI, Claude, Gemini…) kèm 1 hoặc nhiều key. Có ít nhất 1 nhà cung cấp
            đang bật kèm key thì mọi agent của doanh nghiệp dùng key riêng: không trừ hạn mức chung, chi phí tính vào
            tài khoản của bạn. Nhiều key thì dùng xoay vòng; key lỗi thì chuyển key / nhà cung cấp kế tiếp. Mọi key
            riêng đều lỗi thì agent chuyển tin cho nhân viên, không tự chuyển sang AI hệ thống. Tắt hết để dùng lại AI
            của hệ thống.
          </AlertDescription>
        </Alert>
      )}
      <FormError message={page.isError ? errorMessage(page.error) : null} />
      {page.isPending && <LoadingRows rows={3} />}
      {page.data && (
        <AiProvidersManager
          api={api}
          data={page.data}
          emptyHint="Chưa có key riêng: agent đang dùng AI của hệ thống. Thêm nhà cung cấp rồi thêm key để dùng key riêng."
        />
      )}
    </div>
  );
}
