import { useCallback, useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { Eye, EyeOff, Package, Pencil, Plus, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { api, errorMessage, unwrap } from "@/api/client";
import { Field, FormError, FormNotice } from "@/components/auth-layout";
import { Pager, SearchInput } from "@/components/list-controls";
import { PageHeader } from "@/components/page-header";
import { RowMenu } from "@/components/row-menu";
import { SimpleSelect } from "@/components/simple-select";
import { EmptyState, LoadingRows } from "@/components/states";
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
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Textarea } from "@/components/ui/textarea";
import { chainQuery } from "@/lib/org";
import {
  type Product,
  type ProductFilter,
  type ProductInput,
  formatPrice,
  priceRange,
  productsQuery,
  sourceLabel,
} from "@/lib/products";
import { newUuid } from "@/lib/uuid";

/** Sản phẩm (app Catalog): xem cần quyền xem, thêm / sửa / ẩn cần quyền sửa. Không xoá, chỉ ẩn. */
export const Route = createFileRoute("/_app/c/$chainId/products")({
  component: ProductsPage,
});

const STATUS_OPTIONS: { value: ProductFilter["status"]; label: string }[] = [
  { value: "active", label: "Đang bán" },
  { value: "hidden", label: "Đã ẩn" },
  { value: "all", label: "Tất cả trạng thái" },
];

const SOURCE_OPTIONS: { value: "any" | "haravan" | "local"; label: string }[] = [
  { value: "any", label: "Mọi nguồn" },
  { value: "haravan", label: "Từ Haravan" },
  { value: "local", label: "Tạo trong app" },
];

type Editing = { mode: "create" } | { mode: "edit"; product: Product };

function ProductsPage() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const menu = chain.menus.find((m) => m.key === "products");
  const canEdit = chain.me.is_owner || menu?.level === "edit";
  const [filter, setFilter] = useState<ProductFilter>({ q: "", status: "active", source: "", page: 1 });
  const products = useQuery({ ...productsQuery(chainId, filter), enabled: !!menu });
  const queryClient = useQueryClient();
  const [editing, setEditing] = useState<Editing | null>(null);
  const onSearch = useCallback((q: string) => setFilter((f) => (f.q === q ? f : { ...f, q, page: 1 })), []);

  const refresh = () => {
    queryClient.invalidateQueries({ queryKey: ["chains", chainId, "products"] });
    queryClient.invalidateQueries({ queryKey: ["chains", chainId, "inventory"] });
  };

  const setStatus = useMutation({
    mutationFn: async ({ product, status }: { product: Product; status: Product["status"] }) =>
      unwrap(
        await api.POST("/api/chains/{chain_id}/products/{product_id}/status", {
          params: { path: { chain_id: chainId, product_id: product.id } },
          body: { status },
        }),
      ),
    onSuccess: (p) => toast.success(p.status === "hidden" ? `Đã ẩn ${p.name}` : `Đã bán lại ${p.name}`),
    onError: (err) => toast.error(errorMessage(err)),
    onSettled: refresh,
  });

  if (!menu) return <FormNotice message="Bạn không có quyền xem Sản phẩm." />;

  const data = products.data;
  const filtered = filter.q !== "" || filter.status !== "active" || filter.source !== "";

  return (
    <div className="space-y-6">
      <PageHeader
        title="Sản phẩm"
        description="Giá và mã sản phẩm AI dùng để báo giá lấy từ đây. Sản phẩm không xoá, chỉ ẩn."
        actions={
          canEdit && (
            <Button onClick={() => setEditing({ mode: "create" })}>
              <Plus /> Thêm sản phẩm
            </Button>
          )
        }
      />
      <div className="flex flex-wrap items-center gap-2">
        <SearchInput placeholder="Tìm theo tên, mã, nhóm…" onSearch={onSearch} />
        <SimpleSelect
          aria-label="Trạng thái"
          className="w-44"
          value={filter.status}
          options={STATUS_OPTIONS}
          onChange={(status) => setFilter((f) => ({ ...f, status, page: 1 }))}
        />
        <SimpleSelect
          aria-label="Nguồn"
          className="w-44"
          value={filter.source === "" ? "any" : filter.source}
          options={SOURCE_OPTIONS}
          onChange={(v) => setFilter((f) => ({ ...f, source: v === "any" ? "" : v, page: 1 }))}
        />
      </div>

      {products.isPending && <LoadingRows rows={4} />}
      <FormError message={products.isError ? errorMessage(products.error) : null} />
      {data && data.items.length === 0 && (
        <EmptyState
          icon={Package}
          title={filtered ? "Không có sản phẩm khớp bộ lọc" : "Chưa có sản phẩm"}
          description={
            filtered
              ? "Thử bỏ bớt điều kiện lọc."
              : "Thêm sản phẩm ở đây, hoặc cài app Kho và kết nối Haravan để lấy sản phẩm về."
          }
          action={
            canEdit &&
            !filtered && (
              <Button onClick={() => setEditing({ mode: "create" })}>
                <Plus /> Thêm sản phẩm
              </Button>
            )
          }
        />
      )}
      {data && data.items.length > 0 && (
        <>
          <div className="overflow-hidden rounded-lg border">
            <Table>
              <TableHeader>
                <TableRow className="bg-muted/50 hover:bg-muted/50">
                  <TableHead className="pl-4">Sản phẩm</TableHead>
                  <TableHead>Mã</TableHead>
                  <TableHead className="text-right">Giá</TableHead>
                  <TableHead className="w-12" />
                </TableRow>
              </TableHeader>
              <TableBody>
                {data.items.map((p) => {
                  const active = p.variants.filter((v) => v.status === "active");
                  const source = sourceLabel(p.managed_by);
                  return (
                    <TableRow key={p.id} className={p.status === "hidden" ? "text-muted-foreground" : undefined}>
                      <TableCell className="max-w-96 pl-4 whitespace-normal">
                        <p className="flex flex-wrap items-center gap-2 font-medium">
                          {p.name}
                          {p.status === "hidden" && <Badge variant="secondary">Đã ẩn</Badge>}
                          {source && <Badge variant="outline">{source}</Badge>}
                        </p>
                        <p className="text-xs text-muted-foreground">
                          {[p.category, active.length > 1 ? `${active.length} phiên bản` : null, p.unit]
                            .filter(Boolean)
                            .join(" · ")}
                        </p>
                      </TableCell>
                      <TableCell className="text-muted-foreground">
                        {active.length === 1 ? (active[0]?.sku ?? "—") : active.length > 1 ? "Nhiều mã" : "—"}
                      </TableCell>
                      <TableCell className="text-right tabular-nums">{priceRange(p)}</TableCell>
                      <TableCell className="pr-4 text-right">
                        {canEdit && (
                          <RowMenu label={`Thao tác với ${p.name}`}>
                            <DropdownMenuItem onClick={() => setEditing({ mode: "edit", product: p })}>
                              <Pencil /> Sửa
                            </DropdownMenuItem>
                            {!p.managed_by &&
                              (p.status === "active" ? (
                                <DropdownMenuItem
                                  disabled={setStatus.isPending}
                                  onClick={() => setStatus.mutate({ product: p, status: "hidden" })}
                                >
                                  <EyeOff /> Ẩn (ngừng bán)
                                </DropdownMenuItem>
                              ) : (
                                <DropdownMenuItem
                                  disabled={setStatus.isPending}
                                  onClick={() => setStatus.mutate({ product: p, status: "active" })}
                                >
                                  <Eye /> Bán lại
                                </DropdownMenuItem>
                              ))}
                          </RowMenu>
                        )}
                      </TableCell>
                    </TableRow>
                  );
                })}
              </TableBody>
            </Table>
          </div>
          <Pager page={data} onPage={(page) => setFilter((f) => ({ ...f, page }))} />
        </>
      )}

      {editing && (
        <ProductDialog
          chainId={chainId}
          editing={editing}
          categories={data?.categories ?? []}
          onDone={() => {
            toast.success("Đã lưu sản phẩm");
            setEditing(null);
            refresh();
          }}
          onCancel={() => setEditing(null)}
        />
      )}
    </div>
  );
}

type VariantDraft = { key: string; id: string | null; name: string; sku: string; price: string };

function toDraft(p: Product | null): {
  name: string;
  category: string;
  unit: string;
  description: string;
  variants: VariantDraft[];
} {
  if (!p) {
    return {
      name: "",
      category: "",
      unit: "",
      description: "",
      variants: [{ key: newUuid(), id: null, name: "", sku: "", price: "" }],
    };
  }
  const active = p.variants.filter((v) => v.status === "active");
  return {
    name: p.name,
    category: p.category,
    unit: p.unit,
    description: p.description,
    variants: (active.length ? active : [{ id: null, name: "", sku: null, price: 0 }]).map((v) => ({
      key: v.id ?? newUuid(),
      id: v.id,
      name: v.name,
      sku: v.sku ?? "",
      price: String(v.price),
    })),
  };
}

/** "150.000" / "150000đ" → 150000. Sai → null. */
function parsePrice(s: string): number | null {
  const digits = s.replace(/[.,\sđ]/gi, "");
  if (!/^\d{1,12}$/.test(digits)) return null;
  return Number(digits);
}

function ProductDialog(props: {
  chainId: string;
  editing: Editing;
  categories: string[];
  onDone: () => void;
  onCancel: () => void;
}) {
  const product = props.editing.mode === "edit" ? props.editing.product : null;
  const managed = sourceLabel(product?.managed_by);
  const [value, setValue] = useState(() => toDraft(product));
  // Sinh 1 lần mỗi lần mở form: bấm Lưu 2 lần / mạng chập chờn không tạo 2 sản phẩm.
  const [requestId] = useState(newUuid);
  const [error, setError] = useState<string | null>(null);

  const setVariant = (key: string, patch: Partial<VariantDraft>) =>
    setValue((v) => ({ ...v, variants: v.variants.map((x) => (x.key === key ? { ...x, ...patch } : x)) }));

  const save = useMutation({
    mutationFn: async (body: ProductInput) => {
      if (product) {
        return unwrap(
          await api.PUT("/api/chains/{chain_id}/products/{product_id}", {
            params: { path: { chain_id: props.chainId, product_id: product.id } },
            body,
          }),
        );
      }
      return unwrap(
        await api.POST("/api/chains/{chain_id}/products", {
          params: { path: { chain_id: props.chainId } },
          body: { ...body, request_id: requestId },
        }),
      );
    },
    onSuccess: props.onDone,
    onError: (err) => setError(errorMessage(err)),
  });

  const submit = () => {
    setError(null);
    const rest = {
      category: value.category.trim(),
      unit: value.unit.trim(),
      description: value.description.trim(),
      status: product?.status,
    };
    if (product && managed) {
      // Đồng bộ từ nguồn ngoài: tên / trạng thái / phiên bản gửi lại y nguyên, chỉ đổi nhóm / đơn vị / mô tả.
      return save.mutate({ ...rest, name: product.name, variants: product.variants });
    }
    const variants = [];
    for (const v of value.variants) {
      const price = parsePrice(v.price);
      if (price === null) return setError("Giá phải là số đồng, ví dụ 150000.");
      variants.push({ id: v.id, name: v.name.trim(), sku: v.sku.trim() || null, price });
    }
    if (variants.length > 1 && variants.some((v) => !v.name)) {
      return setError("Sản phẩm có nhiều phiên bản: đặt tên cho từng phiên bản (ví dụ Đỏ / M).");
    }
    save.mutate({ ...rest, name: value.name.trim(), variants });
  };

  return (
    <Dialog open onOpenChange={(open) => !open && props.onCancel()}>
      <DialogContent className="max-h-[90svh] overflow-y-auto sm:max-w-2xl">
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
        >
          <DialogHeader>
            <DialogTitle>{product ? "Sửa sản phẩm" : "Thêm sản phẩm"}</DialogTitle>
            <DialogDescription>Giá tính bằng đồng. Mã (SKU) không bắt buộc, nhưng không được trùng.</DialogDescription>
          </DialogHeader>
          {managed && (
            <FormNotice
              message={`Sản phẩm đồng bộ từ ${managed}: tên, giá, mã và trạng thái sửa trên ${managed}. Ở đây chỉ sửa nhóm, đơn vị, mô tả.`}
            />
          )}
          <Field id="product-name" label="Tên sản phẩm">
            <Input
              id="product-name"
              required
              maxLength={200}
              disabled={!!managed}
              value={value.name}
              onChange={(e) => setValue((v) => ({ ...v, name: e.target.value }))}
            />
          </Field>
          <div className="grid gap-4 sm:grid-cols-2">
            <Field id="product-category" label="Nhóm">
              <Input
                id="product-category"
                list="product-categories"
                maxLength={100}
                placeholder="Ví dụ: Hoa bó"
                value={value.category}
                onChange={(e) => setValue((v) => ({ ...v, category: e.target.value }))}
              />
              <datalist id="product-categories">
                {props.categories.map((c) => (
                  <option key={c} value={c} />
                ))}
              </datalist>
            </Field>
            <Field id="product-unit" label="Đơn vị">
              <Input
                id="product-unit"
                maxLength={30}
                placeholder="Ví dụ: bó, cái, hộp"
                value={value.unit}
                onChange={(e) => setValue((v) => ({ ...v, unit: e.target.value }))}
              />
            </Field>
          </div>
          <Field id="product-description" label="Mô tả" hint="AI dùng mô tả để tư vấn khách.">
            <Textarea
              id="product-description"
              rows={3}
              maxLength={5000}
              value={value.description}
              onChange={(e) => setValue((v) => ({ ...v, description: e.target.value }))}
            />
          </Field>

          <div className="grid gap-2">
            <p className="text-sm font-medium">{value.variants.length > 1 ? "Phiên bản" : "Giá và mã"}</p>
            {value.variants.map((v, i) => (
              <div key={v.key} className="grid grid-cols-[1fr_1fr_8rem_auto] items-center gap-2">
                <Input
                  aria-label={`Tên phiên bản ${i + 1}`}
                  placeholder={value.variants.length > 1 ? "Tên (Đỏ / M…)" : "Tên phiên bản (không bắt buộc)"}
                  maxLength={100}
                  disabled={!!managed}
                  value={v.name}
                  onChange={(e) => setVariant(v.key, { name: e.target.value })}
                />
                <Input
                  aria-label={`Mã phiên bản ${i + 1}`}
                  placeholder="Mã (SKU)"
                  maxLength={64}
                  disabled={!!managed}
                  value={v.sku}
                  onChange={(e) => setVariant(v.key, { sku: e.target.value })}
                />
                <Input
                  aria-label={`Giá phiên bản ${i + 1}`}
                  placeholder="Giá"
                  inputMode="numeric"
                  required
                  disabled={!!managed}
                  value={v.price}
                  onChange={(e) => setVariant(v.key, { price: e.target.value })}
                  onBlur={() => {
                    const n = parsePrice(v.price);
                    if (n !== null) setVariant(v.key, { price: formatPrice(n).replace("đ", "") });
                  }}
                />
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  aria-label={`Bỏ phiên bản ${i + 1}`}
                  disabled={!!managed || value.variants.length === 1}
                  onClick={() => setValue((x) => ({ ...x, variants: x.variants.filter((y) => y.key !== v.key) }))}
                >
                  <Trash2 />
                </Button>
              </div>
            ))}
            {!managed && (
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="justify-self-start"
                disabled={value.variants.length >= 100}
                onClick={() =>
                  setValue((x) => ({
                    ...x,
                    variants: [...x.variants, { key: newUuid(), id: null, name: "", sku: "", price: "" }],
                  }))
                }
              >
                <Plus /> Thêm phiên bản
              </Button>
            )}
            {product && !managed && (
              <p className="text-xs text-muted-foreground">
                Bỏ 1 phiên bản = ẩn phiên bản đó (lịch sử đơn và tồn kho vẫn giữ).
              </p>
            )}
          </div>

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
