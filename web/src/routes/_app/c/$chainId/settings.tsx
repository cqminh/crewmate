import { useState } from "react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { Plus } from "lucide-react";
import { api, errorMessage, unwrap } from "@/api/client";
import { Field, FormError, FormNotice } from "@/components/auth-layout";
import { BranchFields, type BranchFormValue, toBranchInput } from "@/components/branch-form";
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
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { actionLabel, changesSummary, formatDateTime, formatNumber } from "@/lib/audit";
import { type Branch, branchesQuery, chainQuery, defaultHours, summarizeHours } from "@/lib/org";

export const Route = createFileRoute("/_app/c/$chainId/settings")({
  component: Settings,
});

function Settings() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  if (!chain.menus.some((m) => m.key === "settings")) {
    return <p className="text-sm text-muted-foreground">Bạn không có quyền xem Cài đặt.</p>;
  }
  return (
    <div className="max-w-3xl space-y-6">
      <h1 className="text-2xl font-semibold tracking-tight">Cài đặt</h1>
      <ChainInfo chainId={chainId} />
      <Branches chainId={chainId} />
      {chain.me.is_owner && <AiUsage chainId={chainId} />}
      {chain.me.is_owner && <ChainAudit chainId={chainId} />}
    </div>
  );
}

function ChainInfo({ chainId }: { chainId: string }) {
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const queryClient = useQueryClient();
  const [name, setName] = useState(chain.name);
  const [phone, setPhone] = useState(chain.phone ?? "");
  const [saved, setSaved] = useState(false);
  const owner = chain.me.is_owner;

  const save = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.PATCH("/api/chains/{chain_id}", {
          params: { path: { chain_id: chainId } },
          body: { name, phone: phone.trim() || null },
        }),
      ),
    onSuccess: () => {
      setSaved(true);
      queryClient.invalidateQueries({ queryKey: ["chains"] });
    },
  });

  return (
    <Card>
      <CardHeader>
        <CardTitle>Thông tin chuỗi</CardTitle>
        <CardDescription>{owner ? "Chỉ chủ chuỗi sửa được." : "Chỉ chủ chuỗi sửa được phần này."}</CardDescription>
      </CardHeader>
      <CardContent>
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            setSaved(false);
            save.mutate();
          }}
        >
          <Field id="chain-name" label="Tên chuỗi">
            <Input
              id="chain-name"
              required
              maxLength={100}
              disabled={!owner}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          </Field>
          <Field id="chain-phone" label="Số điện thoại">
            <Input
              id="chain-phone"
              type="tel"
              maxLength={20}
              disabled={!owner}
              value={phone}
              onChange={(e) => setPhone(e.target.value)}
            />
          </Field>
          <p className="text-sm text-muted-foreground">Ngách: {chain.niche_name}</p>
          <FormError message={save.isError ? errorMessage(save.error) : null} />
          <FormNotice message={saved ? "Đã lưu." : null} />
          {owner && (
            <Button type="submit" className="justify-self-start" disabled={save.isPending}>
              {save.isPending ? "Đang lưu…" : "Lưu"}
            </Button>
          )}
        </form>
      </CardContent>
    </Card>
  );
}

type Editing = { mode: "create" } | { mode: "edit"; branch: Branch };

function Branches({ chainId }: { chainId: string }) {
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const branches = useQuery(branchesQuery(chainId));
  const queryClient = useQueryClient();
  const [editing, setEditing] = useState<Editing | null>(null);
  const [closing, setClosing] = useState<Branch | null>(null);
  const owner = chain.me.is_owner;

  const refresh = () => {
    queryClient.invalidateQueries({ queryKey: ["chains", chainId, "branches"] });
    queryClient.invalidateQueries({ queryKey: ["chains"], exact: true });
  };

  const setStatus = useMutation({
    mutationFn: async ({ branch, action }: { branch: Branch; action: "close" | "reopen" }) => {
      const params = { path: { chain_id: chainId, branch_id: branch.id } };
      return unwrap(
        action === "close"
          ? await api.POST("/api/chains/{chain_id}/branches/{branch_id}/close", { params })
          : await api.POST("/api/chains/{chain_id}/branches/{branch_id}/reopen", { params }),
      );
    },
    onSettled: () => {
      setClosing(null);
      refresh();
    },
  });

  return (
    <Card>
      <CardHeader className="flex flex-row items-start gap-4">
        <div className="flex-1 space-y-1.5">
          <CardTitle>Chi nhánh</CardTitle>
          <CardDescription>
            Chi nhánh không xoá được (đơn, lịch hẹn cũ vẫn gắn vào), chỉ đóng / mở lại.
          </CardDescription>
        </div>
        {owner && (
          <Button size="sm" onClick={() => setEditing({ mode: "create" })}>
            <Plus /> Thêm chi nhánh
          </Button>
        )}
      </CardHeader>
      <CardContent className="space-y-3">
        {branches.isPending && <p className="text-sm text-muted-foreground">Đang tải…</p>}
        <FormError message={branches.isError ? errorMessage(branches.error) : null} />
        <FormError message={setStatus.isError ? errorMessage(setStatus.error) : null} />
        <ul className="divide-y">
          {branches.data?.map((b) => (
            <li key={b.id} className="flex flex-wrap items-start gap-3 py-3">
              <div className="min-w-0 flex-1 space-y-0.5">
                <p className="flex items-center gap-2 font-medium">
                  {b.name}
                  {b.status === "closed" && <Badge variant="secondary">Đã đóng</Badge>}
                </p>
                <p className="text-sm text-muted-foreground">
                  {[b.address, b.phone].filter(Boolean).join(" · ") || "Chưa có địa chỉ"}
                </p>
                <p className="text-xs text-muted-foreground">{summarizeHours(b.opening_hours)}</p>
              </div>
              {owner && (
                <div className="flex gap-2">
                  <Button variant="outline" size="sm" onClick={() => setEditing({ mode: "edit", branch: b })}>
                    Sửa
                  </Button>
                  {b.status === "open" ? (
                    <Button variant="ghost" size="sm" onClick={() => setClosing(b)}>
                      Đóng
                    </Button>
                  ) : (
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={setStatus.isPending}
                      onClick={() => setStatus.mutate({ branch: b, action: "reopen" })}
                    >
                      Mở lại
                    </Button>
                  )}
                </div>
              )}
            </li>
          ))}
        </ul>
      </CardContent>

      {editing && (
        <BranchDialog
          chainId={chainId}
          editing={editing}
          onDone={() => {
            setEditing(null);
            refresh();
          }}
          onCancel={() => setEditing(null)}
        />
      )}

      <AlertDialog open={closing !== null} onOpenChange={(open) => !open && setClosing(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Đóng chi nhánh {closing?.name}?</AlertDialogTitle>
            <AlertDialogDescription>
              Dữ liệu cũ của chi nhánh vẫn giữ nguyên. Có thể mở lại bất cứ lúc nào.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Huỷ</AlertDialogCancel>
            <AlertDialogAction
              disabled={setStatus.isPending}
              onClick={() => closing && setStatus.mutate({ branch: closing, action: "close" })}
            >
              Đóng chi nhánh
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Card>
  );
}

function BranchDialog(props: { chainId: string; editing: Editing; onDone: () => void; onCancel: () => void }) {
  const initial: BranchFormValue =
    props.editing.mode === "edit"
      ? {
          name: props.editing.branch.name,
          address: props.editing.branch.address,
          phone: props.editing.branch.phone ?? "",
          opening_hours: props.editing.branch.opening_hours,
        }
      : { name: "", address: "", phone: "", opening_hours: defaultHours() };
  const [value, setValue] = useState(initial);

  const save = useMutation({
    mutationFn: async () => {
      const body = toBranchInput(value);
      if (props.editing.mode === "edit") {
        return unwrap(
          await api.PATCH("/api/chains/{chain_id}/branches/{branch_id}", {
            params: { path: { chain_id: props.chainId, branch_id: props.editing.branch.id } },
            body,
          }),
        );
      }
      return unwrap(
        await api.POST("/api/chains/{chain_id}/branches", {
          params: { path: { chain_id: props.chainId } },
          body,
        }),
      );
    },
    onSuccess: props.onDone,
  });

  return (
    <Dialog open onOpenChange={(open) => !open && props.onCancel()}>
      <DialogContent className="max-h-[90svh] overflow-y-auto sm:max-w-xl">
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <DialogHeader>
            <DialogTitle>{props.editing.mode === "edit" ? "Sửa chi nhánh" : "Thêm chi nhánh"}</DialogTitle>
            <DialogDescription>Giờ mở cửa theo giờ Việt Nam.</DialogDescription>
          </DialogHeader>
          <BranchFields value={value} onChange={setValue} idPrefix="dialog-branch" />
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

// ---------- Mức dùng AI (chủ chuỗi) ----------

function AiUsage({ chainId }: { chainId: string }) {
  const [month, setMonth] = useState<string | null>(null);
  const usage = useQuery({
    queryKey: ["chains", chainId, "usage", month],
    queryFn: async () =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/usage", {
          params: { path: { chain_id: chainId }, query: month ? { month } : {} },
        }),
      ),
  });
  const data = usage.data;
  const months = data ? Array.from(new Set([data.month, ...data.months.map((m) => m.month)])) : [];

  return (
    <Card>
      <CardHeader>
        <CardTitle>Mức dùng AI</CardTitle>
        <CardDescription>
          Số câu trả lời và lượt gọi AI theo tháng (giờ Việt Nam). Hiện miễn phí, chỉ đếm để theo dõi.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        {usage.isError && <FormError message={errorMessage(usage.error)} />}
        {data && (
          <>
            <div className="flex flex-wrap gap-2">
              {months.map((m) => (
                <Button
                  key={m}
                  size="sm"
                  variant={m === data.month ? "default" : "outline"}
                  onClick={() => setMonth(m)}
                >
                  {m.slice(5)}/{m.slice(0, 4)}
                </Button>
              ))}
            </div>
            <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
              <Stat label="Câu trả lời" value={data.totals.replies} />
              <Stat label="Lượt gọi AI" value={data.totals.calls} />
              <Stat label="Token vào" value={data.totals.tokens_in} />
              <Stat label="Token ra" value={data.totals.tokens_out} />
            </div>
            {data.rows.length === 0 ? (
              <p className="text-sm text-muted-foreground">Tháng này chưa dùng AI.</p>
            ) : (
              <table className="w-full text-sm">
                <thead className="text-left text-muted-foreground">
                  <tr>
                    <th className="py-1 font-normal">Agent</th>
                    <th className="py-1 font-normal">Chi nhánh</th>
                    <th className="py-1 text-right font-normal">Trả lời</th>
                    <th className="py-1 text-right font-normal">Lượt gọi</th>
                    <th className="py-1 text-right font-normal">Token</th>
                  </tr>
                </thead>
                <tbody>
                  {data.rows.map((r, i) => (
                    <tr key={i} className="border-t">
                      <td className="py-1.5">
                        {r.agent_name ?? "Khác"}
                        {r.is_test && <span className="text-muted-foreground"> (chạy thử)</span>}
                      </td>
                      <td className="py-1.5">{r.branch_name ?? "—"}</td>
                      <td className="py-1.5 text-right">{formatNumber(r.totals.replies)}</td>
                      <td className="py-1.5 text-right">{formatNumber(r.totals.calls)}</td>
                      <td className="py-1.5 text-right">
                        {formatNumber(r.totals.tokens_in + r.totals.tokens_out)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </>
        )}
      </CardContent>
    </Card>
  );
}

function Stat({ label, value }: { label: string; value: number }) {
  return (
    <div className="rounded-md border p-3">
      <div className="text-xs text-muted-foreground">{label}</div>
      <div className="text-lg font-semibold">{formatNumber(value)}</div>
    </div>
  );
}

// ---------- Nhật ký chuỗi (chủ chuỗi) ----------

function actorName(e: { actor_kind: string; actor_name?: string | null }): string {
  if (e.actor_kind === "admin") return "Quản trị Crewmate";
  if (e.actor_kind === "system") return "Hệ thống";
  return e.actor_name ?? "—";
}

function ChainAudit({ chainId }: { chainId: string }) {
  const log = useInfiniteQuery({
    queryKey: ["chains", chainId, "audit"],
    initialPageParam: null as string | null,
    queryFn: async ({ pageParam }) =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/audit", {
          params: { path: { chain_id: chainId }, query: pageParam ? { before: pageParam } : {} },
        }),
      ),
    getNextPageParam: (last) => last.next_before ?? null,
  });
  const items = log.data?.pages.flatMap((p) => p.items) ?? [];

  return (
    <Card>
      <CardHeader>
        <CardTitle>Nhật ký</CardTitle>
        <CardDescription>Ai đã làm gì trong chuỗi, mới nhất trước.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        {log.isError && <FormError message={errorMessage(log.error)} />}
        <ul className="divide-y text-sm">
          {items.map((e) => (
            <li key={e.id} className="py-2">
              <div className="flex flex-wrap items-baseline gap-x-2">
                <span className="font-medium">{actionLabel(e.action)}</span>
                <span className="text-muted-foreground">bởi {actorName(e)}</span>
                <span className="ml-auto text-xs text-muted-foreground">{formatDateTime(e.created_at)}</span>
              </div>
              {changesSummary(e.changes) && (
                <div className="mt-0.5 break-words text-xs text-muted-foreground">{changesSummary(e.changes)}</div>
              )}
            </li>
          ))}
        </ul>
        {log.hasNextPage && (
          <Button variant="outline" size="sm" disabled={log.isFetchingNextPage} onClick={() => log.fetchNextPage()}>
            {log.isFetchingNextPage ? "Đang tải…" : "Xem thêm"}
          </Button>
        )}
      </CardContent>
    </Card>
  );
}
