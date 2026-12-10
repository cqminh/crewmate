import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { ApiError, api, ensureOk, errorMessage, unwrap } from "@/api/client";
import { AuthLayout, FormError } from "@/components/auth-layout";
import { ButtonLink } from "@/components/button-link";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Spinner } from "@/components/ui/spinner";
import { meQuery } from "@/lib/auth";
import { type InvitationPreview, lastChain } from "@/lib/org";

/** Trang mở từ link mời trong email. Chưa đăng nhập vẫn xem được (để biết phải dùng email nào). */
export const Route = createFileRoute("/invite/$token")({
  component: Invite,
});

const CLOSED: Record<string, string> = {
  accepted: "Lời mời này đã được nhận.",
  declined: "Lời mời này đã bị từ chối.",
  revoked: "Lời mời này đã bị chủ doanh nghiệp huỷ.",
  expired: "Lời mời đã hết hạn. Hãy nhờ chủ doanh nghiệp gửi lại.",
};

function Invite() {
  const { token } = Route.useParams();
  const me = useQuery(meQuery);
  const preview = useQuery({
    queryKey: ["invitation", token],
    queryFn: async () => unwrap(await api.GET("/api/invitations/{token}", { params: { path: { token } } })),
    retry: false,
  });

  if (preview.isPending || me.isPending) {
    return (
      <AuthLayout title="Lời mời">
        <div className="grid gap-3" aria-busy="true">
          <Skeleton className="h-4 w-3/4" />
          <Skeleton className="h-9 w-full" />
        </div>
      </AuthLayout>
    );
  }
  if (preview.isError) {
    const missing = preview.error instanceof ApiError && preview.error.status === 404;
    return (
      <AuthLayout title="Link mời không hợp lệ">
        <div className="grid gap-4">
          <p className="text-sm text-muted-foreground">
            {missing
              ? "Link sai hoặc đã được thay bằng link mới (chủ doanh nghiệp đã gửi lại lời mời)."
              : errorMessage(preview.error)}
          </p>
          <ButtonLink variant="outline" to="/">
            Về trang chính
          </ButtonLink>
        </div>
      </AuthLayout>
    );
  }

  const inv = preview.data;
  const title = `Lời mời vào ${inv.chain_name}`;
  const closed = CLOSED[inv.status];
  if (closed) {
    return (
      <AuthLayout title={title}>
        <div className="grid gap-4">
          <p className="text-sm text-muted-foreground">{closed}</p>
          <ButtonLink variant="outline" to="/">
            Về trang chính
          </ButtonLink>
        </div>
      </AuthLayout>
    );
  }

  const description = (
    <>
      <strong className="text-foreground">{inv.inviter_name}</strong> mời bạn cùng làm việc ở{" "}
      <strong className="text-foreground">{inv.chain_name}</strong>.
    </>
  );
  const back = `/invite/${token}`;

  if (!me.data) {
    return (
      <AuthLayout title={title} description={description}>
        <div className="grid gap-3">
          <p className="text-sm text-muted-foreground">
            Lời mời gửi tới <strong className="text-foreground">{inv.email}</strong>. Đăng nhập hoặc tạo tài khoản bằng
            đúng email này để nhận.
          </p>
          <ButtonLink to="/login" search={{ email: inv.email, redirect: back }}>
            Đăng nhập
          </ButtonLink>
          <ButtonLink variant="outline" to="/register" search={{ email: inv.email, redirect: back }}>
            Tạo tài khoản
          </ButtonLink>
        </div>
      </AuthLayout>
    );
  }

  if (me.data.email !== inv.email) {
    return <WrongAccount title={title} invitation={inv} current={me.data.email} back={back} />;
  }
  return <Respond title={title} description={description} invitation={inv} />;
}

function WrongAccount(props: { title: string; invitation: InvitationPreview; current: string; back: string }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const logout = useMutation({
    mutationFn: async () => ensureOk(await api.POST("/api/auth/logout")),
    onSettled: () => {
      queryClient.clear();
      navigate({ to: "/login", search: { email: props.invitation.email, redirect: props.back } });
    },
  });
  return (
    <AuthLayout title={props.title}>
      <div className="grid gap-4">
        <p className="text-sm text-muted-foreground">
          Lời mời này dành cho <strong className="text-foreground">{props.invitation.email}</strong>. Bạn đang đăng nhập
          bằng <strong className="text-foreground">{props.current}</strong>.
        </p>
        <Button disabled={logout.isPending} onClick={() => logout.mutate()}>
          Đăng xuất và đăng nhập bằng {props.invitation.email}
        </Button>
        <ButtonLink variant="ghost" to="/">
          Về trang chính
        </ButtonLink>
      </div>
    </AuthLayout>
  );
}

function Respond(props: { title: string; description: React.ReactNode; invitation: InvitationPreview }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [confirmDecline, setConfirmDecline] = useState(false);
  const id = props.invitation.id;

  const accept = useMutation({
    mutationFn: async () =>
      unwrap(await api.POST("/api/me/invitations/{invitation_id}/accept", { params: { path: { invitation_id: id } } })),
    onSuccess: async (data) => {
      lastChain.set(data.chain_id);
      await queryClient.invalidateQueries({ queryKey: ["chains"] });
      queryClient.invalidateQueries({ queryKey: ["my-invitations"] });
      navigate({ to: "/c/$chainId", params: { chainId: data.chain_id } });
    },
  });
  const decline = useMutation({
    mutationFn: async () =>
      ensureOk(
        await api.POST("/api/me/invitations/{invitation_id}/decline", { params: { path: { invitation_id: id } } }),
      ),
    onSettled: () => {
      queryClient.invalidateQueries({ queryKey: ["invitation"] });
      queryClient.invalidateQueries({ queryKey: ["my-invitations"] });
    },
  });

  return (
    <AuthLayout title={props.title} description={props.description}>
      <div className="grid gap-3">
        <FormError message={accept.isError ? errorMessage(accept.error) : null} />
        <FormError message={decline.isError ? errorMessage(decline.error) : null} />
        <Button disabled={accept.isPending} onClick={() => accept.mutate()}>
          {accept.isPending && <Spinner />} Nhận lời mời
        </Button>
        <Button variant="ghost" onClick={() => setConfirmDecline(true)}>
          Từ chối
        </Button>
      </div>
      <ConfirmDialog
        open={confirmDecline}
        title="Từ chối lời mời?"
        description="Muốn vào doanh nghiệp sau này, bạn phải nhờ chủ doanh nghiệp mời lại."
        confirmLabel="Từ chối"
        destructive
        onCancel={() => setConfirmDecline(false)}
        onConfirm={() => {
          setConfirmDecline(false);
          decline.mutate();
        }}
      />
    </AuthLayout>
  );
}
