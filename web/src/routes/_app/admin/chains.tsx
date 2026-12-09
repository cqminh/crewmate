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
    onSettled: () => queryClient.invalidateQueries({ queryKey: ["admin"] }),
  });

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <SearchInput
          placeholder="Tìm theo tên chuỗi / email chủ"
          onSearch={(v) => {
            setQ(v);
            setPage(1);
          }}
        />
        {chains.data && <Pager page={chains.data.page} onPage={setPage} />}
      </div>
      <FormError
        message={chains.isError ? errorMessage(chains.error) : toggle.isError ? errorMessage(toggle.error) : null}
      />
      <div className="overflow-x-auto rounded-md border">
        <table className="w-full text-sm">
          <thead className="bg-muted/50 text-left text-muted-foreground">
            <tr>
              <th className="px-3 py-2 font-normal">Chuỗi</th>
              <th className="px-3 py-2 font-normal">Chủ</th>
              <th className="px-3 py-2 font-normal">Ngách / app</th>
              <th className="px-3 py-2 text-right font-normal">CN / người / agent</th>
              <th className="px-3 py-2 text-right font-normal">AI tháng này</th>
              <th className="px-3 py-2 font-normal">Trạng thái</th>
              <th className="px-3 py-2" />
            </tr>
          </thead>
          <tbody>
            {chains.data?.items.map((c) => (
              <tr key={c.id} className="border-t align-top">
                <td className="px-3 py-2">
                  <div className="font-medium">{c.name}</div>
                  <div className="text-xs text-muted-foreground">Tạo {formatDateTime(c.created_at)}</div>
                </td>
                <td className="px-3 py-2">
                  <div>{c.owner_name}</div>
                  <div className="text-xs text-muted-foreground">{c.owner_email}</div>
                </td>
                <td className="px-3 py-2">
                  <div>{c.niche_name}</div>
                  <div className="text-xs text-muted-foreground">{c.apps.join(", ") || "Chỉ app lõi"}</div>
                </td>
                <td className="px-3 py-2 text-right">
                  {c.branch_count} / {c.member_count} / {c.agent_count}
                </td>
                <td className="px-3 py-2 text-right">
                  <div>{formatNumber(c.ai_replies_this_month)} trả lời</div>
                  <div className="text-xs text-muted-foreground">
                    {formatNumber(c.ai_calls_this_month)} lượt · {formatNumber(c.ai_tokens_this_month)} token
                  </div>
                </td>
                <td className="px-3 py-2">
                  {c.status === "locked" ? (
                    <Badge variant="destructive">Đã khoá</Badge>
                  ) : (
                    <Badge variant="outline">Hoạt động</Badge>
                  )}
                </td>
                <td className="px-3 py-2 text-right">
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={toggle.isPending}
                    onClick={() => (c.status === "locked" ? toggle.mutate(c) : setConfirm(c))}
                  >
                    {c.status === "locked" ? "Mở khoá" : "Khoá"}
                  </Button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        {chains.data?.items.length === 0 && <p className="p-4 text-sm text-muted-foreground">Không có chuỗi nào.</p>}
      </div>

      <ConfirmDialog
        open={confirm !== null}
        title={`Khoá chuỗi ${confirm?.name ?? ""}?`}
        description="Không ai trong chuỗi vào được nữa và agent của chuỗi dừng. Dữ liệu giữ nguyên; mở khoá lại được bất cứ lúc nào. Chủ chuỗi sẽ thấy việc này trong nhật ký chuỗi."
        confirmLabel="Khoá chuỗi"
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
