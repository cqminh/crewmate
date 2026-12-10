import { useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { Bot, Copy, Mail, Pencil, Plus, RefreshCw, Shield, Trash2, UserMinus, Users } from "lucide-react";
import { toast } from "sonner";
import { api, ensureOk, errorMessage, unwrap } from "@/api/client";
import {
  type AccessValue,
  BranchScope,
  PermissionMatrix,
  summarizeBranches,
  summarizePermissions,
} from "@/components/access-form";
import { Field, FormError, FormNotice } from "@/components/auth-layout";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { PageHeader } from "@/components/page-header";
import { RowMenu } from "@/components/row-menu";
import { useWithReauth } from "@/components/reauth";
import { EmptyState, LoadingRows } from "@/components/states";
import { Avatar, AvatarFallback } from "@/components/ui/avatar";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { DropdownMenuItem, DropdownMenuSeparator } from "@/components/ui/dropdown-menu";
import { FieldContent, FieldDescription, FieldLabel, Field as UiField } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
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
  const invitations = useQuery({ ...invitationsQuery(chainId), enabled: chain.me.is_owner });
  const [inviting, setInviting] = useState(false);
  const refresh = useRefreshTeam(chainId);
  if (!chain.menus.some((m) => m.key === "team")) {
    return <FormNotice message="Bạn không có quyền xem Đội ngũ." />;
  }
  const pending = invitations.data?.length ?? 0;
  return (
    <div className="space-y-6">
      <PageHeader
        title="Đội ngũ"
        description="Người và agent cùng làm việc trong doanh nghiệp. Quyền gắn với từng doanh nghiệp, đổi quyền có hiệu lực ngay."
        actions={
          chain.me.is_owner && (
            <Button onClick={() => setInviting(true)}>
              <Plus /> Mời nhân viên
            </Button>
          )
        }
      />
      <Tabs defaultValue="members">
        <TabsList variant="line">
          <TabsTrigger value="members">Thành viên</TabsTrigger>
          {chain.me.is_owner && (
            <TabsTrigger value="invitations">
              Lời mời
              {pending > 0 && (
                <Badge variant="secondary" className="h-5 min-w-5 px-1.5">
                  {pending}
                </Badge>
              )}
            </TabsTrigger>
          )}
          <TabsTrigger value="roles">Vai mẫu</TabsTrigger>
        </TabsList>
        <TabsContent value="members" className="pt-4">
          <Members chainId={chainId} onInvite={() => setInviting(true)} />
        </TabsContent>
        {chain.me.is_owner && (
          <TabsContent value="invitations" className="pt-4">
            <Invitations chainId={chainId} />
          </TabsContent>
        )}
        <TabsContent value="roles" className="pt-4">
          <Roles chainId={chainId} />
        </TabsContent>
      </Tabs>
      {inviting && (
        <InviteDialog
          chainId={chainId}
          onClose={() => {
            setInviting(false);
            refresh();
          }}
        />
      )}
    </div>
  );
}

const formatDate = (iso: string) => new Date(iso).toLocaleDateString("vi-VN");

function initials(name: string) {
  const parts = name.trim().split(/\s+/);
  return ((parts.at(-1)?.[0] ?? "") + (parts.length > 1 ? (parts[0]?.[0] ?? "") : "")).toUpperCase() || "?";
}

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

function Members({ chainId, onInvite }: { chainId: string; onInvite: () => void }) {
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const members = useQuery(membersQuery(chainId));
  const branches = useQuery(branchesQuery(chainId));
  const refresh = useRefreshTeam(chainId);
  const withReauth = useWithReauth();
  const navigate = useNavigate();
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
    onSuccess: (_, m) => toast.success(`Đã gỡ ${m.display_name} khỏi doanh nghiệp`),
    onError: (err) => toast.error(errorMessage(err)),
    onSettled: refresh,
  });

  if (members.isPending) return <LoadingRows />;
  if (members.isError) return <FormError message={errorMessage(members.error)} />;
  return (
    <div className="space-y-4">
      <div className="overflow-hidden rounded-lg border">
        <Table>
          <TableHeader>
            <TableRow className="bg-muted/50 hover:bg-muted/50">
              <TableHead className="pl-4">Thành viên</TableHead>
              <TableHead>Chi nhánh</TableHead>
              <TableHead>Quyền</TableHead>
              <TableHead className="w-12" />
            </TableRow>
          </TableHeader>
          <TableBody>
            {members.data.map((m) => (
              <TableRow key={m.id}>
                <TableCell className="pl-4">
                  <div className="flex items-center gap-3">
                    <Avatar className="size-9">
                      <AvatarFallback>
                        {m.kind === "agent" ? <Bot className="size-4" /> : initials(m.display_name)}
                      </AvatarFallback>
                    </Avatar>
                    <div className="min-w-0">
                      <p className="flex flex-wrap items-center gap-1.5 font-medium">
                        {m.display_name}
                        {m.is_owner && <Badge>Chủ</Badge>}
                        {m.is_me && <Badge variant="outline">Bạn</Badge>}
                        {m.kind === "agent" && <Badge variant="secondary">Agent</Badge>}
                        {m.status === "paused" && <Badge variant="outline">Tạm dừng</Badge>}
                      </p>
                      {m.email && <p className="truncate text-xs text-muted-foreground">{m.email}</p>}
                    </div>
                  </div>
                </TableCell>
                <TableCell className="text-muted-foreground">
                  {m.is_owner ? "Mọi chi nhánh" : summarizeBranches(m, branches.data ?? [])}
                </TableCell>
                <TableCell className="max-w-72 whitespace-normal text-muted-foreground">
                  {m.is_owner ? "Mọi quyền" : summarizePermissions(m.permissions, chain.menus)}
                </TableCell>
                <TableCell className="pr-4 text-right">
                  {m.kind === "agent" ? (
                    <RowMenu label={`Thao tác với ${m.display_name}`}>
                      <DropdownMenuItem
                        onClick={() =>
                          navigate({ to: "/c/$chainId/agents/$agentId", params: { chainId, agentId: m.id } })
                        }
                      >
                        <Bot /> Mở trang agent
                      </DropdownMenuItem>
                    </RowMenu>
                  ) : (
                    owner &&
                    !m.is_owner && (
                      <RowMenu label={`Thao tác với ${m.display_name}`}>
                        <DropdownMenuItem onClick={() => setEditing(m)}>
                          <Shield /> Sửa quyền
                        </DropdownMenuItem>
                        <DropdownMenuSeparator />
                        <DropdownMenuItem variant="destructive" onClick={() => setRemoving(m)}>
                          <UserMinus /> Gỡ khỏi doanh nghiệp
                        </DropdownMenuItem>
                      </RowMenu>
                    )
                  )}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </div>
      {owner && members.data.length === 1 && (
        <EmptyState
          icon={Users}
          title="Chưa có nhân viên nào"
          description="Mời nhân viên qua email, chọn chi nhánh và quyền theo menu."
          action={
            <Button variant="outline" onClick={onInvite}>
              <Plus /> Mời nhân viên
            </Button>
          }
        />
      )}

      {editing && (
        <EditMemberDialog
          chainId={chainId}
          member={editing}
          onDone={() => {
            toast.success(`Đã lưu quyền của ${editing.display_name}`);
            setEditing(null);
            refresh();
          }}
          onCancel={() => setEditing(null)}
        />
      )}

      <ConfirmDialog
        open={removing !== null}
        title={`Gỡ ${removing?.display_name ?? ""} khỏi doanh nghiệp?`}
        description="Người này mất quyền vào doanh nghiệp ngay. Lịch sử và nhật ký vẫn giữ tên họ. Muốn cho vào lại thì mời lại."
        confirmLabel="Gỡ thành viên"
        destructive
        onCancel={() => setRemoving(null)}
        onConfirm={() => {
          if (removing) remove.mutate(removing);
          setRemoving(null);
        }}
      />
    </div>
  );
}

/** Chọn vai mẫu → điền sẵn phạm vi + quyền (vẫn sửa tiếp được). */
function RolePicker(props: { chainId: string; onPick: (r: Role) => void }) {
  const roles = useQuery(rolesQuery(props.chainId));
  if (!roles.data?.length) return null;
  return (
    <div className="grid gap-2 rounded-lg bg-muted/50 p-3">
      <p className="text-sm font-medium">Điền nhanh theo vai mẫu</p>
      <div className="flex flex-wrap gap-2">
        {roles.data.map((r) => (
          <Button
            key={r.id}
            type="button"
            variant="outline"
            size="sm"
            className="bg-background"
            onClick={() => props.onPick(r)}
          >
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
              {invite.isPending && <Spinner />} Gửi lời mời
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
                toast.success("Đã chép link mời");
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
              {save.isPending && <Spinner />} Lưu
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
    onError: (err) => toast.error(errorMessage(err)),
  });
  const revoke = useMutation({
    mutationFn: async (inv: Invitation) =>
      ensureOk(
        await api.DELETE("/api/chains/{chain_id}/invitations/{invitation_id}", {
          params: { path: { chain_id: chainId, invitation_id: inv.id } },
        }),
      ),
    onSuccess: (_, inv) => toast.success(`Đã huỷ lời mời gửi ${inv.email}`),
    onError: (err) => toast.error(errorMessage(err)),
    onSettled: refresh,
  });

  if (invitations.isPending) return <LoadingRows />;
  if (invitations.isError) return <FormError message={errorMessage(invitations.error)} />;
  if (invitations.data.length === 0) {
    return (
      <EmptyState
        icon={Mail}
        title="Không có lời mời nào đang chờ"
        description="Lời mời đã nhận, đã huỷ không hiện ở đây."
      />
    );
  }

  return (
    <div className="space-y-3">
      <p className="text-sm text-muted-foreground">Gửi lại = link mới, hạn 7 ngày tính lại; link cũ hết dùng được.</p>
      <div className="overflow-hidden rounded-lg border">
        <Table>
          <TableHeader>
            <TableRow className="bg-muted/50 hover:bg-muted/50">
              <TableHead className="pl-4">Email</TableHead>
              <TableHead>Chi nhánh</TableHead>
              <TableHead>Quyền</TableHead>
              <TableHead>Hạn</TableHead>
              <TableHead className="w-12" />
            </TableRow>
          </TableHeader>
          <TableBody>
            {invitations.data.map((inv) => (
              <TableRow key={inv.id}>
                <TableCell className="pl-4 font-medium">{inv.email}</TableCell>
                <TableCell className="text-muted-foreground">{summarizeBranches(inv, branches.data ?? [])}</TableCell>
                <TableCell className="max-w-72 whitespace-normal text-muted-foreground">
                  {summarizePermissions(inv.permissions, chain.menus)}
                </TableCell>
                <TableCell>
                  {inv.status === "expired" ? (
                    <Badge variant="destructive">Hết hạn</Badge>
                  ) : (
                    <span className="text-muted-foreground">{formatDate(inv.expires_at)}</span>
                  )}
                </TableCell>
                <TableCell className="pr-4 text-right">
                  <RowMenu label={`Thao tác với lời mời ${inv.email}`}>
                    <DropdownMenuItem disabled={resend.isPending} onClick={() => resend.mutate(inv)}>
                      <RefreshCw /> Gửi lại
                    </DropdownMenuItem>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem variant="destructive" onClick={() => setRevoking(inv)}>
                      <Trash2 /> Huỷ lời mời
                    </DropdownMenuItem>
                  </RowMenu>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </div>

      {sent && <InviteLinkDialog email={sent.email} path={sent.path} onClose={() => setSent(null)} />}

      <ConfirmDialog
        open={revoking !== null}
        title={`Huỷ lời mời gửi ${revoking?.email ?? ""}?`}
        description="Link mời đã gửi sẽ không dùng được nữa."
        confirmLabel="Huỷ lời mời"
        destructive
        onCancel={() => setRevoking(null)}
        onConfirm={() => {
          if (revoking) revoke.mutate(revoking);
          setRevoking(null);
        }}
      />
    </div>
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
    onSuccess: (_, r) => toast.success(`Đã xoá vai ${r.name}`),
    onError: (err) => toast.error(errorMessage(err)),
    onSettled: refresh,
  });

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-sm text-muted-foreground">
          Để điền nhanh quyền lúc mời / sửa thành viên. Sửa vai mẫu không đổi quyền của người đã được gán trước đó.
        </p>
        {owner && (
          <Button size="sm" variant="outline" onClick={() => setEditing({ mode: "create" })}>
            <Plus /> Thêm vai
          </Button>
        )}
      </div>
      {roles.isPending && <LoadingRows />}
      <FormError message={roles.isError ? errorMessage(roles.error) : null} />
      {roles.data?.length === 0 && (
        <EmptyState icon={Shield} title="Chưa có vai mẫu" description="Vd: Quản lý, Thu ngân, Nhân viên giao hàng." />
      )}
      {!!roles.data?.length && (
        <div className="overflow-hidden rounded-lg border">
          <Table>
            <TableHeader>
              <TableRow className="bg-muted/50 hover:bg-muted/50">
                <TableHead className="pl-4">Vai</TableHead>
                <TableHead>Chi nhánh</TableHead>
                <TableHead>Quyền</TableHead>
                <TableHead className="w-12" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {roles.data.map((r) => (
                <TableRow key={r.id}>
                  <TableCell className="pl-4 font-medium">{r.name}</TableCell>
                  <TableCell className="text-muted-foreground">
                    {r.all_branches ? "Mọi chi nhánh" : "Chọn lúc mời"}
                  </TableCell>
                  <TableCell className="max-w-80 whitespace-normal text-muted-foreground">
                    {summarizePermissions(r.permissions, chain.menus)}
                  </TableCell>
                  <TableCell className="pr-4 text-right">
                    {owner && (
                      <RowMenu label={`Thao tác với vai ${r.name}`}>
                        <DropdownMenuItem onClick={() => setEditing({ mode: "edit", role: r })}>
                          <Pencil /> Sửa
                        </DropdownMenuItem>
                        <DropdownMenuSeparator />
                        <DropdownMenuItem variant="destructive" onClick={() => setDeleting(r)}>
                          <Trash2 /> Xoá
                        </DropdownMenuItem>
                      </RowMenu>
                    )}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      )}

      {editing && (
        <RoleDialog
          chainId={chainId}
          editing={editing}
          onDone={() => {
            toast.success("Đã lưu vai mẫu");
            setEditing(null);
            refresh();
          }}
          onCancel={() => setEditing(null)}
        />
      )}

      <ConfirmDialog
        open={deleting !== null}
        title={`Xoá vai mẫu ${deleting?.name ?? ""}?`}
        description="Người đã được gán vai này vẫn giữ nguyên quyền."
        confirmLabel="Xoá"
        destructive
        onCancel={() => setDeleting(null)}
        onConfirm={() => {
          if (deleting) remove.mutate(deleting);
          setDeleting(null);
        }}
      />
    </div>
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
          <UiField orientation="horizontal">
            <FieldContent>
              <FieldLabel htmlFor="role-all-branches">Mọi chi nhánh</FieldLabel>
              <FieldDescription>Tắt: chọn chi nhánh lúc mời.</FieldDescription>
            </FieldContent>
            <Switch id="role-all-branches" checked={allBranches} onCheckedChange={setAllBranches} />
          </UiField>
          <PermissionMatrix value={permissions} onChange={setPermissions} menus={chain.menus} />
          <FormError message={save.isError ? errorMessage(save.error) : null} />
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={props.onCancel}>
              Huỷ
            </Button>
            <Button type="submit" disabled={save.isPending}>
              {save.isPending && <Spinner />} Lưu
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
