import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { api, ensureOk, errorMessage } from "@/api/client";
import { UserCog } from "lucide-react";
import { toast } from "sonner";
import { FormError } from "@/components/auth-layout";
import { PageHeader } from "@/components/page-header";
import { EmptyState, LoadingRows } from "@/components/states";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { Pager, SearchInput } from "@/components/list-controls";
import { useWithReauth } from "@/components/reauth";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet";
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
          await api.POST(
            u.status === "locked" ? "/api/admin/users/{user_id}/unlock" : "/api/admin/users/{user_id}/lock",
            {
              params: { path: { user_id: u.id } },
            },
          ),
        ),
      ),
    onSuccess: (_, u) => toast.success(u.status === "locked" ? `Đã mở khoá ${u.email}` : `Đã khoá ${u.email}`),
    onError: (err) => toast.error(errorMessage(err)),
    onSettled: () => queryClient.invalidateQueries({ queryKey: ["admin"] }),
  });

  return (
    <div className="space-y-4">
      <PageHeader title="Người dùng" />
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
      <FormError message={users.isError ? errorMessage(users.error) : null} />
      {users.isPending && <LoadingRows rows={5} />}
      {users.data?.items.length === 0 && <EmptyState icon={UserCog} title="Không có người dùng nào" />}
      {!!users.data?.items.length && (
        <div className="overflow-hidden rounded-lg border">
          <Table>
            <TableHeader>
              <TableRow className="bg-muted/50 hover:bg-muted/50">
                <TableHead className="pl-4">Email</TableHead>
                <TableHead>Tên</TableHead>
                <TableHead>Đăng nhập cuối</TableHead>
                <TableHead className="text-right">Làm chủ / tham gia</TableHead>
                <TableHead>Trạng thái</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {users.data?.items.map((u) => (
                <TableRow key={u.id}>
                  <TableCell className="pl-4 font-medium">
                    {u.email}
                    {!u.email_verified && (
                      <span className="ml-1 text-xs font-normal text-muted-foreground">(chưa xác minh)</span>
                    )}
                  </TableCell>
                  <TableCell>{u.name}</TableCell>
                  <TableCell className="text-muted-foreground">
                    {u.last_login_at ? formatDateTime(u.last_login_at) : "—"}
                  </TableCell>
                  <TableCell className="text-right">
                    {u.owned_chains} / {u.joined_chains}
                  </TableCell>
                  <TableCell>
                    <div className="flex gap-1">
                      {u.system_role === "admin" && <Badge variant="secondary">Admin</Badge>}
                      {u.status === "locked" ? (
                        <Badge variant="destructive">Đã khoá</Badge>
                      ) : (
                        <Badge variant="outline">Hoạt động</Badge>
                      )}
                    </div>
                  </TableCell>
                  <TableCell className="space-x-1 pr-4 text-right">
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
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      )}

      <ConfirmDialog
        open={confirm !== null}
        title={`Khoá ${confirm?.email ?? ""}?`}
        description="Người này bị đăng xuất khỏi mọi thiết bị ngay và không đăng nhập được nữa. Doanh nghiệp họ làm chủ vẫn chạy bình thường. Mở khoá lại được bất cứ lúc nào."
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
    <Sheet open onOpenChange={(open) => !open && onClose()}>
      <SheetContent className="sm:max-w-md">
        <SheetHeader>
          <SheetTitle>{d?.user.name ?? "Người dùng"}</SheetTitle>
          <SheetDescription>{d?.user.email}</SheetDescription>
        </SheetHeader>
        <div className="space-y-3 px-4">
          <FormError message={detail.isError ? errorMessage(detail.error) : null} />
          {d && (
            <div className="space-y-3 text-sm">
              <p className="text-muted-foreground">
                Tạo lúc {formatDateTime(d.user.created_at)} ·{" "}
                {d.user.email_verified ? "đã xác minh email" : "chưa xác minh email"}
              </p>
              {d.chains.length === 0 ? (
                <p className="text-muted-foreground">Chưa thuộc doanh nghiệp nào.</p>
              ) : (
                <ul className="divide-y rounded-lg border">
                  {d.chains.map((c) => (
                    <li key={c.chain_id} className="flex items-center gap-2 px-3 py-2">
                      <span className="font-medium">{c.chain_name}</span>
                      <span className="text-muted-foreground">
                        {c.is_owner ? "Chủ" : c.member_status === "active" ? "Thành viên" : "Đã rời"}
                      </span>
                      {c.chain_status === "locked" && (
                        <Badge variant="destructive" className="ml-auto">
                          Doanh nghiệp bị khoá
                        </Badge>
                      )}
                    </li>
                  ))}
                </ul>
              )}
            </div>
          )}
        </div>
      </SheetContent>
    </Sheet>
  );
}
