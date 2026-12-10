import { useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { LayoutDashboard } from "lucide-react";
import { PageHeader } from "@/components/page-header";
import { EmptyState } from "@/components/states";
import { chainQuery } from "@/lib/org";

export const Route = createFileRoute("/_app/c/$chainId/")({
  component: Overview,
});

/** Tổng quan: trống, chờ các app góp phần (đơn hôm nay, tin chưa trả lời…). */
function Overview() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  return (
    <div className="space-y-6">
      <PageHeader title={chain.name} description={chain.me.is_owner ? "Bạn là chủ" : "Bạn là thành viên"} />
      <EmptyState
        icon={LayoutDashboard}
        title="Tổng quan"
        description="Đơn hàng, tin nhắn chờ trả lời và việc của agent sẽ hiện ở đây khi các app được cài."
      />
    </div>
  );
}
