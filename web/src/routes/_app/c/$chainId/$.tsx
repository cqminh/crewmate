import { useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { chainQuery } from "@/lib/org";

export const Route = createFileRoute("/_app/c/$chainId/$")({
  component: Pending,
});

/** Menu đã có quyền nhưng màn hình chưa làm. */
function Pending() {
  const { chainId, _splat } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const menu = chain.menus.find((m) => m.key === _splat);
  return (
    <Card>
      <CardHeader>
        <CardTitle>{menu?.label ?? "Không tìm thấy trang"}</CardTitle>
        <CardDescription>
          {menu ? "Phần này đang được xây dựng." : "Trang không tồn tại hoặc bạn không có quyền xem."}
        </CardDescription>
      </CardHeader>
    </Card>
  );
}
