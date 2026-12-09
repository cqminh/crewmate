import { useState } from "react";
import { useMutation, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { Link, createFileRoute, redirect, useNavigate } from "@tanstack/react-router";
import { Plus } from "lucide-react";
import { api, ensureOk, errorMessage, unwrap } from "@/api/client";
import { FormError } from "@/components/auth-layout";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { meQuery } from "@/lib/auth";
import { type InvitationPreview, chainsQuery, lastChain, myInvitationsQuery } from "@/lib/org";

/**
 * Chọn chuỗi. Chưa có chuỗi (và không có lời mời) → sang Tạo chuỗi. Có lời mời đang chờ → ở lại màn này để
 * thấy lời mời. Còn lại: có chuỗi mở lần trước → vào thẳng (bấm "Crewmate" trên cùng với `?pick=1` để quay lại).
 */
export const Route = createFileRoute("/_app/")({
  validateSearch: (s: Record<string, unknown>): { pick?: boolean } => (s.pick ? { pick: true } : {}),
  beforeLoad: async ({ context, search }) => {
    const [chains, invitations] = await Promise.all([
      context.queryClient.ensureQueryData(chainsQuery),
      context.queryClient.ensureQueryData(myInvitationsQuery),
    ]);
    if (invitations.length > 0) return;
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
          <p className="text-sm text-muted-foreground">
            {chains.length > 0 ? "Chọn chuỗi cửa hàng để làm việc." : "Bạn chưa ở chuỗi nào."}
          </p>
        </div>
        <Button asChild variant="outline">
          <Link to="/chains/new">
            <Plus /> Tạo chuỗi mới
          </Link>
        </Button>
      </div>
      <PendingInvitations />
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

/** Lời mời gửi tới email của tôi: nhận / từ chối ngay tại đây. */
function PendingInvitations() {
  const { data: invitations } = useSuspenseQuery(myInvitationsQuery);
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [declining, setDeclining] = useState<InvitationPreview | null>(null);

  const accept = useMutation({
    mutationFn: async (inv: InvitationPreview) =>
      unwrap(
        await api.POST("/api/me/invitations/{invitation_id}/accept", { params: { path: { invitation_id: inv.id } } }),
      ),
    onSuccess: async (data) => {
      lastChain.set(data.chain_id);
      await queryClient.invalidateQueries({ queryKey: ["chains"] });
      queryClient.invalidateQueries({ queryKey: ["my-invitations"] });
      navigate({ to: "/c/$chainId", params: { chainId: data.chain_id } });
    },
    onError: () => queryClient.invalidateQueries({ queryKey: ["my-invitations"] }),
  });
  const decline = useMutation({
    mutationFn: async (inv: InvitationPreview) =>
      ensureOk(
        await api.POST("/api/me/invitations/{invitation_id}/decline", { params: { path: { invitation_id: inv.id } } }),
      ),
    onSettled: () => {
      setDeclining(null);
      queryClient.invalidateQueries({ queryKey: ["my-invitations"] });
    },
  });

  if (invitations.length === 0) return null;
  return (
    <Card>
      <CardHeader>
        <CardTitle>Lời mời đang chờ</CardTitle>
        <CardDescription>Nhận lời mời để vào làm việc ở chuỗi đó.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        <FormError message={accept.isError ? errorMessage(accept.error) : null} />
        <FormError message={decline.isError ? errorMessage(decline.error) : null} />
        <ul className="divide-y">
          {invitations.map((inv) => (
            <li key={inv.id} className="flex flex-wrap items-center gap-3 py-3">
              <div className="min-w-0 flex-1">
                <p className="font-medium">{inv.chain_name}</p>
                <p className="text-sm text-muted-foreground">{inv.inviter_name} mời bạn</p>
              </div>
              <Button size="sm" disabled={accept.isPending} onClick={() => accept.mutate(inv)}>
                Nhận
              </Button>
              <Button size="sm" variant="ghost" onClick={() => setDeclining(inv)}>
                Từ chối
              </Button>
            </li>
          ))}
        </ul>
      </CardContent>
      <AlertDialog open={declining !== null} onOpenChange={(open) => !open && setDeclining(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Từ chối lời mời vào {declining?.chain_name}?</AlertDialogTitle>
            <AlertDialogDescription>Muốn vào chuỗi sau này, bạn phải nhờ chủ chuỗi mời lại.</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Quay lại</AlertDialogCancel>
            <AlertDialogAction disabled={decline.isPending} onClick={() => declining && decline.mutate(declining)}>
              Từ chối
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Card>
  );
}
