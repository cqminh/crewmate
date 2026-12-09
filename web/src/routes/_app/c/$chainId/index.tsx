import { useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { chainQuery } from "@/lib/org";

export const Route = createFileRoute("/_app/c/$chainId/")({
  component: Overview,
});

/** Tổng quan: trống, chờ các app góp phần (đơn hôm nay, tin chưa trả lời…). */
function Overview() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  return (
    <div className="space-y-4">
      <div>
        <h1 className="text-2xl font-semibold tracking-tight">{chain.name}</h1>
        <p className="text-sm text-muted-foreground">
          Ngách: {chain.niche_name} · {chain.me.is_owner ? "Bạn là chủ chuỗi" : "Bạn là thành viên"}
        </p>
      </div>
      <Card>
        <CardHeader>
          <CardTitle>Tổng quan</CardTitle>
          <CardDescription>
            Đơn hàng, tin nhắn chờ trả lời và việc của agent sẽ hiện ở đây khi các app được cài.
          </CardDescription>
        </CardHeader>
      </Card>
    </div>
  );
}
