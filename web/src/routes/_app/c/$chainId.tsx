import { Outlet, createFileRoute, type ErrorComponentProps } from "@tanstack/react-router";
import { ApiError } from "@/api/client";
import { ButtonLink } from "@/components/button-link";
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

function ChainError({ error }: ErrorComponentProps) {
  const locked = error instanceof ApiError && error.status === 423;
  const missing = error instanceof ApiError && error.status === 404;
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
      <ButtonLink variant="outline" to="/" search={{ pick: true }}>
        Chọn doanh nghiệp khác
      </ButtonLink>
    </div>
  );
}
