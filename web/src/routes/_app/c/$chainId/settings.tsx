import { useState } from "react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { Building2, DoorClosed, DoorOpen, Pencil, Plus, ScrollText, Sparkles } from "lucide-react";
import { toast } from "sonner";
import { api, errorMessage, unwrap } from "@/api/client";
import { Field, FormError, FormNotice } from "@/components/auth-layout";
import { BranchFields, type BranchFormValue, toBranchInput } from "@/components/branch-form";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { PageHeader } from "@/components/page-header";
import { RowMenu } from "@/components/row-menu";
import { SimpleSelect } from "@/components/simple-select";
import { EmptyState, LoadingRows } from "@/components/states";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { DropdownMenuItem, DropdownMenuSeparator } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { AuditList } from "@/components/audit-list";
import { formatNumber } from "@/lib/audit";
import { type Branch, branchesQuery, chainQuery, defaultHours, summarizeHours } from "@/lib/org";

export const Route = createFileRoute("/_app/c/$chainId/settings")({
  component: Settings,
});

function Settings() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  if (!chain.menus.some((m) => m.key === "settings")) {
    return <FormNotice message="Bạn không có quyền xem Cài đặt." />;
  }
  const owner = chain.me.is_owner;
  return (
    <div className="space-y-6">
      <PageHeader title="Cài đặt" description="Thông tin doanh nghiệp, chi nhánh, mức dùng AI và nhật ký." />
      <Tabs defaultValue="general">
        <TabsList variant="line">
          <TabsTrigger value="general">Chung</TabsTrigger>
          {owner && <TabsTrigger value="usage">Mức dùng AI</TabsTrigger>}
          {owner && <TabsTrigger value="audit">Nhật ký</TabsTrigger>}
        </TabsList>
        <TabsContent value="general" className="space-y-6 pt-4">
          <ChainInfo chainId={chainId} />
          <Branches chainId={chainId} />
        </TabsContent>
        {owner && (
          <TabsContent value="usage" className="pt-4">
            <AiUsage chainId={chainId} />
          </TabsContent>
        )}
        {owner && (
          <TabsContent value="audit" className="pt-4">
            <ChainAudit chainId={chainId} />
          </TabsContent>
        )}
      </Tabs>
    </div>
  );
}

function ChainInfo({ chainId }: { chainId: string }) {
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const queryClient = useQueryClient();
  const [name, setName] = useState(chain.name);
  const [phone, setPhone] = useState(chain.phone ?? "");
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
      toast.success("Đã lưu thông tin doanh nghiệp");
      queryClient.invalidateQueries({ queryKey: ["chains"] });
    },
  });

  return (
    <Card>
      <CardHeader>
        <CardTitle>Thông tin doanh nghiệp</CardTitle>
        <CardDescription>Chỉ chủ doanh nghiệp sửa được.</CardDescription>
      </CardHeader>
      <CardContent>
        <form
          className="grid gap-4 sm:grid-cols-2"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <Field id="chain-name" label="Tên doanh nghiệp">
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
          <div className="sm:col-span-2">
            <FormError message={save.isError ? errorMessage(save.error) : null} />
          </div>
          {owner && (
            <div className="sm:col-span-2">
              <Button type="submit" disabled={save.isPending}>
                {save.isPending && <Spinner />} Lưu
              </Button>
            </div>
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
    onSuccess: (_, v) =>
      toast.success(v.action === "close" ? `Đã đóng ${v.branch.name}` : `Đã mở lại ${v.branch.name}`),
    onError: (err) => toast.error(errorMessage(err)),
    onSettled: refresh,
  });

  return (
    <Card>
      <CardHeader>
        <CardTitle>Chi nhánh</CardTitle>
        <CardDescription>Chi nhánh không xoá được (đơn, lịch hẹn cũ vẫn gắn vào), chỉ đóng / mở lại.</CardDescription>
        {owner && (
          <CardAction>
            <Button size="sm" variant="outline" onClick={() => setEditing({ mode: "create" })}>
              <Plus /> Thêm chi nhánh
            </Button>
          </CardAction>
        )}
      </CardHeader>
      <CardContent className="space-y-3">
        {branches.isPending && <LoadingRows rows={2} />}
        <FormError message={branches.isError ? errorMessage(branches.error) : null} />
        {branches.data && (
          <div className="overflow-hidden rounded-lg border">
            <Table>
              <TableHeader>
                <TableRow className="bg-muted/50 hover:bg-muted/50">
                  <TableHead className="pl-4">Chi nhánh</TableHead>
                  <TableHead>Giờ mở cửa</TableHead>
                  <TableHead className="w-12" />
                </TableRow>
              </TableHeader>
              <TableBody>
                {branches.data.map((b) => (
                  <TableRow key={b.id} className={b.status === "closed" ? "text-muted-foreground" : undefined}>
                    <TableCell className="pl-4">
                      <div className="flex items-start gap-3">
                        <Building2 className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                        <div className="min-w-0">
                          <p className="flex items-center gap-2 font-medium">
                            {b.name}
                            {b.status === "closed" && <Badge variant="secondary">Đã đóng</Badge>}
                          </p>
                          <p className="truncate text-xs text-muted-foreground">
                            {[b.address, b.phone].filter(Boolean).join(" · ") || "Chưa có địa chỉ"}
                          </p>
                        </div>
                      </div>
                    </TableCell>
                    <TableCell className="max-w-64 whitespace-normal text-muted-foreground">
                      {summarizeHours(b.opening_hours)}
                    </TableCell>
                    <TableCell className="pr-4 text-right">
                      {owner && (
                        <RowMenu label={`Thao tác với ${b.name}`}>
                          <DropdownMenuItem onClick={() => setEditing({ mode: "edit", branch: b })}>
                            <Pencil /> Sửa
                          </DropdownMenuItem>
                          <DropdownMenuSeparator />
                          {b.status === "open" ? (
                            <DropdownMenuItem variant="destructive" onClick={() => setClosing(b)}>
                              <DoorClosed /> Đóng chi nhánh
                            </DropdownMenuItem>
                          ) : (
                            <DropdownMenuItem
                              disabled={setStatus.isPending}
                              onClick={() => setStatus.mutate({ branch: b, action: "reopen" })}
                            >
                              <DoorOpen /> Mở lại
                            </DropdownMenuItem>
                          )}
                        </RowMenu>
                      )}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        )}
      </CardContent>

      {editing && (
        <BranchDialog
          chainId={chainId}
          editing={editing}
          onDone={() => {
            toast.success("Đã lưu chi nhánh");
            setEditing(null);
            refresh();
          }}
          onCancel={() => setEditing(null)}
        />
      )}

      <ConfirmDialog
        open={closing !== null}
        title={`Đóng chi nhánh ${closing?.name ?? ""}?`}
        description="Dữ liệu cũ của chi nhánh vẫn giữ nguyên. Có thể mở lại bất cứ lúc nào."
        confirmLabel="Đóng chi nhánh"
        destructive
        onCancel={() => setClosing(null)}
        onConfirm={() => {
          if (closing) setStatus.mutate({ branch: closing, action: "close" });
          setClosing(null);
        }}
      />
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
          className="grid gap-4 sm:grid-cols-2"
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
              {save.isPending && <Spinner />} Lưu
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
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-sm text-muted-foreground">
          Số câu trả lời và lượt gọi AI theo tháng (giờ Việt Nam). Hiện miễn phí, chỉ đếm để theo dõi.
        </p>
        {data && (
          <SimpleSelect
            aria-label="Tháng"
            className="w-40"
            value={data.month}
            onChange={setMonth}
            options={months.map((m) => ({ value: m, label: `Tháng ${m.slice(5)}/${m.slice(0, 4)}` }))}
          />
        )}
      </div>
      {usage.isPending && <LoadingRows rows={2} />}
      {usage.isError && <FormError message={errorMessage(usage.error)} />}
      {data && (
        <>
          <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
            <Stat label="Câu trả lời" value={data.totals.replies} />
            <Stat label="Lượt gọi AI" value={data.totals.calls} />
            <Stat label="Token vào" value={data.totals.tokens_in} />
            <Stat label="Token ra" value={data.totals.tokens_out} />
          </div>
          {data.rows.length === 0 ? (
            <EmptyState icon={Sparkles} title="Tháng này chưa dùng AI" />
          ) : (
            <div className="overflow-hidden rounded-lg border">
              <Table>
                <TableHeader>
                  <TableRow className="bg-muted/50 hover:bg-muted/50">
                    <TableHead className="pl-4">Agent</TableHead>
                    <TableHead>Chi nhánh</TableHead>
                    <TableHead className="text-right">Trả lời</TableHead>
                    <TableHead className="text-right">Lượt gọi</TableHead>
                    <TableHead className="pr-4 text-right">Token</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {data.rows.map((r, i) => (
                    <TableRow key={i}>
                      <TableCell className="pl-4">
                        {r.agent_name ?? "Khác"}
                        {r.is_test && (
                          <Badge variant="outline" className="ml-2">
                            Chạy thử
                          </Badge>
                        )}
                      </TableCell>
                      <TableCell className="text-muted-foreground">{r.branch_name ?? "—"}</TableCell>
                      <TableCell className="text-right tabular-nums">{formatNumber(r.totals.replies)}</TableCell>
                      <TableCell className="text-right tabular-nums">{formatNumber(r.totals.calls)}</TableCell>
                      <TableCell className="pr-4 text-right tabular-nums">
                        {formatNumber(r.totals.tokens_in + r.totals.tokens_out)}
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </div>
          )}
        </>
      )}
    </div>
  );
}

function Stat({ label, value }: { label: string; value: number }) {
  return (
    <Card size="sm">
      <CardHeader>
        <CardDescription>{label}</CardDescription>
        <CardTitle className="text-2xl tabular-nums">{formatNumber(value)}</CardTitle>
      </CardHeader>
    </Card>
  );
}

// ---------- Nhật ký chuỗi (chủ chuỗi) ----------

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
    <div className="space-y-3">
      <p className="text-sm text-muted-foreground">Ai đã làm gì trong doanh nghiệp, mới nhất trước.</p>
      {log.isPending && <LoadingRows />}
      {log.isError && <FormError message={errorMessage(log.error)} />}
      {log.data && items.length === 0 && <EmptyState icon={ScrollText} title="Chưa có hoạt động nào" />}
      {items.length > 0 && (
        <AuditList
          items={items.map((e) => ({
            ...e,
            actor:
              e.actor_kind === "admin"
                ? "Quản trị Crewmate"
                : e.actor_kind === "system"
                  ? "Hệ thống"
                  : (e.actor_name ?? "—"),
          }))}
        />
      )}
      {log.hasNextPage && (
        <Button variant="outline" size="sm" disabled={log.isFetchingNextPage} onClick={() => log.fetchNextPage()}>
          {log.isFetchingNextPage && <Spinner />} Xem thêm
        </Button>
      )}
    </div>
  );
}
