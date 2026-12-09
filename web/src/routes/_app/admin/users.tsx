import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { api, ensureOk, errorMessage } from "@/api/client";
import { FormError } from "@/components/auth-layout";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { Pager, SearchInput } from "@/components/list-controls";
import { useWithReauth } from "@/components/reauth";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { type AdminUser, adminUserQuery, adminUsersQuery } from "@/lib/admin";
import { formatDateTime } from "@/lib/audit";

export const Route = createFileRoute("/_app/admin/users")({
  component: Users,
});

function Users() {
  const [q, setQ] = useState("");
  const [page, setPage] = useState(1);
  const [detail, setDetail] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<AdminUser | null>(null);
  const users = useQuery(adminUsersQuery(q, page));
  const queryClient = useQueryClient();
  const withReauth = useWithReauth();

  const toggle = useMutation({
    mutationFn: (u: AdminUser) =>
      withReauth(async () =>
        ensureOk(
          await api.POST(u.status === "locked" ? "/api/admin/users/{user_id}/unlock" : "/api/admin/users/{user_id}/lock", {
            params: { path: { user_id: u.id } },
          }),
        ),
      ),
    onSettled: () => queryClient.invalidateQueries({ queryKey: ["admin"] }),
  });

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <SearchInput
          placeholder="Tìm theo email / tên"
          onSearch={(v) => {
            setQ(v);
            setPage(1);
          }}
        />
        {users.data && <Pager page={users.data.page} onPage={setPage} />}
      </div>
      <FormError message={users.isError ? errorMessage(users.error) : toggle.isError ? errorMessage(toggle.error) : null} />
      <div className="overflow-x-auto rounded-md border">
        <table className="w-full text-sm">
          <thead className="bg-muted/50 text-left text-muted-foreground">
            <tr>
              <th className="px-3 py-2 font-normal">Email</th>
              <th className="px-3 py-2 font-normal">Tên</th>
              <th className="px-3 py-2 font-normal">Đăng nhập cuối</th>
              <th className="px-3 py-2 text-right font-normal">Làm chủ / tham gia</th>
              <th className="px-3 py-2 font-normal">Trạng thái</th>
              <th className="px-3 py-2" />
            </tr>
          </thead>
          <tbody>
            {users.data?.items.map((u) => (
              <tr key={u.id} className="border-t">
                <td className="px-3 py-2">
                  {u.email}
                  {!u.email_verified && <span className="ml-1 text-xs text-muted-foreground">(chưa xác minh)</span>}
                </td>
                <td className="px-3 py-2">{u.name}</td>
                <td className="px-3 py-2 text-muted-foreground">
                  {u.last_login_at ? formatDateTime(u.last_login_at) : "—"}
                </td>
                <td className="px-3 py-2 text-right">
                  {u.owned_chains} / {u.joined_chains}
                </td>
                <td className="px-3 py-2">
                  <div className="flex gap-1">
                    {u.system_role === "admin" && <Badge variant="secondary">Admin</Badge>}
                    {u.status === "locked" ? (
                      <Badge variant="destructive">Đã khoá</Badge>
                    ) : (
                      <Badge variant="outline">Hoạt động</Badge>
                    )}
                  </div>
                </td>
                <td className="px-3 py-2 text-right whitespace-nowrap">
                  <Button size="sm" variant="ghost" onClick={() => setDetail(u.id)}>
                    Chi tiết
                  </Button>
                  {u.system_role !== "admin" && (
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={toggle.isPending}
                      onClick={() => (u.status === "locked" ? toggle.mutate(u) : setConfirm(u))}
                    >
                      {u.status === "locked" ? "Mở khoá" : "Khoá"}
                    </Button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        {users.data?.items.length === 0 && <p className="p-4 text-sm text-muted-foreground">Không có người dùng nào.</p>}
      </div>

      <ConfirmDialog
        open={confirm !== null}
        title={`Khoá ${confirm?.email ?? ""}?`}
        description="Người này bị đăng xuất khỏi mọi thiết bị ngay và không đăng nhập được nữa. Chuỗi họ làm chủ vẫn chạy bình thường. Mở khoá lại được bất cứ lúc nào."
        confirmLabel="Khoá"
        destructive
        onCancel={() => setConfirm(null)}
        onConfirm={() => {
          if (confirm) toggle.mutate(confirm);
          setConfirm(null);
        }}
      />
      {detail && <UserDetail id={detail} onClose={() => setDetail(null)} />}
    </div>
  );
}

function UserDetail({ id, onClose }: { id: string; onClose: () => void }) {
  const detail = useQuery(adminUserQuery(id));
  const d = detail.data;
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{d?.user.name ?? "Người dùng"}</DialogTitle>
          <DialogDescription>{d?.user.email}</DialogDescription>
        </DialogHeader>
        <FormError message={detail.isError ? errorMessage(detail.error) : null} />
        {d && (
          <div className="space-y-3 text-sm">
            <p className="text-muted-foreground">
              Tạo lúc {formatDateTime(d.user.created_at)} ·{" "}
              {d.user.email_verified ? "đã xác minh email" : "chưa xác minh email"}
            </p>
            {d.chains.length === 0 ? (
              <p className="text-muted-foreground">Chưa thuộc chuỗi nào.</p>
            ) : (
              <ul className="divide-y rounded-md border">
                {d.chains.map((c) => (
                  <li key={c.chain_id} className="flex items-center gap-2 px-3 py-2">
                    <span className="font-medium">{c.chain_name}</span>
                    <span className="text-muted-foreground">
                      {c.is_owner ? "Chủ chuỗi" : c.member_status === "active" ? "Thành viên" : "Đã rời"}
                    </span>
                    {c.chain_status === "locked" && (
                      <Badge variant="destructive" className="ml-auto">
                        Chuỗi bị khoá
                      </Badge>
                    )}
                  </li>
                ))}
              </ul>
            )}
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}
