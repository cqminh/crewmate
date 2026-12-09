import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, createFileRoute, useNavigate } from "@tanstack/react-router";
import { ApiError, api, ensureOk, errorMessage, unwrap } from "@/api/client";
import { AuthLayout, FormError } from "@/components/auth-layout";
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
import { Button } from "@/components/ui/button";
import { meQuery } from "@/lib/auth";
import { type InvitationPreview, lastChain } from "@/lib/org";

/** Trang mở từ link mời trong email. Chưa đăng nhập vẫn xem được (để biết phải dùng email nào). */
export const Route = createFileRoute("/invite/$token")({
  component: Invite,
});

const CLOSED: Record<string, string> = {
  accepted: "Lời mời này đã được nhận.",
  declined: "Lời mời này đã bị từ chối.",
  revoked: "Lời mời này đã bị chủ chuỗi huỷ.",
  expired: "Lời mời đã hết hạn. Hãy nhờ chủ chuỗi gửi lại.",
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
        <p className="text-sm text-muted-foreground">Đang tải…</p>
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
              ? "Link sai hoặc đã được thay bằng link mới (chủ chuỗi đã gửi lại lời mời)."
              : errorMessage(preview.error)}
          </p>
          <Button asChild variant="outline">
            <Link to="/">Về trang chính</Link>
          </Button>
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
          <Button asChild variant="outline">
            <Link to="/">Về trang chính</Link>
          </Button>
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
          <Button asChild>
            <Link to="/login" search={{ email: inv.email, redirect: back }}>
              Đăng nhập
            </Link>
          </Button>
          <Button asChild variant="outline">
            <Link to="/register" search={{ email: inv.email, redirect: back }}>
              Tạo tài khoản
            </Link>
          </Button>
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
          Lời mời này dành cho <strong className="text-foreground">{props.invitation.email}</strong>. Bạn đang đăng
          nhập bằng <strong className="text-foreground">{props.current}</strong>.
        </p>
        <Button disabled={logout.isPending} onClick={() => logout.mutate()}>
          Đăng xuất và đăng nhập bằng {props.invitation.email}
        </Button>
        <Button asChild variant="ghost">
          <Link to="/">Về trang chính</Link>
        </Button>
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
      setConfirmDecline(false);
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
          {accept.isPending ? "Đang nhận…" : "Nhận lời mời"}
        </Button>
        <Button variant="ghost" onClick={() => setConfirmDecline(true)}>
          Từ chối
        </Button>
      </div>
      <AlertDialog open={confirmDecline} onOpenChange={setConfirmDecline}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Từ chối lời mời?</AlertDialogTitle>
            <AlertDialogDescription>
              Muốn vào chuỗi sau này, bạn phải nhờ chủ chuỗi mời lại.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Quay lại</AlertDialogCancel>
            <AlertDialogAction disabled={decline.isPending} onClick={() => decline.mutate()}>
              Từ chối
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </AuthLayout>
  );
}
