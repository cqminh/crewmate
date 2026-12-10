import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { api, ensureOk, errorMessage } from "@/api/client";
import { Store } from "lucide-react";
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
import { type AdminChain, adminChainsQuery } from "@/lib/admin";
import { formatDateTime, formatNumber } from "@/lib/audit";

export const Route = createFileRoute("/_app/admin/chains")({
  component: Chains,
});

function Chains() {
  const [q, setQ] = useState("");
  const [page, setPage] = useState(1);
  const [confirm, setConfirm] = useState<AdminChain | null>(null);
  const chains = useQuery(adminChainsQuery(q, page));
  const queryClient = useQueryClient();
  const withReauth = useWithReauth();

  const toggle = useMutation({
    mutationFn: (c: AdminChain) =>
      withReauth(async () =>
        ensureOk(
          await api.POST(
            c.status === "locked" ? "/api/admin/chains/{chain_id}/unlock" : "/api/admin/chains/{chain_id}/lock",
            { params: { path: { chain_id: c.id } } },
          ),
        ),
      ),
    onSuccess: (_, c) => toast.success(c.status === "locked" ? `Đã mở khoá ${c.name}` : `Đã khoá ${c.name}`),
    onError: (err) => toast.error(errorMessage(err)),
    onSettled: () => queryClient.invalidateQueries({ queryKey: ["admin"] }),
  });

  return (
    <div className="space-y-4">
      <PageHeader title="Doanh nghiệp" />
      <div className="flex flex-wrap items-center justify-between gap-3">
        <SearchInput
          placeholder="Tìm theo tên doanh nghiệp / email chủ"
          onSearch={(v) => {
            setQ(v);
            setPage(1);
          }}
        />
        {chains.data && <Pager page={chains.data.page} onPage={setPage} />}
      </div>
      <FormError message={chains.isError ? errorMessage(chains.error) : null} />
      {chains.isPending && <LoadingRows rows={5} />}
      {chains.data?.items.length === 0 && <EmptyState icon={Store} title="Không có doanh nghiệp nào" />}
      {!!chains.data?.items.length && (
        <div className="overflow-hidden rounded-lg border">
          <Table>
            <TableHeader>
              <TableRow className="bg-muted/50 hover:bg-muted/50">
                <TableHead className="pl-4">Doanh nghiệp</TableHead>
                <TableHead>Chủ</TableHead>
                <TableHead>App đã cài</TableHead>
                <TableHead className="text-right">CN / người / agent</TableHead>
                <TableHead className="text-right">AI tháng này</TableHead>
                <TableHead>Trạng thái</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {chains.data?.items.map((c) => (
                <TableRow key={c.id} className="align-top">
                  <TableCell className="pl-4">
                    <div className="font-medium">{c.name}</div>
                    <div className="text-xs text-muted-foreground">Tạo {formatDateTime(c.created_at)}</div>
                  </TableCell>
                  <TableCell>
                    <div>{c.owner_name}</div>
                    <div className="text-xs text-muted-foreground">{c.owner_email}</div>
                  </TableCell>
                  <TableCell>
                    {c.apps.join(", ") || <span className="text-muted-foreground">Chỉ app lõi</span>}
                  </TableCell>
                  <TableCell className="text-right">
                    {c.branch_count} / {c.member_count} / {c.agent_count}
                  </TableCell>
                  <TableCell className="text-right">
                    <div>{formatNumber(c.ai_replies_this_month)} trả lời</div>
                    <div className="text-xs text-muted-foreground">
                      {formatNumber(c.ai_calls_this_month)} lượt · {formatNumber(c.ai_tokens_this_month)} token
                    </div>
                  </TableCell>
                  <TableCell>
                    {c.status === "locked" ? (
                      <Badge variant="destructive">Đã khoá</Badge>
                    ) : (
                      <Badge variant="outline">Hoạt động</Badge>
                    )}
                  </TableCell>
                  <TableCell className="pr-4 text-right">
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={toggle.isPending}
                      onClick={() => (c.status === "locked" ? toggle.mutate(c) : setConfirm(c))}
                    >
                      {c.status === "locked" ? "Mở khoá" : "Khoá"}
                    </Button>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      )}

      <ConfirmDialog
        open={confirm !== null}
        title={`Khoá doanh nghiệp ${confirm?.name ?? ""}?`}
        description="Không ai trong doanh nghiệp vào được nữa và mọi agent dừng. Dữ liệu giữ nguyên; mở khoá lại được bất cứ lúc nào. Chủ doanh nghiệp sẽ thấy việc này trong nhật ký."
        confirmLabel="Khoá doanh nghiệp"
        destructive
        onCancel={() => setConfirm(null)}
        onConfirm={() => {
          if (confirm) toggle.mutate(confirm);
          setConfirm(null);
        }}
      />
    </div>
  );
}
