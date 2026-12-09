import { useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { meQuery } from "@/lib/auth";

export const Route = createFileRoute("/_app/")({
  component: Home,
});

// Tạm: bước sau là "Chọn chuỗi / Tạo chuỗi" (docs/09-core.md mục 14).
function Home() {
  const { data: me } = useSuspenseQuery(meQuery);
  return (
    <div className="space-y-4">
      <h1 className="text-2xl font-semibold tracking-tight">Chào {me?.name}</h1>
      <Card>
        <CardHeader>
          <CardTitle>Chuỗi cửa hàng của bạn</CardTitle>
          <CardDescription>Phần tạo chuỗi + chi nhánh + chọn ngách đang được làm ở bước tiếp theo.</CardDescription>
        </CardHeader>
      </Card>
    </div>
  );
}
