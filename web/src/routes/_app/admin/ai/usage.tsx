import { type ReactNode, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { errorMessage } from "@/api/client";
import { Sparkles } from "lucide-react";
import { FormError } from "@/components/auth-layout";
import { SimpleSelect } from "@/components/simple-select";
import { EmptyState, LoadingRows } from "@/components/states";
import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Progress } from "@/components/ui/progress";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { aiUsageQuery } from "@/lib/admin";
import { formatNumber } from "@/lib/audit";

export const Route = createFileRoute("/_app/admin/ai/usage")({
  component: UsagePage,
});

const monthLabel = (m: string) => `Tháng ${m.slice(5)}/${m.slice(0, 4)}`;

function percent(part: number, whole: number) {
  return whole > 0 ? Math.round((part / whole) * 1000) / 10 : 0;
}

function UsagePage() {
  const [month, setMonth] = useState<string | null>(null);
  const usage = useQuery(aiUsageQuery(month));
  const d = usage.data;
  if (usage.isError) return <FormError message={errorMessage(usage.error)} />;
  if (!d) return <LoadingRows rows={4} />;

  const months = Array.from(new Set([d.month, ...d.months.map((m) => m.month)]));
  const tokens = d.totals.tokens_in + d.totals.tokens_out;
  const testTokens = d.test_totals.tokens_in + d.test_totals.tokens_out;
  const allCalls = d.totals.calls + d.test_totals.calls;
  const allTokens = tokens + testTokens;

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-sm text-muted-foreground">Số liệu theo tháng (giờ Việt Nam) của mọi doanh nghiệp.</p>
        <SimpleSelect
          aria-label="Tháng"
          className="w-40"
          value={d.month}
          onChange={setMonth}
          options={months.map((m) => ({ value: m, label: monthLabel(m) }))}
        />
      </div>

      <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        <Stat
          label="Token đã dùng"
          value={formatNumber(allTokens)}
          hint={`Vào ${formatNumber(d.totals.tokens_in + d.test_totals.tokens_in)} · ra ${formatNumber(
            d.totals.tokens_out + d.test_totals.tokens_out,
          )}`}
        />
        <Stat
          label="Lượt gọi AI"
          value={formatNumber(allCalls)}
          hint={
            d.monthly_limit ? (
              <div className="space-y-1.5">
                <span>
                  {percent(allCalls, d.monthly_limit)}% hạn mức {formatNumber(d.monthly_limit)}
                </span>
                <Progress value={Math.min(100, percent(allCalls, d.monthly_limit))} />
              </div>
            ) : (
              "Không giới hạn"
            )
          }
        />
        <Stat
          label="Câu trả lời đã gửi"
          value={formatNumber(d.totals.replies)}
          hint={
            d.totals.replies > 0
              ? `TB ${formatNumber(Math.round(tokens / d.totals.replies))} token / câu`
              : "Chưa có câu trả lời"
          }
        />
        <Stat
          label="Đang dùng AI"
          value={`${formatNumber(d.active_chains)} doanh nghiệp`}
          hint={`${formatNumber(d.active_agents)} agent · lỗi ${percent(d.errors, allCalls)}% (${formatNumber(
            d.errors,
          )} lượt)`}
        />
      </div>
      {testTokens > 0 && (
        <p className="-mt-3 text-xs text-muted-foreground">
          Trong đó Chạy thử: {formatNumber(d.test_totals.calls)} lượt gọi, {formatNumber(testTokens)} token (không tính
          vào hạn mức của agent).
        </p>
      )}

      {allCalls === 0 ? (
        <EmptyState icon={Sparkles} title={`${monthLabel(d.month)} chưa có lượt dùng AI nào`} />
      ) : (
        <>
          <Section title="Doanh nghiệp dùng nhiều nhất" description="10 doanh nghiệp tốn nhiều token nhất trong tháng.">
            <Table>
              <TableHeader>
                <TableRow className="bg-muted/50 hover:bg-muted/50">
                  <TableHead className="pl-4">Doanh nghiệp</TableHead>
                  <TableHead className="text-right">Agent</TableHead>
                  <TableHead className="text-right">Câu trả lời</TableHead>
                  <TableHead className="text-right">Lượt gọi</TableHead>
                  <TableHead className="text-right">Token</TableHead>
                  <TableHead className="w-40 pr-4">Tỉ lệ token</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {d.top_chains.map((c) => {
                  const t = c.totals.tokens_in + c.totals.tokens_out;
                  const share = percent(t, allTokens);
                  return (
                    <TableRow key={c.chain_id}>
                      <TableCell className="pl-4">
                        <div className="font-medium">{c.chain_name}</div>
                        <div className="text-xs text-muted-foreground">{c.owner_email}</div>
                      </TableCell>
                      <TableCell className="text-right tabular-nums">{formatNumber(c.agents)}</TableCell>
                      <TableCell className="text-right tabular-nums">{formatNumber(c.totals.replies)}</TableCell>
                      <TableCell className="text-right tabular-nums">{formatNumber(c.totals.calls)}</TableCell>
                      <TableCell className="text-right tabular-nums">{formatNumber(t)}</TableCell>
                      <TableCell className="pr-4">
                        <div className="flex items-center gap-2">
                          <Progress value={share} className="flex-1" />
                          <span className="w-12 text-right text-xs tabular-nums text-muted-foreground">{share}%</span>
                        </div>
                      </TableCell>
                    </TableRow>
                  );
                })}
              </TableBody>
            </Table>
          </Section>

          <Section title="Theo nhà cung cấp / key" description="Mỗi lần gọi (kể cả lỗi, thử lại) tính 1 lượt.">
            <Table>
              <TableHeader>
                <TableRow className="bg-muted/50 hover:bg-muted/50">
                  <TableHead className="pl-4">Nhà cung cấp</TableHead>
                  <TableHead>Key</TableHead>
                  <TableHead className="text-right">Lượt gọi</TableHead>
                  <TableHead className="text-right">Lỗi</TableHead>
                  <TableHead className="pr-4 text-right">Token</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {d.by_key.map((k) => (
                  <TableRow key={`${k.provider_id}:${k.key_id ?? "-"}`}>
                    <TableCell className="pl-4 font-medium">{k.provider_label}</TableCell>
                    <TableCell>
                      {k.key_label ?? <span className="text-muted-foreground">Không key</span>}
                      {k.deleted && (
                        <Badge variant="outline" className="ml-2">
                          Đã xoá
                        </Badge>
                      )}
                    </TableCell>
                    <TableCell className="text-right tabular-nums">{formatNumber(k.calls)}</TableCell>
                    <TableCell className={`text-right tabular-nums ${k.errors > 0 ? "text-destructive" : ""}`}>
                      {formatNumber(k.errors)}
                    </TableCell>
                    <TableCell className="pr-4 text-right tabular-nums">
                      {formatNumber(k.tokens_in + k.tokens_out)}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </Section>
        </>
      )}

      {d.months.length > 0 && (
        <Section title="12 tháng gần nhất" description="Gồm cả Chạy thử.">
          <Table>
            <TableHeader>
              <TableRow className="bg-muted/50 hover:bg-muted/50">
                <TableHead className="pl-4">Tháng</TableHead>
                <TableHead className="text-right">Câu trả lời</TableHead>
                <TableHead className="text-right">Lượt gọi</TableHead>
                <TableHead className="pr-4 text-right">Token</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {d.months.map((m) => (
                <TableRow
                  key={m.month}
                  className={m.month === d.month ? "bg-muted/30" : "cursor-pointer"}
                  onClick={() => setMonth(m.month)}
                >
                  <TableCell className="pl-4">{monthLabel(m.month)}</TableCell>
                  <TableCell className="text-right tabular-nums">{formatNumber(m.totals.replies)}</TableCell>
                  <TableCell className="text-right tabular-nums">{formatNumber(m.totals.calls)}</TableCell>
                  <TableCell className="pr-4 text-right tabular-nums">
                    {formatNumber(m.totals.tokens_in + m.totals.tokens_out)}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Section>
      )}
    </div>
  );
}

function Stat({ label, value, hint }: { label: string; value: string; hint?: ReactNode }) {
  return (
    <Card size="sm">
      <CardHeader>
        <CardDescription>{label}</CardDescription>
        <CardTitle className="text-2xl tabular-nums">{value}</CardTitle>
      </CardHeader>
      {hint && <CardContent className="text-xs text-muted-foreground">{hint}</CardContent>}
    </Card>
  );
}

function Section({ title, description, children }: { title: string; description?: string; children: ReactNode }) {
  return (
    <section className="space-y-2">
      <div>
        <h2 className="font-medium">{title}</h2>
        {description && <p className="text-sm text-muted-foreground">{description}</p>}
      </div>
      <div className="overflow-hidden rounded-lg border">{children}</div>
    </section>
  );
}
