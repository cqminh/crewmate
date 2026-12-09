import { useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { Link, createFileRoute } from "@tanstack/react-router";
import { Copy, Plus } from "lucide-react";
import { api, ensureOk, errorMessage, unwrap } from "@/api/client";
import {
  type AccessValue,
  BranchScope,
  PermissionMatrix,
  summarizeBranches,
  summarizePermissions,
} from "@/components/access-form";
import { Field, FormError } from "@/components/auth-layout";
import { useWithReauth } from "@/components/reauth";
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
import { Checkbox } from "@/components/ui/checkbox";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import {
  type Invitation,
  type Member,
  type Role,
  branchesQuery,
  chainQuery,
  invitationsQuery,
  membersQuery,
  rolesQuery,
} from "@/lib/org";

export const Route = createFileRoute("/_app/c/$chainId/team")({
  component: Team,
});

function Team() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  if (!chain.menus.some((m) => m.key === "team")) {
    return <p className="text-sm text-muted-foreground">Bạn không có quyền xem Đội ngũ.</p>;
  }
  return (
    <div className="max-w-4xl space-y-6">
      <h1 className="text-2xl font-semibold tracking-tight">Đội ngũ</h1>
      <Members chainId={chainId} />
      {chain.me.is_owner && <Invitations chainId={chainId} />}
      <Roles chainId={chainId} />
    </div>
  );
}

const formatDate = (iso: string) => new Date(iso).toLocaleDateString("vi-VN");

/** Làm mới mọi dữ liệu đội ngũ của chuỗi. */
function useRefreshTeam(chainId: string) {
  const queryClient = useQueryClient();
  return () => {
    for (const key of ["members", "invitations", "roles"]) {
      queryClient.invalidateQueries({ queryKey: ["chains", chainId, key] });
    }
  };
}

// ---------- Thành viên ----------

function Members({ chainId }: { chainId: string }) {
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const members = useQuery(membersQuery(chainId));
  const branches = useQuery(branchesQuery(chainId));
  const refresh = useRefreshTeam(chainId);
  const withReauth = useWithReauth();
  const [inviting, setInviting] = useState(false);
  const [editing, setEditing] = useState<Member | null>(null);
  const [removing, setRemoving] = useState<Member | null>(null);
  const owner = chain.me.is_owner;

  const remove = useMutation({
    mutationFn: (m: Member) =>
      withReauth(async () =>
        ensureOk(
          await api.DELETE("/api/chains/{chain_id}/members/{member_id}", {
            params: { path: { chain_id: chainId, member_id: m.id } },
          }),
        ),
      ),
    onSettled: () => {
      setRemoving(null);
      refresh();
    },
  });

  return (
    <Card>
      <CardHeader className="flex flex-row items-start gap-4">
        <div className="flex-1 space-y-1.5">
          <CardTitle>Thành viên</CardTitle>
          <CardDescription>Quyền gắn với từng chuỗi: đổi quyền có hiệu lực ngay.</CardDescription>
        </div>
        {owner && (
          <Button size="sm" onClick={() => setInviting(true)}>
            <Plus /> Mời nhân viên
          </Button>
        )}
      </CardHeader>
      <CardContent className="space-y-3">
        {members.isPending && <p className="text-sm text-muted-foreground">Đang tải…</p>}
        <FormError message={members.isError ? errorMessage(members.error) : null} />
        <FormError message={remove.isError ? errorMessage(remove.error) : null} />
        <ul className="divide-y">
          {members.data?.map((m) => (
            <li key={m.id} className="flex flex-wrap items-start gap-3 py-3">
              <div className="min-w-0 flex-1 space-y-0.5">
                <p className="flex flex-wrap items-center gap-2 font-medium">
                  {m.display_name}
                  {m.is_owner && <Badge>Chủ chuỗi</Badge>}
                  {m.is_me && <Badge variant="outline">Bạn</Badge>}
                  {m.kind === "agent" && <Badge variant="secondary">Agent</Badge>}
                  {m.status === "paused" && <Badge variant="secondary">Tạm dừng</Badge>}
                </p>
                {m.email && <p className="text-sm text-muted-foreground">{m.email}</p>}
                {m.is_owner ? (
                  <p className="text-xs text-muted-foreground">Mọi quyền, mọi chi nhánh</p>
                ) : (
                  <>
                    <p className="text-xs text-muted-foreground">{summarizeBranches(m, branches.data ?? [])}</p>
                    <p className="text-xs text-muted-foreground">{summarizePermissions(m.permissions, chain.menus)}</p>
                  </>
                )}
              </div>
              {m.kind === "agent" && (
                <Button asChild variant="outline" size="sm">
                  <Link to="/c/$chainId/agents/$agentId" params={{ chainId, agentId: m.id }}>
                    Mở trang agent
                  </Link>
                </Button>
              )}
              {owner && !m.is_owner && m.kind !== "agent" && (
                <div className="flex gap-2">
                  <Button variant="outline" size="sm" onClick={() => setEditing(m)}>
                    Sửa quyền
                  </Button>
                  <Button variant="ghost" size="sm" onClick={() => setRemoving(m)}>
                    Gỡ
                  </Button>
                </div>
              )}
            </li>
          ))}
        </ul>
      </CardContent>

      {inviting && (
        <InviteDialog
          chainId={chainId}
          onClose={() => {
            setInviting(false);
            refresh();
          }}
        />
      )}
      {editing && (
        <EditMemberDialog
          chainId={chainId}
          member={editing}
          onDone={() => {
            setEditing(null);
            refresh();
          }}
          onCancel={() => setEditing(null)}
        />
      )}

      <AlertDialog open={removing !== null} onOpenChange={(open) => !open && setRemoving(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Gỡ {removing?.display_name} khỏi chuỗi?</AlertDialogTitle>
            <AlertDialogDescription>
              Người này mất quyền vào chuỗi ngay. Lịch sử và nhật ký vẫn giữ tên họ. Muốn cho vào lại thì mời lại.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Huỷ</AlertDialogCancel>
            <AlertDialogAction disabled={remove.isPending} onClick={() => removing && remove.mutate(removing)}>
              Gỡ thành viên
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Card>
  );
}

/** Chọn vai mẫu → điền sẵn phạm vi + quyền (vẫn sửa tiếp được). */
function RolePicker(props: { chainId: string; onPick: (r: Role) => void }) {
  const roles = useQuery(rolesQuery(props.chainId));
  if (!roles.data?.length) return null;
  return (
    <div className="grid gap-2">
      <p className="text-sm font-medium">Điền nhanh theo vai mẫu</p>
      <div className="flex flex-wrap gap-2">
        {roles.data.map((r) => (
          <Button key={r.id} type="button" variant="outline" size="sm" onClick={() => props.onPick(r)}>
            {r.name}
          </Button>
        ))}
      </div>
    </div>
  );
}

function AccessEditor(props: { chainId: string; value: AccessValue; onChange: (v: AccessValue) => void }) {
  const { data: chain } = useSuspenseQuery(chainQuery(props.chainId));
  const branches = useQuery(branchesQuery(props.chainId));
  return (
    <>
      <RolePicker
        chainId={props.chainId}
        onPick={(r) =>
          props.onChange({
            all_branches: r.all_branches,
            branch_ids: r.all_branches ? [] : props.value.branch_ids,
            permissions: r.permissions,
          })
        }
      />
      <BranchScope value={props.value} onChange={props.onChange} branches={branches.data ?? []} idPrefix="access" />
      <PermissionMatrix
        value={props.value.permissions}
        onChange={(permissions) => props.onChange({ ...props.value, permissions })}
        menus={chain.menus}
      />
    </>
  );
}

function toAccessBody(v: AccessValue) {
  return { all_branches: v.all_branches, branch_ids: v.all_branches ? [] : v.branch_ids, permissions: v.permissions };
}

function InviteDialog(props: { chainId: string; onClose: () => void }) {
  const withReauth = useWithReauth();
  const [email, setEmail] = useState("");
  const [access, setAccess] = useState<AccessValue>({ all_branches: true, branch_ids: [], permissions: [] });
  const [sent, setSent] = useState<{ email: string; path: string } | null>(null);

  const invite = useMutation({
    mutationFn: () =>
      withReauth(async () =>
        unwrap(
          await api.POST("/api/chains/{chain_id}/invitations", {
            params: { path: { chain_id: props.chainId } },
            body: { email, ...toAccessBody(access) },
          }),
        ),
      ),
    onSuccess: (data) => setSent({ email: data.invitation.email, path: data.invite_path }),
  });

  if (sent) return <InviteLinkDialog email={sent.email} path={sent.path} onClose={props.onClose} />;

  return (
    <Dialog open onOpenChange={(open) => !open && props.onClose()}>
      <DialogContent className="max-h-[90svh] overflow-y-auto sm:max-w-xl">
        <form
          className="grid gap-5"
          onSubmit={(e) => {
            e.preventDefault();
            invite.mutate();
          }}
        >
          <DialogHeader>
            <DialogTitle>Mời nhân viên</DialogTitle>
            <DialogDescription>
              Link mời gửi qua email, hạn 7 ngày, chỉ người đăng nhập đúng email này mới nhận được.
            </DialogDescription>
          </DialogHeader>
          <Field id="invite-email" label="Email nhân viên">
            <Input
              id="invite-email"
              type="email"
              required
              autoFocus
              value={email}
              onChange={(e) => setEmail(e.target.value)}
            />
          </Field>
          <AccessEditor chainId={props.chainId} value={access} onChange={setAccess} />
          <FormError message={invite.isError ? errorMessage(invite.error) : null} />
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={props.onClose}>
              Huỷ
            </Button>
            <Button type="submit" disabled={invite.isPending}>
              {invite.isPending ? "Đang gửi…" : "Gửi lời mời"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/** Link mời chỉ hiện 1 lần (server không giữ token) — để gửi thêm qua Zalo / tin nhắn. */
function InviteLinkDialog(props: { email: string; path: string; onClose: () => void }) {
  const url = `${window.location.origin}${props.path}`;
  const [copied, setCopied] = useState(false);
  return (
    <Dialog open onOpenChange={(open) => !open && props.onClose()}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>Đã gửi lời mời</DialogTitle>
          <DialogDescription>
            Email mời đã gửi tới <strong className="text-foreground">{props.email}</strong>. Bạn cũng có thể gửi link
            dưới đây qua Zalo / tin nhắn. Link chỉ hiện lần này; người nhận phải đăng nhập đúng email trên mới dùng
            được.
          </DialogDescription>
        </DialogHeader>
        <div className="flex gap-2">
          <Input readOnly value={url} onFocus={(e) => e.currentTarget.select()} aria-label="Link mời" />
          <Button
            type="button"
            variant="outline"
            onClick={async () => {
              try {
                await navigator.clipboard.writeText(url);
                setCopied(true);
              } catch {
                // http trong mạng nội bộ không có clipboard: người dùng tự chọn + sao chép ô trên.
              }
            }}
          >
            <Copy /> {copied ? "Đã chép" : "Sao chép"}
          </Button>
        </div>
        <DialogFooter>
          <Button onClick={props.onClose}>Xong</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function EditMemberDialog(props: { chainId: string; member: Member; onDone: () => void; onCancel: () => void }) {
  const [access, setAccess] = useState<AccessValue>({
    all_branches: props.member.all_branches,
    branch_ids: props.member.branch_ids,
    permissions: props.member.permissions,
  });
  const save = useMutation({
    mutationFn: async () =>
      ensureOk(
        await api.PATCH("/api/chains/{chain_id}/members/{member_id}", {
          params: { path: { chain_id: props.chainId, member_id: props.member.id } },
          body: toAccessBody(access),
        }),
      ),
    onSuccess: props.onDone,
  });
  return (
    <Dialog open onOpenChange={(open) => !open && props.onCancel()}>
      <DialogContent className="max-h-[90svh] overflow-y-auto sm:max-w-xl">
        <form
          className="grid gap-5"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <DialogHeader>
            <DialogTitle>Quyền của {props.member.display_name}</DialogTitle>
            <DialogDescription>Có hiệu lực ngay ở lần bấm tiếp theo của người này.</DialogDescription>
          </DialogHeader>
          <AccessEditor chainId={props.chainId} value={access} onChange={setAccess} />
          <FormError message={save.isError ? errorMessage(save.error) : null} />
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={props.onCancel}>
              Huỷ
            </Button>
            <Button type="submit" disabled={save.isPending}>
              {save.isPending ? "Đang lưu…" : "Lưu"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

// ---------- Lời mời (chỉ chủ chuỗi) ----------

function Invitations({ chainId }: { chainId: string }) {
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const invitations = useQuery(invitationsQuery(chainId));
  const branches = useQuery(branchesQuery(chainId));
  const refresh = useRefreshTeam(chainId);
  const [revoking, setRevoking] = useState<Invitation | null>(null);
  const [sent, setSent] = useState<{ email: string; path: string } | null>(null);

  const resend = useMutation({
    mutationFn: async (inv: Invitation) =>
      unwrap(
        await api.POST("/api/chains/{chain_id}/invitations/{invitation_id}/resend", {
          params: { path: { chain_id: chainId, invitation_id: inv.id } },
        }),
      ),
    onSuccess: (data) => {
      setSent({ email: data.invitation.email, path: data.invite_path });
      refresh();
    },
  });
  const revoke = useMutation({
    mutationFn: async (inv: Invitation) =>
      ensureOk(
        await api.DELETE("/api/chains/{chain_id}/invitations/{invitation_id}", {
          params: { path: { chain_id: chainId, invitation_id: inv.id } },
        }),
      ),
    onSettled: () => {
      setRevoking(null);
      refresh();
    },
  });

  if (!invitations.data?.length && !invitations.isError) return null;

  return (
    <Card>
      <CardHeader>
        <CardTitle>Lời mời đang chờ</CardTitle>
        <CardDescription>Gửi lại = link mới, hạn 7 ngày tính lại; link cũ hết dùng được.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        <FormError message={invitations.isError ? errorMessage(invitations.error) : null} />
        <FormError message={resend.isError ? errorMessage(resend.error) : null} />
        <FormError message={revoke.isError ? errorMessage(revoke.error) : null} />
        <ul className="divide-y">
          {invitations.data?.map((inv) => (
            <li key={inv.id} className="flex flex-wrap items-start gap-3 py-3">
              <div className="min-w-0 flex-1 space-y-0.5">
                <p className="flex flex-wrap items-center gap-2 font-medium">
                  {inv.email}
                  {inv.status === "expired" ? (
                    <Badge variant="destructive">Hết hạn</Badge>
                  ) : (
                    <Badge variant="secondary">Hạn {formatDate(inv.expires_at)}</Badge>
                  )}
                </p>
                <p className="text-xs text-muted-foreground">{summarizeBranches(inv, branches.data ?? [])}</p>
                <p className="text-xs text-muted-foreground">{summarizePermissions(inv.permissions, chain.menus)}</p>
              </div>
              <div className="flex gap-2">
                <Button variant="outline" size="sm" disabled={resend.isPending} onClick={() => resend.mutate(inv)}>
                  Gửi lại
                </Button>
                <Button variant="ghost" size="sm" onClick={() => setRevoking(inv)}>
                  Huỷ
                </Button>
              </div>
            </li>
          ))}
        </ul>
      </CardContent>

      {sent && <InviteLinkDialog email={sent.email} path={sent.path} onClose={() => setSent(null)} />}

      <AlertDialog open={revoking !== null} onOpenChange={(open) => !open && setRevoking(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Huỷ lời mời gửi {revoking?.email}?</AlertDialogTitle>
            <AlertDialogDescription>Link mời đã gửi sẽ không dùng được nữa.</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Không</AlertDialogCancel>
            <AlertDialogAction disabled={revoke.isPending} onClick={() => revoking && revoke.mutate(revoking)}>
              Huỷ lời mời
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Card>
  );
}

// ---------- Vai mẫu ----------

type EditingRole = { mode: "create" } | { mode: "edit"; role: Role };

function Roles({ chainId }: { chainId: string }) {
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const roles = useQuery(rolesQuery(chainId));
  const refresh = useRefreshTeam(chainId);
  const [editing, setEditing] = useState<EditingRole | null>(null);
  const [deleting, setDeleting] = useState<Role | null>(null);
  const owner = chain.me.is_owner;

  const remove = useMutation({
    mutationFn: async (r: Role) =>
      ensureOk(
        await api.DELETE("/api/chains/{chain_id}/roles/{role_id}", {
          params: { path: { chain_id: chainId, role_id: r.id } },
        }),
      ),
    onSettled: () => {
      setDeleting(null);
      refresh();
    },
  });

  return (
    <Card>
      <CardHeader className="flex flex-row items-start gap-4">
        <div className="flex-1 space-y-1.5">
          <CardTitle>Vai mẫu</CardTitle>
          <CardDescription>
            Để điền nhanh quyền lúc mời / sửa thành viên. Sửa vai mẫu không đổi quyền của người đã được gán trước đó.
          </CardDescription>
        </div>
        {owner && (
          <Button size="sm" variant="outline" onClick={() => setEditing({ mode: "create" })}>
            <Plus /> Thêm vai
          </Button>
        )}
      </CardHeader>
      <CardContent className="space-y-3">
        <FormError message={roles.isError ? errorMessage(roles.error) : null} />
        <FormError message={remove.isError ? errorMessage(remove.error) : null} />
        <ul className="divide-y">
          {roles.data?.map((r) => (
            <li key={r.id} className="flex flex-wrap items-start gap-3 py-3">
              <div className="min-w-0 flex-1 space-y-0.5">
                <p className="font-medium">{r.name}</p>
                <p className="text-xs text-muted-foreground">
                  {r.all_branches ? "Mọi chi nhánh" : "Chọn chi nhánh lúc mời"}
                </p>
                <p className="text-xs text-muted-foreground">{summarizePermissions(r.permissions, chain.menus)}</p>
              </div>
              {owner && (
                <div className="flex gap-2">
                  <Button variant="outline" size="sm" onClick={() => setEditing({ mode: "edit", role: r })}>
                    Sửa
                  </Button>
                  <Button variant="ghost" size="sm" onClick={() => setDeleting(r)}>
                    Xoá
                  </Button>
                </div>
              )}
            </li>
          ))}
        </ul>
      </CardContent>

      {editing && (
        <RoleDialog
          chainId={chainId}
          editing={editing}
          onDone={() => {
            setEditing(null);
            refresh();
          }}
          onCancel={() => setEditing(null)}
        />
      )}

      <AlertDialog open={deleting !== null} onOpenChange={(open) => !open && setDeleting(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Xoá vai mẫu {deleting?.name}?</AlertDialogTitle>
            <AlertDialogDescription>Người đã được gán vai này vẫn giữ nguyên quyền.</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Huỷ</AlertDialogCancel>
            <AlertDialogAction disabled={remove.isPending} onClick={() => deleting && remove.mutate(deleting)}>
              Xoá
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Card>
  );
}

function RoleDialog(props: { chainId: string; editing: EditingRole; onDone: () => void; onCancel: () => void }) {
  const { data: chain } = useSuspenseQuery(chainQuery(props.chainId));
  const initial = props.editing.mode === "edit" ? props.editing.role : null;
  const [name, setName] = useState(initial?.name ?? "");
  const [allBranches, setAllBranches] = useState(initial?.all_branches ?? true);
  const [permissions, setPermissions] = useState(initial?.permissions ?? []);

  const save = useMutation({
    mutationFn: async () => {
      const body = { name, all_branches: allBranches, permissions };
      if (props.editing.mode === "edit") {
        return unwrap(
          await api.PATCH("/api/chains/{chain_id}/roles/{role_id}", {
            params: { path: { chain_id: props.chainId, role_id: props.editing.role.id } },
            body,
          }),
        );
      }
      return unwrap(
        await api.POST("/api/chains/{chain_id}/roles", { params: { path: { chain_id: props.chainId } }, body }),
      );
    },
    onSuccess: props.onDone,
  });

  return (
    <Dialog open onOpenChange={(open) => !open && props.onCancel()}>
      <DialogContent className="max-h-[90svh] overflow-y-auto sm:max-w-xl">
        <form
          className="grid gap-5"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <DialogHeader>
            <DialogTitle>{props.editing.mode === "edit" ? "Sửa vai mẫu" : "Thêm vai mẫu"}</DialogTitle>
            <DialogDescription>Vd: Quản lý, Thu ngân, Nhân viên giao hàng.</DialogDescription>
          </DialogHeader>
          <Field id="role-name" label="Tên vai">
            <Input id="role-name" required maxLength={50} value={name} onChange={(e) => setName(e.target.value)} />
          </Field>
          <label className="flex items-center gap-2 text-sm">
            <Checkbox checked={allBranches} onCheckedChange={(v) => setAllBranches(v === true)} />
            Mọi chi nhánh (không chọn: chọn chi nhánh lúc mời)
          </label>
          <PermissionMatrix value={permissions} onChange={setPermissions} menus={chain.menus} />
          <FormError message={save.isError ? errorMessage(save.error) : null} />
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={props.onCancel}>
              Huỷ
            </Button>
            <Button type="submit" disabled={save.isPending}>
              {save.isPending ? "Đang lưu…" : "Lưu"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
