import { useCallback, useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { BellRing, History, Link2, RefreshCw, SlidersHorizontal, Unplug, Warehouse } from "lucide-react";
import { toast } from "sonner";
import { api, ensureOk, errorMessage, unwrap } from "@/api/client";
import { Field, FormError, FormNotice } from "@/components/auth-layout";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { Pager, SearchInput } from "@/components/list-controls";
import { PageHeader } from "@/components/page-header";
import { useWithReauth } from "@/components/reauth";
import { RowMenu } from "@/components/row-menu";
import { SimpleSelect } from "@/components/simple-select";
import { EmptyState, LoadingRows } from "@/components/states";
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
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { formatDateTime } from "@/lib/audit";
import {
  type HaravanView,
  type LevelView,
  REASONS,
  REASON_LABEL,
  type StockFilter,
  type StockReason,
  type StockRow,
  haravanQuery,
  movesQuery,
  stockQuery,
} from "@/lib/inventory";
import { type ChainDetail, branchesQuery, chainQuery } from "@/lib/org";
import { newUuid } from "@/lib/uuid";

/** Kho: tồn theo chi nhánh (mỗi chi nhánh = 1 kho), lịch sử điều chỉnh, kết nối Haravan. */
export const Route = createFileRoute("/_app/c/$chainId/inventory")({
  component: InventoryPage,
});

type Tab = "stock" | "moves" | "haravan";

function InventoryPage() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const menu = chain.menus.find((m) => m.key === "inventory");
  const [tab, setTab] = useState<Tab>("stock");
  if (!menu) return <FormNotice message="Bạn không có quyền xem Kho." />;
  const canEdit = chain.me.is_owner || menu.level === "edit";

  return (
    <div className="space-y-6">
      <PageHeader title="Kho" description="Mỗi chi nhánh là 1 kho. Có thể bán = tồn thực tế − đang giữ cho đơn." />
      <Tabs value={tab} onValueChange={(v) => setTab(v as Tab)}>
        <TabsList variant="line">
          <TabsTrigger value="stock">Tồn kho</TabsTrigger>
          <TabsTrigger value="moves">Lịch sử</TabsTrigger>
          <TabsTrigger value="haravan">Haravan</TabsTrigger>
        </TabsList>
      </Tabs>
      {tab === "stock" && <StockTab chain={chain} canEdit={canEdit} />}
      {tab === "moves" && <MovesTab chain={chain} />}
      {tab === "haravan" && <HaravanTab chain={chain} canEdit={canEdit} />}
    </div>
  );
}

/** Chi nhánh đang mở mà người xem được vào (để chọn lọc). */
function useMyBranches(chain: ChainDetail) {
  const branches = useQuery(branchesQuery(chain.id));
  return (branches.data ?? []).filter(
    (b) => b.status === "open" && (chain.me.all_branches || chain.me.branch_ids.includes(b.id)),
  );
}

function BranchFilter(props: { chain: ChainDetail; value: string; onChange: (id: string) => void }) {
  const branches = useMyBranches(props.chain);
  if (branches.length < 2) return null;
  return (
    <SimpleSelect
      aria-label="Chi nhánh"
      className="w-52"
      value={props.value || "all"}
      options={[{ value: "all", label: "Mọi chi nhánh" }, ...branches.map((b) => ({ value: b.id, label: b.name }))]}
      onChange={(v) => props.onChange(v === "all" ? "" : v)}
    />
  );
}

const FILTERS: { value: StockFilter["filter"]; label: string }[] = [
  { value: "all", label: "Tất cả" },
  { value: "low", label: "Sắp hết" },
  { value: "out", label: "Hết hàng" },
  { value: "untracked", label: "Không theo dõi tồn" },
];

type Target = { row: StockRow; level: LevelView; branchName: string };

function rowLabel(r: { product_name: string; variant_name: string }) {
  return r.variant_name ? `${r.product_name} — ${r.variant_name}` : r.product_name;
}

function StockTab(props: { chain: ChainDetail; canEdit: boolean }) {
  const chainId = props.chain.id;
  const [filter, setFilter] = useState<StockFilter>({ branchId: "", q: "", filter: "all", page: 1 });
  const stock = useQuery(stockQuery(chainId, filter));
  const queryClient = useQueryClient();
  const [adjusting, setAdjusting] = useState<Target | null>(null);
  const [reorder, setReorder] = useState<StockRow | null>(null);
  const onSearch = useCallback((q: string) => setFilter((f) => (f.q === q ? f : { ...f, q, page: 1 })), []);

  const refresh = () => queryClient.invalidateQueries({ queryKey: ["chains", chainId, "inventory"] });

  const setTracked = useMutation({
    mutationFn: async ({ row, tracked }: { row: StockRow; tracked: boolean }) =>
      ensureOk(
        await api.PUT("/api/chains/{chain_id}/inventory/settings", {
          params: { path: { chain_id: chainId } },
          body: { variant_id: row.variant_id, tracked },
        }),
      ),
    onSuccess: (_, v) => toast.success(v.tracked ? "Đã bật theo dõi tồn" : "Đã tắt theo dõi tồn (bán không giới hạn)"),
    onError: (err) => toast.error(errorMessage(err)),
    onSettled: refresh,
  });

  const data = stock.data;
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <BranchFilter
          chain={props.chain}
          value={filter.branchId}
          onChange={(branchId) => setFilter((f) => ({ ...f, branchId, page: 1 }))}
        />
        <SearchInput placeholder="Tìm theo tên, mã SKU…" onSearch={onSearch} />
        <SimpleSelect
          aria-label="Lọc tồn"
          className="w-48"
          value={filter.filter}
          options={FILTERS}
          onChange={(v) => setFilter((f) => ({ ...f, filter: v, page: 1 }))}
        />
      </div>
      {stock.isPending && <LoadingRows rows={4} />}
      <FormError message={stock.isError ? errorMessage(stock.error) : null} />
      {data && data.branches.length === 0 && (
        <FormNotice message="Bạn chưa được giao chi nhánh nào đang mở, nên không có kho để xem." />
      )}
      {data && data.branches.length > 0 && data.rows.length === 0 && (
        <EmptyState
          icon={Warehouse}
          title={filter.q || filter.filter !== "all" ? "Không có sản phẩm khớp bộ lọc" : "Chưa có sản phẩm đang bán"}
          description="Thêm sản phẩm ở trang Sản phẩm, hoặc kết nối Haravan (tab Haravan) để lấy sản phẩm và tồn kho về."
        />
      )}
      {data && data.rows.length > 0 && (
        <>
          <div className="overflow-x-auto rounded-lg border">
            <Table>
              <TableHeader>
                <TableRow className="bg-muted/50 hover:bg-muted/50">
                  <TableHead className="pl-4">Sản phẩm</TableHead>
                  {data.branches.map((b) => (
                    <TableHead key={b.id} className="text-right">
                      <span title={b.haravan_location ? `Đồng bộ với kho Haravan "${b.haravan_location}"` : undefined}>
                        {b.name}
                        {b.haravan_location && <Link2 className="ml-1 inline size-3 text-muted-foreground" />}
                      </span>
                    </TableHead>
                  ))}
                  <TableHead className="w-12" />
                </TableRow>
              </TableHeader>
              <TableBody>
                {data.rows.map((r) => (
                  <TableRow key={r.variant_id}>
                    <TableCell className="max-w-80 pl-4 whitespace-normal">
                      <p className="flex flex-wrap items-center gap-2 font-medium">
                        {rowLabel(r)}
                        {r.haravan && <Badge variant="outline">Haravan</Badge>}
                      </p>
                      <p className="text-xs text-muted-foreground">{[r.sku, r.unit].filter(Boolean).join(" · ")}</p>
                    </TableCell>
                    {r.levels.map((l, i) => (
                      <TableCell key={l.branch_id} className="text-right">
                        <LevelCell
                          row={r}
                          level={l}
                          onAdjust={
                            props.canEdit && r.tracked
                              ? () => setAdjusting({ row: r, level: l, branchName: data.branches[i]?.name ?? "" })
                              : undefined
                          }
                        />
                      </TableCell>
                    ))}
                    <TableCell className="pr-4 text-right">
                      {props.canEdit && (
                        <RowMenu label={`Thao tác với ${rowLabel(r)}`}>
                          {r.tracked && (
                            <DropdownMenuItem onClick={() => setReorder(r)}>
                              <BellRing /> Ngưỡng sắp hết
                            </DropdownMenuItem>
                          )}
                          {!r.haravan && (
                            <DropdownMenuItem
                              disabled={setTracked.isPending}
                              onClick={() => setTracked.mutate({ row: r, tracked: !r.tracked })}
                            >
                              <SlidersHorizontal /> {r.tracked ? "Tắt theo dõi tồn" : "Bật theo dõi tồn"}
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
          <Pager page={data} onPage={(page) => setFilter((f) => ({ ...f, page }))} />
          {props.canEdit && (
            <p className="text-xs text-muted-foreground">Bấm vào số tồn để nhập hàng / kiểm kê / ghi hàng hỏng.</p>
          )}
        </>
      )}

      {adjusting && (
        <AdjustDialog
          chainId={chainId}
          target={adjusting}
          onDone={() => {
            setAdjusting(null);
            refresh();
          }}
          onCancel={() => setAdjusting(null)}
        />
      )}
      {reorder && data && (
        <ReorderDialog
          chainId={chainId}
          row={reorder}
          branches={data.branches}
          onDone={() => {
            setReorder(null);
            refresh();
          }}
          onCancel={() => setReorder(null)}
        />
      )}
    </div>
  );
}

function LevelCell(props: { row: StockRow; level: LevelView; onAdjust?: () => void }) {
  const { level } = props;
  if (!props.row.tracked) return <span className="text-muted-foreground">Không giới hạn</span>;
  const content = (
    <span className="inline-flex flex-col items-end">
      <span
        className={
          level.available <= 0
            ? "font-medium text-destructive"
            : level.low
              ? "font-medium text-amber-600"
              : "font-medium"
        }
      >
        {level.available.toLocaleString("vi-VN")}
      </span>
      {(level.committed > 0 || level.incoming > 0) && (
        <span className="text-xs text-muted-foreground">
          {[
            `tồn ${level.on_hand}`,
            level.committed > 0 ? `giữ ${level.committed}` : null,
            level.incoming > 0 ? `đang về ${level.incoming}` : null,
          ]
            .filter(Boolean)
            .join(" · ")}
        </span>
      )}
    </span>
  );
  if (!props.onAdjust) return content;
  return (
    <Button variant="ghost" size="sm" className="h-auto py-1 tabular-nums" onClick={props.onAdjust}>
      {content}
    </Button>
  );
}

function AdjustDialog(props: { chainId: string; target: Target; onDone: () => void; onCancel: () => void }) {
  const { row, level, branchName } = props.target;
  const [mode, setMode] = useState<"delta" | "set">("delta");
  const [quantity, setQuantity] = useState("");
  const [reason, setReason] = useState<Exclude<StockReason, "sync">>("newproduct");
  const [note, setNote] = useState("");
  // Sinh 1 lần mỗi lần mở hộp: gửi lại (mạng chập chờn) không điều chỉnh 2 lần.
  const [requestId] = useState(newUuid);
  const [error, setError] = useState<string | null>(null);

  const adjust = useMutation({
    mutationFn: async (qty: number) =>
      unwrap(
        await api.POST("/api/chains/{chain_id}/inventory/adjust", {
          params: { path: { chain_id: props.chainId } },
          body: {
            variant_id: row.variant_id,
            branch_id: level.branch_id,
            mode,
            quantity: qty,
            reason: mode === "set" ? "count" : reason,
            note: note.trim(),
            request_id: requestId,
          },
        }),
      ),
    onSuccess: (res) => {
      toast.success(
        res.haravan
          ? `Đã cập nhật tồn: ${res.level.on_hand} (đã ghi lên Haravan)`
          : `Đã cập nhật tồn: ${res.level.on_hand}`,
      );
      props.onDone();
    },
    onError: (err) => setError(errorMessage(err)),
  });

  const submit = () => {
    setError(null);
    const n = Number(quantity.trim());
    if (!quantity.trim() || !Number.isInteger(n)) return setError("Nhập số nguyên.");
    if (mode === "set" && n < 0) return setError("Tồn thực tế không âm.");
    if (mode === "delta" && n === 0) return setError("Nhập số khác 0.");
    adjust.mutate(n);
  };

  const n = Number(quantity);
  const preview = quantity.trim() && Number.isInteger(n) ? (mode === "set" ? n : level.on_hand + n) : null;

  return (
    <Dialog open onOpenChange={(open) => !open && props.onCancel()}>
      <DialogContent className="sm:max-w-md">
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
        >
          <DialogHeader>
            <DialogTitle>Điều chỉnh tồn</DialogTitle>
            <DialogDescription>
              {rowLabel(row)} · {branchName}. Tồn thực tế hiện tại: {level.on_hand}.
            </DialogDescription>
          </DialogHeader>
          {row.haravan && (
            <FormNotice message="Sản phẩm đồng bộ từ Haravan: thay đổi sẽ ghi lên Haravan (theo số tồn mới nhất trên Haravan lúc lưu)." />
          )}
          <ToggleGroup
            aria-label="Cách điều chỉnh"
            variant="outline"
            spacing={0}
            value={[mode]}
            onValueChange={(v) => v[0] && setMode(v[0] as "delta" | "set")}
          >
            {(
              [
                ["delta", "Cộng / trừ"],
                ["set", "Kiểm kê (đặt số mới)"],
              ] as const
            ).map(([value, label]) => (
              <ToggleGroupItem
                key={value}
                value={value}
                className="px-3 aria-pressed:bg-primary aria-pressed:text-primary-foreground"
              >
                {label}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
          <Field
            id="adjust-quantity"
            label={mode === "set" ? "Tồn thực tế sau kiểm kê" : "Số lượng (âm = trừ)"}
            hint={preview !== null ? `Tồn sau khi lưu: ${preview}` : undefined}
          >
            <Input
              id="adjust-quantity"
              inputMode="numeric"
              autoFocus
              required
              placeholder={mode === "set" ? "Ví dụ 24" : "Ví dụ 10 hoặc -2"}
              value={quantity}
              onChange={(e) => setQuantity(e.target.value)}
            />
          </Field>
          {mode === "delta" && (
            <Field id="adjust-reason" label="Lý do">
              <SimpleSelect
                id="adjust-reason"
                value={reason}
                options={REASONS.filter((r) => r.value !== "count")}
                onChange={setReason}
              />
            </Field>
          )}
          <Field id="adjust-note" label="Ghi chú">
            <Input id="adjust-note" maxLength={300} value={note} onChange={(e) => setNote(e.target.value)} />
          </Field>
          <FormError message={error} />
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={props.onCancel}>
              Huỷ
            </Button>
            <Button type="submit" disabled={adjust.isPending}>
              {adjust.isPending && <Spinner />} Lưu
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function ReorderDialog(props: {
  chainId: string;
  row: StockRow;
  branches: { id: string; name: string }[];
  onDone: () => void;
  onCancel: () => void;
}) {
  const [branchId, setBranchId] = useState(props.branches[0]?.id ?? "");
  const current = (id: string) => props.row.levels.find((l) => l.branch_id === id)?.reorder_point;
  const [value, setValue] = useState(() => String(current(branchId) ?? ""));
  const [error, setError] = useState<string | null>(null);

  const save = useMutation({
    mutationFn: async (reorder_point: number | null) =>
      ensureOk(
        await api.PUT("/api/chains/{chain_id}/inventory/settings", {
          params: { path: { chain_id: props.chainId } },
          body: { variant_id: props.row.variant_id, reorder: { branch_id: branchId, reorder_point } },
        }),
      ),
    onSuccess: () => {
      toast.success("Đã lưu ngưỡng sắp hết");
      props.onDone();
    },
    onError: (err) => setError(errorMessage(err)),
  });

  return (
    <Dialog open onOpenChange={(open) => !open && props.onCancel()}>
      <DialogContent className="sm:max-w-sm">
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            setError(null);
            const t = value.trim();
            if (t === "") return save.mutate(null);
            const n = Number(t);
            if (!Number.isInteger(n) || n < 0) return setError("Nhập số nguyên không âm, hoặc để trống.");
            save.mutate(n);
          }}
        >
          <DialogHeader>
            <DialogTitle>Ngưỡng sắp hết</DialogTitle>
            <DialogDescription>
              {rowLabel(props.row)}: còn có thể bán ≤ ngưỡng thì báo "Sắp hết". Để trống = không cảnh báo.
            </DialogDescription>
          </DialogHeader>
          {props.branches.length > 1 && (
            <Field id="reorder-branch" label="Chi nhánh">
              <SimpleSelect
                id="reorder-branch"
                value={branchId}
                options={props.branches.map((b) => ({ value: b.id, label: b.name }))}
                onChange={(id) => {
                  setBranchId(id);
                  setValue(String(current(id) ?? ""));
                }}
              />
            </Field>
          )}
          <Field id="reorder-value" label="Ngưỡng">
            <Input id="reorder-value" inputMode="numeric" value={value} onChange={(e) => setValue(e.target.value)} />
          </Field>
          <FormError message={error} />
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

const MOVE_STATUS: Record<string, { label: string; variant: "secondary" | "destructive" } | undefined> = {
  pending: { label: "Chưa rõ đã ghi lên Haravan", variant: "secondary" },
  failed: { label: "Haravan từ chối", variant: "destructive" },
};

function MovesTab(props: { chain: ChainDetail }) {
  const [branchId, setBranchId] = useState("");
  const moves = useQuery(movesQuery(props.chain.id, branchId));
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <BranchFilter chain={props.chain} value={branchId} onChange={setBranchId} />
        <p className="text-sm text-muted-foreground">200 lần thay đổi gần nhất.</p>
      </div>
      {moves.isPending && <LoadingRows rows={4} />}
      <FormError message={moves.isError ? errorMessage(moves.error) : null} />
      {moves.data && moves.data.length === 0 && (
        <EmptyState
          icon={History}
          title="Chưa có thay đổi tồn kho"
          description="Nhập hàng, kiểm kê… sẽ ghi lại ở đây."
        />
      )}
      {moves.data && moves.data.length > 0 && (
        <div className="overflow-x-auto rounded-lg border">
          <Table>
            <TableHeader>
              <TableRow className="bg-muted/50 hover:bg-muted/50">
                <TableHead className="pl-4">Thời gian</TableHead>
                <TableHead>Sản phẩm</TableHead>
                <TableHead>Chi nhánh</TableHead>
                <TableHead className="text-right">Thay đổi</TableHead>
                <TableHead className="text-right">Tồn sau</TableHead>
                <TableHead>Lý do</TableHead>
                <TableHead className="pr-4">Người làm</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {moves.data.map((m) => {
                const status = MOVE_STATUS[m.status];
                return (
                  <TableRow key={m.id}>
                    <TableCell className="pl-4 text-muted-foreground">{formatDateTime(m.created_at)}</TableCell>
                    <TableCell className="max-w-72 whitespace-normal">
                      <p>{rowLabel(m)}</p>
                      {m.sku && <p className="text-xs text-muted-foreground">{m.sku}</p>}
                    </TableCell>
                    <TableCell>{m.branch_name}</TableCell>
                    <TableCell
                      className={`text-right tabular-nums ${m.delta < 0 ? "text-destructive" : "text-emerald-600"}`}
                    >
                      {m.delta > 0 ? `+${m.delta}` : m.delta}
                    </TableCell>
                    <TableCell className="text-right tabular-nums">{m.on_hand_after ?? "—"}</TableCell>
                    <TableCell className="max-w-64 whitespace-normal">
                      <p className="flex flex-wrap items-center gap-2">
                        {REASON_LABEL[m.reason]}
                        {status && <Badge variant={status.variant}>{status.label}</Badge>}
                      </p>
                      {m.note && <p className="text-xs text-muted-foreground">{m.note}</p>}
                    </TableCell>
                    <TableCell className="pr-4 text-muted-foreground">{m.member_name ?? "Haravan"}</TableCell>
                  </TableRow>
                );
              })}
            </TableBody>
          </Table>
        </div>
      )}
    </div>
  );
}

function HaravanTab(props: { chain: ChainDetail; canEdit: boolean }) {
  const chainId = props.chain.id;
  const owner = props.chain.me.is_owner;
  const haravan = useQuery(haravanQuery(chainId));
  const queryClient = useQueryClient();
  const withReauth = useWithReauth();
  const [connecting, setConnecting] = useState(false);
  const [disconnecting, setDisconnecting] = useState(false);
  const branches = useMyBranches(props.chain);

  const update = (view: HaravanView) => {
    queryClient.setQueryData(haravanQuery(chainId).queryKey, view);
    queryClient.invalidateQueries({ queryKey: ["chains", chainId, "inventory", "stock"] });
    queryClient.invalidateQueries({ queryKey: ["chains", chainId, "products"] });
  };

  const sync = useMutation({
    mutationFn: async () =>
      unwrap(await api.POST("/api/chains/{chain_id}/haravan/sync", { params: { path: { chain_id: chainId } } })),
    onSuccess: (v) => {
      update(v);
      toast.success("Đang đồng bộ với Haravan");
    },
    onError: (err) => toast.error(errorMessage(err)),
  });

  const disconnect = useMutation({
    mutationFn: () =>
      withReauth(async () =>
        unwrap(await api.DELETE("/api/chains/{chain_id}/haravan", { params: { path: { chain_id: chainId } } })),
      ),
    onSuccess: (v) => {
      update(v);
      toast.success("Đã ngắt kết nối Haravan");
    },
    onError: (err) => toast.error(errorMessage(err)),
  });

  const mapLocation = useMutation({
    mutationFn: async ({ id, branchId }: { id: number; branchId: string | null }) =>
      unwrap(
        await api.PUT("/api/chains/{chain_id}/haravan/locations/{location_id}", {
          params: { path: { chain_id: chainId, location_id: id } },
          body: { branch_id: branchId },
        }),
      ),
    onSuccess: (v) => {
      update(v);
      toast.success("Đã gắn kho với chi nhánh");
    },
    onError: (err) => toast.error(errorMessage(err)),
  });

  if (haravan.isPending) return <LoadingRows rows={3} />;
  if (haravan.isError) return <FormError message={errorMessage(haravan.error)} />;
  const h = haravan.data;

  if (!h.connected) {
    return (
      <div className="space-y-4">
        <EmptyState
          icon={Link2}
          title="Chưa kết nối Haravan"
          description="Kết nối để lấy sản phẩm, giá và tồn kho từ Haravan về (tự đồng bộ khoảng 10 phút / lần). Sửa tồn ở đây sẽ ghi ngược lên Haravan. Không tạo đơn trên Haravan."
          action={
            owner ? (
              <Button onClick={() => setConnecting(true)}>
                <Link2 /> Kết nối Haravan
              </Button>
            ) : (
              <p className="text-sm text-muted-foreground">Chỉ chủ doanh nghiệp kết nối được.</p>
            )
          }
        />
        {connecting && (
          <ConnectDialog
            chainId={chainId}
            onDone={(v) => {
              update(v);
              setConnecting(false);
              toast.success(`Đã kết nối ${v.shop_name ?? "Haravan"}, đang đồng bộ lần đầu`);
            }}
            onCancel={() => setConnecting(false)}
          />
        )}
      </div>
    );
  }

  const branchOptions = [
    { value: "none", label: "Không gắn" },
    ...branches.map((b) => ({
      value: b.id,
      label: b.name,
      disabled: h.locations.some((l) => l.branch_id === b.id),
    })),
  ];
  const branchName = (id: string | null | undefined) => branches.find((b) => b.id === id)?.name ?? "Chi nhánh khác";

  return (
    <div className="space-y-6">
      <Card>
        <CardHeader>
          <CardTitle className="flex flex-wrap items-center gap-2">
            {h.shop_name ?? "Haravan"}
            {h.syncing ? (
              <Badge variant="secondary">
                <Spinner /> Đang đồng bộ
              </Badge>
            ) : h.sync_error ? (
              <Badge variant="destructive">Lỗi đồng bộ</Badge>
            ) : (
              <Badge variant="outline">Đã kết nối</Badge>
            )}
          </CardTitle>
          <CardDescription>
            {[h.shop_domain, h.token_hint ? `token …${h.token_hint}` : null].filter(Boolean).join(" · ")}
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-4">
          <dl className="grid gap-x-6 gap-y-1 text-sm sm:grid-cols-[auto_1fr]">
            <dt className="text-muted-foreground">Sản phẩm đồng bộ</dt>
            <dd>{h.products.toLocaleString("vi-VN")}</dd>
            <dt className="text-muted-foreground">Đồng bộ gần nhất</dt>
            <dd>{h.synced_at ? formatDateTime(h.synced_at) : "Chưa có"}</dd>
            {h.next_sync_at && !h.syncing && (
              <>
                <dt className="text-muted-foreground">Lần kế tiếp</dt>
                <dd>{formatDateTime(h.next_sync_at)}</dd>
              </>
            )}
          </dl>
          <FormError message={h.sync_error} />
          <div className="flex flex-wrap gap-2">
            {props.canEdit && (
              <Button variant="outline" disabled={h.syncing || sync.isPending} onClick={() => sync.mutate()}>
                {sync.isPending ? <Spinner /> : <RefreshCw />} Đồng bộ ngay
              </Button>
            )}
            {owner && (
              <>
                <Button variant="outline" onClick={() => setConnecting(true)}>
                  <Link2 /> Đổi token
                </Button>
                <Button variant="ghost" className="text-destructive" onClick={() => setDisconnecting(true)}>
                  <Unplug /> Ngắt kết nối
                </Button>
              </>
            )}
          </div>
        </CardContent>
      </Card>

      <div className="space-y-2">
        <h2 className="text-base font-semibold">Kho Haravan ↔ chi nhánh</h2>
        <p className="text-sm text-muted-foreground">
          Tồn của kho Haravan đồng bộ vào chi nhánh được gắn. Kho chưa gắn thì không đồng bộ tồn.
        </p>
        <div className="overflow-hidden rounded-lg border">
          <Table>
            <TableHeader>
              <TableRow className="bg-muted/50 hover:bg-muted/50">
                <TableHead className="pl-4">Kho trên Haravan</TableHead>
                <TableHead className="pr-4">Chi nhánh</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {h.locations.map((l) => (
                <TableRow key={l.id}>
                  <TableCell className="pl-4">
                    <span className="flex items-center gap-2">
                      {l.name}
                      {l.is_primary && <Badge variant="secondary">Kho chính</Badge>}
                    </span>
                  </TableCell>
                  <TableCell className="pr-4">
                    {owner ? (
                      <SimpleSelect
                        aria-label={`Chi nhánh cho ${l.name}`}
                        className="w-56"
                        size="sm"
                        value={l.branch_id ?? "none"}
                        disabled={mapLocation.isPending}
                        options={
                          l.branch_id && !branches.some((b) => b.id === l.branch_id)
                            ? [...branchOptions, { value: l.branch_id, label: branchName(l.branch_id) }]
                            : branchOptions.map((o) => (o.value === l.branch_id ? { ...o, disabled: false } : o))
                        }
                        onChange={(v) => mapLocation.mutate({ id: l.id, branchId: v === "none" ? null : v })}
                      />
                    ) : (
                      <span className="text-muted-foreground">
                        {l.branch_id ? branchName(l.branch_id) : "Không gắn"}
                      </span>
                    )}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      </div>

      {connecting && (
        <ConnectDialog
          chainId={chainId}
          onDone={(v) => {
            update(v);
            setConnecting(false);
            toast.success("Đã đổi token Haravan");
          }}
          onCancel={() => setConnecting(false)}
        />
      )}
      <ConfirmDialog
        open={disconnecting}
        title="Ngắt kết nối Haravan?"
        description="Sản phẩm và tồn đã lấy về vẫn giữ, nhưng không đồng bộ nữa và sửa được trực tiếp trong app. Kết nối lại cùng cửa hàng sẽ nối lại sản phẩm theo mã."
        confirmLabel="Ngắt kết nối"
        destructive
        onCancel={() => setDisconnecting(false)}
        onConfirm={() => {
          setDisconnecting(false);
          disconnect.mutate();
        }}
      />
    </div>
  );
}

function ConnectDialog(props: { chainId: string; onDone: (v: HaravanView) => void; onCancel: () => void }) {
  const [token, setToken] = useState("");
  const withReauth = useWithReauth();
  const connect = useMutation({
    mutationFn: () =>
      withReauth(async () =>
        unwrap(
          await api.PUT("/api/chains/{chain_id}/haravan", {
            params: { path: { chain_id: props.chainId } },
            body: { token: token.trim() },
          }),
        ),
      ),
    onSuccess: props.onDone,
  });
  return (
    <Dialog open onOpenChange={(open) => !open && props.onCancel()}>
      <DialogContent className="sm:max-w-md">
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            connect.mutate();
          }}
        >
          <DialogHeader>
            <DialogTitle>Kết nối Haravan</DialogTitle>
            <DialogDescription>
              Trên Haravan: Ứng dụng → Private app → tạo app với quyền đọc cửa hàng, đọc sản phẩm, đọc và ghi tồn kho
              (com.read_shop, com.read_products, com.read_inventories, com.write_inventories) → sao chép Access token
              dán vào đây.
            </DialogDescription>
          </DialogHeader>
          <Field id="haravan-token" label="Access token" hint="Token được mã hoá khi lưu, không hiện lại.">
            <Input
              id="haravan-token"
              type="password"
              autoComplete="off"
              autoFocus
              required
              value={token}
              onChange={(e) => setToken(e.target.value)}
            />
          </Field>
          <FormError message={connect.isError ? errorMessage(connect.error) : null} />
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={props.onCancel}>
              Huỷ
            </Button>
            <Button type="submit" disabled={connect.isPending || !token.trim()}>
              {connect.isPending && <Spinner />} Kết nối
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
