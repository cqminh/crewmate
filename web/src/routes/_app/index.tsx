import { useState } from "react";
import { useMutation, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { Link, createFileRoute, redirect, useNavigate } from "@tanstack/react-router";
import { ChevronRight, Mail, Plus, Store } from "lucide-react";
import { toast } from "sonner";
import { api, ensureOk, errorMessage, unwrap } from "@/api/client";
import { ButtonLink } from "@/components/button-link";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { PageHeader } from "@/components/page-header";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Item, ItemActions, ItemContent, ItemDescription, ItemGroup, ItemMedia, ItemTitle } from "@/components/ui/item";
import { Spinner } from "@/components/ui/spinner";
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
    const target =
      chains.find((c) => c.id === last && c.status === "active") ?? (chains.length === 1 ? chains[0] : null);
    if (target) throw redirect({ to: "/c/$chainId", params: { chainId: target.id } });
  },
  component: PickChain,
});

function PickChain() {
  const { data: me } = useSuspenseQuery(meQuery);
  const { data: chains } = useSuspenseQuery(chainsQuery);
  return (
    <div className="mx-auto max-w-2xl space-y-4">
      <PageHeader
        title={`Chào ${me?.name ?? ""}`}
        description={chains.length > 0 ? "Chọn doanh nghiệp để làm việc." : "Bạn chưa thuộc doanh nghiệp nào."}
        actions={
          <ButtonLink variant="outline" to="/chains/new">
            <Plus /> Tạo doanh nghiệp mới
          </ButtonLink>
        }
      />
      <PendingInvitations />
      <ItemGroup className="gap-3">
        {chains.map((c) => (
          <Item
            key={c.id}
            variant="outline"
            render={<Link to="/c/$chainId" params={{ chainId: c.id }} />}
            className="hover:bg-muted/50"
          >
            <ItemMedia variant="icon">
              <Store />
            </ItemMedia>
            <ItemContent>
              <ItemTitle>
                {c.name}
                {c.status === "locked" && <Badge variant="destructive">Đang khoá</Badge>}
              </ItemTitle>
              <ItemDescription>
                {c.is_owner ? "Chủ" : "Thành viên"} · {c.branch_count} chi nhánh
              </ItemDescription>
            </ItemContent>
            <ItemActions>
              <ChevronRight className="size-4 text-muted-foreground" />
            </ItemActions>
          </Item>
        ))}
      </ItemGroup>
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
    onError: (err) => {
      toast.error(errorMessage(err));
      void queryClient.invalidateQueries({ queryKey: ["my-invitations"] });
    },
  });
  const decline = useMutation({
    mutationFn: async (inv: InvitationPreview) =>
      ensureOk(
        await api.POST("/api/me/invitations/{invitation_id}/decline", { params: { path: { invitation_id: inv.id } } }),
      ),
    onError: (err) => toast.error(errorMessage(err)),
    onSettled: () => {
      queryClient.invalidateQueries({ queryKey: ["my-invitations"] });
    },
  });

  if (invitations.length === 0) return null;
  return (
    <Card>
      <CardHeader>
        <CardTitle>Lời mời đang chờ</CardTitle>
        <CardDescription>Nhận lời mời để vào làm việc ở doanh nghiệp đó.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        <ItemGroup className="gap-2">
          {invitations.map((inv) => (
            <Item key={inv.id} variant="muted" size="sm">
              <ItemMedia variant="icon">
                <Mail />
              </ItemMedia>
              <ItemContent>
                <ItemTitle>{inv.chain_name}</ItemTitle>
                <ItemDescription>{inv.inviter_name} mời bạn</ItemDescription>
              </ItemContent>
              <ItemActions>
                <Button size="sm" variant="ghost" onClick={() => setDeclining(inv)}>
                  Từ chối
                </Button>
                <Button size="sm" disabled={accept.isPending} onClick={() => accept.mutate(inv)}>
                  {accept.isPending && accept.variables?.id === inv.id && <Spinner />} Nhận
                </Button>
              </ItemActions>
            </Item>
          ))}
        </ItemGroup>
      </CardContent>
      <ConfirmDialog
        open={declining !== null}
        title={`Từ chối lời mời vào ${declining?.chain_name ?? ""}?`}
        description="Muốn vào doanh nghiệp sau này, bạn phải nhờ chủ doanh nghiệp mời lại."
        confirmLabel="Từ chối"
        destructive
        onCancel={() => setDeclining(null)}
        onConfirm={() => {
          if (declining) decline.mutate(declining);
          setDeclining(null);
        }}
      />
    </Card>
  );
}
