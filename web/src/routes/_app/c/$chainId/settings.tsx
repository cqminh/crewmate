import { useState } from "react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { ScrollText, Sparkles } from "lucide-react";
import { toast } from "sonner";
import { api, errorMessage, unwrap } from "@/api/client";
import { Field, FormError, FormNotice } from "@/components/auth-layout";
import { PageHeader } from "@/components/page-header";
import { SimpleSelect } from "@/components/simple-select";
import { EmptyState, LoadingRows } from "@/components/states";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { AuditList } from "@/components/audit-list";
import { formatNumber } from "@/lib/audit";
import { chainQuery } from "@/lib/org";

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
      <PageHeader title="Cài đặt" />
      <Tabs defaultValue="general">
        <TabsList variant="line">
          <TabsTrigger value="general">Chung</TabsTrigger>
          {owner && <TabsTrigger value="usage">Mức dùng AI</TabsTrigger>}
          {owner && <TabsTrigger value="audit">Nhật ký</TabsTrigger>}
        </TabsList>
        <TabsContent value="general" className="space-y-6 pt-4">
          <ChainInfo chainId={chainId} />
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
