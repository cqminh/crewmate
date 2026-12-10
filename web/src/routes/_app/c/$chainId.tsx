import { Outlet, createFileRoute, type ErrorComponentProps } from "@tanstack/react-router";
import { ApiError } from "@/api/client";
import { useEffect } from "react";
import { ButtonLink } from "@/components/button-link";
import { Button } from "@/components/ui/button";
import { chainQuery, lastChain } from "@/lib/org";
/** Khung trong 1 chuỗi (menu ở thanh bên: AppShell). Chuỗi nằm trên URL (không lưu trong phiên) → mở 2 tab 2 chuỗi được. */
export const Route = createFileRoute("/_app/c/$chainId")({
  loader: async ({ context, params }) => {
    await context.queryClient.ensureQueryData(chainQuery(params.chainId));
    lastChain.set(params.chainId);
  },
  component: Outlet,
  errorComponent: ChainError,
});

function ChainError({ error, reset }: ErrorComponentProps) {
  const locked = error instanceof ApiError && error.status === 423;
  const missing = error instanceof ApiError && error.status === 404;
  // Lỗi của trang (không phải lỗi API): ghi ra Console + hiện câu lỗi gốc để báo lại được chỗ hỏng.
  const crash = !(error instanceof ApiError);
  useEffect(() => {
    if (crash) console.error(error);
  }, [crash, error]);
  return (
    <div className="mx-auto max-w-md space-y-3 py-12 text-center">
      <h1 className="text-xl font-semibold">
        {locked ? "Doanh nghiệp đang bị khoá" : missing ? "Không tìm thấy doanh nghiệp" : "Có lỗi xảy ra"}
      </h1>
      <p className="text-sm text-muted-foreground">
        {locked
          ? "Doanh nghiệp này đang bị khoá. Vui lòng liên hệ hỗ trợ Crewmate."
          : missing
            ? "Doanh nghiệp không tồn tại hoặc bạn không còn là thành viên."
            : error instanceof ApiError
              ? error.message
              : "Vui lòng tải lại trang."}
      </p>
      {crash && (
        <p className="rounded-md bg-muted px-3 py-2 text-left font-mono text-xs break-words text-muted-foreground">
          {error instanceof Error ? `${error.name}: ${error.message}` : String(error)}
        </p>
      )}
      <div className="flex justify-center gap-2">
        {crash && (
          <Button variant="outline" onClick={reset}>
            Thử lại
          </Button>
        )}
        <ButtonLink variant="outline" to="/" search={{ pick: true }}>
          Chọn doanh nghiệp khác
        </ButtonLink>
      </div>
    </div>
  );
}
