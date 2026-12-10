import { useQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { errorMessage } from "@/api/client";
import { AiProvidersManager } from "@/components/ai-providers";
import { FormError } from "@/components/auth-layout";
import { LoadingRows } from "@/components/states";
import { adminProvidersApi, aiProvidersQuery } from "@/lib/ai-providers";

export const Route = createFileRoute("/_app/admin/ai/keys")({
  component: KeysPage,
});

function KeysPage() {
  const page = useQuery(aiProvidersQuery);
  if (page.isError) return <FormError message={errorMessage(page.error)} />;
  if (!page.data) return <LoadingRows rows={4} />;
  return (
    <AiProvidersManager
      api={adminProvidersApi}
      data={page.data}
      emptyHint="Thêm ít nhất 1 nhà cung cấp kèm key để agent trả lời được."
    />
  );
}
