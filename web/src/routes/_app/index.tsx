import { useSuspenseQuery } from "@tanstack/react-query";
import { Link, createFileRoute, redirect } from "@tanstack/react-router";
import { Plus } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { meQuery } from "@/lib/auth";
import { chainsQuery, lastChain } from "@/lib/org";

/**
 * Chọn chuỗi. Chưa có chuỗi → sang Tạo chuỗi. Có chuỗi mở lần trước → vào thẳng
 * (bấm "Crewmate" trên thanh trên cùng với `?pick=1` để quay lại màn này).
 */
export const Route = createFileRoute("/_app/")({
  validateSearch: (s: Record<string, unknown>): { pick?: boolean } => (s.pick ? { pick: true } : {}),
  beforeLoad: async ({ context, search }) => {
    const chains = await context.queryClient.ensureQueryData(chainsQuery);
    if (chains.length === 0) throw redirect({ to: "/chains/new" });
    if (search.pick) return;
    const last = lastChain.get();
    const target = chains.find((c) => c.id === last && c.status === "active") ?? (chains.length === 1 ? chains[0] : null);
    if (target) throw redirect({ to: "/c/$chainId", params: { chainId: target.id } });
  },
  component: PickChain,
});

function PickChain() {
  const { data: me } = useSuspenseQuery(meQuery);
  const { data: chains } = useSuspenseQuery(chainsQuery);
  return (
    <div className="mx-auto max-w-2xl space-y-4">
      <div className="flex items-center gap-3">
        <div className="flex-1">
          <h1 className="text-2xl font-semibold tracking-tight">Chào {me?.name}</h1>
          <p className="text-sm text-muted-foreground">Chọn chuỗi cửa hàng để làm việc.</p>
        </div>
        <Button asChild variant="outline">
          <Link to="/chains/new">
            <Plus /> Tạo chuỗi mới
          </Link>
        </Button>
      </div>
      <div className="grid gap-3">
        {chains.map((c) => (
          <Link key={c.id} to="/c/$chainId" params={{ chainId: c.id }} className="block">
            <Card className="transition-colors hover:bg-muted/50">
              <CardHeader>
                <CardTitle className="flex items-center gap-2">
                  {c.name}
                  {c.status === "locked" && <Badge variant="destructive">Đang khoá</Badge>}
                </CardTitle>
                <CardDescription>
                  {c.is_owner ? "Chủ chuỗi" : "Thành viên"} · {c.branch_count} chi nhánh
                </CardDescription>
              </CardHeader>
            </Card>
          </Link>
        ))}
      </div>
    </div>
  );
}
