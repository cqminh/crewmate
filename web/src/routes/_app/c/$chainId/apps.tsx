import { useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { api, errorMessage, unwrap } from "@/api/client";
import { Blocks, CalendarClock, HeartHandshake, Settings2, ShoppingBag, type LucideIcon } from "lucide-react";
import { toast } from "sonner";
import { FormNotice } from "@/components/auth-layout";
import { PageHeader } from "@/components/page-header";
import { LoadingRows } from "@/components/states";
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
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from "@/components/ui/sheet";
import { Spinner } from "@/components/ui/spinner";
import {
  type AppCategory,
  type AppManifest,
  type AppStatus,
  CATEGORY_LABEL,
  appsQuery,
  chainAppsQuery,
  chainQuery,
  dependentsOf,
  withDependencies,
} from "@/lib/org";

export const Route = createFileRoute("/_app/c/$chainId/apps")({
  component: AppsPage,
});

const CATEGORY_ORDER: AppCategory[] = ["sales", "booking", "customer_care", "operations", "core"];

const CATEGORY_ICON: Record<AppCategory, LucideIcon> = {
  sales: ShoppingBag,
  booking: CalendarClock,
  customer_care: HeartHandshake,
  operations: Settings2,
  core: Blocks,
};

const STATUS_LABEL: Record<AppStatus, string> = {
  enabled: "Đang bật",
  disabled: "Đã tắt",
  not_installed: "Chưa cài",
};

type Pending = { kind: "install"; app: AppManifest; extra: AppManifest[] } | { kind: "disable"; app: AppManifest };

/** Danh mục app kiểu Odoo Apps: cài kéo theo app phụ thuộc, tắt = gỡ nhưng giữ dữ liệu. Chỉ chủ chuỗi. */
function AppsPage() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  if (!chain.me.is_owner) {
    return <FormNotice message="Chỉ chủ doanh nghiệp quản lý app." />;
  }
  return <Catalog chainId={chainId} />;
}

function Catalog({ chainId }: { chainId: string }) {
  const queryClient = useQueryClient();
  const apps = useQuery(appsQuery);
  const states = useQuery(chainAppsQuery(chainId));
  const [pending, setPending] = useState<Pending | null>(null);
  const [detail, setDetail] = useState<AppManifest | null>(null);

  const catalog = apps.data ?? [];
  const status = (id: string): AppStatus => states.data?.find((s) => s.app_id === id)?.status ?? "not_installed";
  const enabledIds = catalog.filter((a) => status(a.id) === "enabled").map((a) => a.id);
  const nameOf = (id: string) => catalog.find((a) => a.id === id)?.name ?? id;

  const change = useMutation({
    mutationFn: async (p: Pending) => {
      const params = { path: { chain_id: chainId, app_id: p.app.id } };
      if (p.kind === "install") unwrap(await api.POST("/api/chains/{chain_id}/apps/{app_id}/install", { params }));
      else unwrap(await api.POST("/api/chains/{chain_id}/apps/{app_id}/disable", { params }));
    },
    onSuccess: async (_, p) => {
      toast.success(p.kind === "install" ? `Đã bật ${p.app.name}` : `Đã tắt ${p.app.name}`);
      setPending(null);
      // Menu trên thanh bên + trạng thái app.
      await queryClient.invalidateQueries({ queryKey: ["chains", chainId] });
    },
    onError: (err) => {
      toast.error(errorMessage(err));
      setPending(null);
    },
  });

  const askInstall = (app: AppManifest) => {
    const extra = [...withDependencies(catalog, [app.id])]
      .filter((id) => id !== app.id && status(id) !== "enabled")
      .map((id) => catalog.find((a) => a.id === id)!)
      .filter(Boolean);
    if (extra.length === 0) change.mutate({ kind: "install", app, extra });
    else setPending({ kind: "install", app, extra });
  };

  const blockers = pending?.kind === "disable" ? dependentsOf(catalog, pending.app.id, enabledIds) : [];

  return (
    <div className="space-y-8">
      <PageHeader
        title="Danh mục app"
        description="Cài app để có thêm menu và công cụ cho agent. Tắt app thì menu ẩn với mọi người, dữ liệu vẫn giữ nguyên."
      />
      {(apps.isPending || states.isPending) && <LoadingRows rows={4} className="grid gap-3 sm:grid-cols-2" />}

      {CATEGORY_ORDER.map((cat) => {
        const group = catalog.filter((a) => a.category === cat);
        if (group.length === 0) return null;
        return (
          <section key={cat} className="space-y-3">
            <h2 className="text-sm font-medium text-muted-foreground">{CATEGORY_LABEL[cat]}</h2>
            <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
              {group.map((a) => {
                const s = status(a.id);
                const Icon = CATEGORY_ICON[a.category];
                return (
                  <Card key={a.id} size="sm">
                    <CardHeader>
                      <div className="mb-1 flex size-9 items-center justify-center rounded-lg bg-muted">
                        <Icon className="size-4.5" />
                      </div>
                      <CardTitle>{a.name}</CardTitle>
                      <CardDescription>{a.summary}</CardDescription>
                      <CardAction>
                        {a.core ? (
                          <Badge variant="secondary">Luôn bật</Badge>
                        ) : (
                          <Badge variant={s === "enabled" ? "default" : "outline"}>{STATUS_LABEL[s]}</Badge>
                        )}
                      </CardAction>
                    </CardHeader>
                    {a.depends_on.length > 0 && (
                      <CardContent>
                        <p className="text-xs text-muted-foreground">Cần: {a.depends_on.map(nameOf).join(", ")}</p>
                      </CardContent>
                    )}
                    <CardFooter className="mt-auto gap-2">
                      {a.description_md && (
                        <Button size="sm" variant="ghost" onClick={() => setDetail(a)}>
                          Chi tiết
                        </Button>
                      )}
                      {!a.core && (
                        <span className="ml-auto">
                          {s === "enabled" ? (
                            <Button
                              size="sm"
                              variant="outline"
                              disabled={change.isPending}
                              onClick={() => setPending({ kind: "disable", app: a })}
                            >
                              {change.isPending && change.variables?.app.id === a.id && <Spinner />}
                              Tắt
                            </Button>
                          ) : (
                            <Button size="sm" disabled={change.isPending} onClick={() => askInstall(a)}>
                              {change.isPending && change.variables?.app.id === a.id && <Spinner />}
                              {s === "disabled" ? "Bật lại" : "Cài"}
                            </Button>
                          )}
                        </span>
                      )}
                    </CardFooter>
                  </Card>
                );
              })}
            </div>
          </section>
        );
      })}

      <AlertDialog open={pending !== null} onOpenChange={(open) => !open && setPending(null)}>
        <AlertDialogContent>
          {pending?.kind === "install" && (
            <AlertDialogHeader>
              <AlertDialogTitle>Cài {pending.app.name}?</AlertDialogTitle>
              <AlertDialogDescription>
                Sẽ cài thêm: {pending.extra.map((a) => a.name).join(", ")} ({pending.app.name} cần các app này).
              </AlertDialogDescription>
            </AlertDialogHeader>
          )}
          {pending?.kind === "disable" &&
            (blockers.length > 0 ? (
              <AlertDialogHeader>
                <AlertDialogTitle>Chưa tắt được {pending.app.name}</AlertDialogTitle>
                <AlertDialogDescription>
                  Phải tắt trước: {blockers.map((a) => a.name).join(", ")} (các app này cần {pending.app.name}).
                </AlertDialogDescription>
              </AlertDialogHeader>
            ) : (
              <AlertDialogHeader>
                <AlertDialogTitle>Tắt {pending.app.name}?</AlertDialogTitle>
                <AlertDialogDescription>
                  Menu của app ẩn với mọi người, agent không dùng được công cụ của app. Dữ liệu và quyền đã giao vẫn giữ
                  nguyên, bật lại lúc nào cũng được.
                </AlertDialogDescription>
              </AlertDialogHeader>
            ))}
          <AlertDialogFooter>
            <AlertDialogCancel>{blockers.length > 0 ? "Đóng" : "Huỷ"}</AlertDialogCancel>
            {blockers.length === 0 && (
              <AlertDialogAction
                variant={pending?.kind === "disable" ? "destructive" : "default"}
                disabled={change.isPending}
                onClick={() => pending && change.mutate(pending)}
              >
                {pending?.kind === "install" ? "Cài" : "Tắt"}
              </AlertDialogAction>
            )}
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <Sheet open={detail !== null} onOpenChange={(open) => !open && setDetail(null)}>
        <SheetContent className="sm:max-w-md">
          <SheetHeader>
            <SheetTitle>{detail?.name}</SheetTitle>
            <SheetDescription>{detail?.summary}</SheetDescription>
          </SheetHeader>
          <div className="space-y-3 px-4 text-sm">
            <p className="whitespace-pre-line">{detail?.description_md}</p>
            {detail && detail.menus.length > 0 && (
              <p className="text-muted-foreground">Menu: {detail.menus.map((m) => m.label).join(", ")}</p>
            )}
          </div>
        </SheetContent>
      </Sheet>
    </div>
  );
}
