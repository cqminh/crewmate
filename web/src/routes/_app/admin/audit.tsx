import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { errorMessage } from "@/api/client";
import { BookOpen, ScrollText } from "lucide-react";
import { AuditList } from "@/components/audit-list";
import { FormError } from "@/components/auth-layout";
import { PageHeader } from "@/components/page-header";
import { EmptyState, LoadingRows } from "@/components/states";
import { Pager, SearchInput } from "@/components/list-controls";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { adminAuditQuery } from "@/lib/admin";
import { ADMIN_ACTIONS, actionLabel } from "@/lib/audit";

export const Route = createFileRoute("/_app/admin/audit")({
  component: AdminAudit,
});

function AdminAudit() {
  const [q, setQ] = useState("");
  const [page, setPage] = useState(1);
  const [help, setHelp] = useState(false);
  // Đổi key → ô tìm dựng lại với mã vừa chọn trong popup.
  const [searchKey, setSearchKey] = useState(0);
  const log = useQuery(adminAuditQuery(q, page));
  return (
    <div className="space-y-4">
      <PageHeader title="Nhật ký admin" />
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-1 flex-wrap items-center gap-2">
          <SearchInput
            key={searchKey}
            defaultValue={q}
            placeholder="Lọc theo mã hành động, vd user.lock"
            onSearch={(v) => {
              setQ(v);
              setPage(1);
            }}
          />
          <Button variant="outline" onClick={() => setHelp(true)}>
            <BookOpen /> Mã hành động
          </Button>
        </div>
        {log.data && <Pager page={log.data.page} onPage={setPage} />}
      </div>
      <FormError message={log.isError ? errorMessage(log.error) : null} />
      {log.isPending && <LoadingRows />}
      {log.data?.items.length === 0 && <EmptyState icon={ScrollText} title="Chưa có thao tác nào" />}
      {!!log.data?.items.length && (
        <AuditList
          items={log.data.items.map((e) => ({
            ...e,
            target: e.target_label,
            actor: e.actor_kind === "system" ? "lệnh trên máy chủ" : (e.actor_email ?? "—"),
          }))}
        />
      )}
      <ActionHelp
        open={help}
        onClose={() => setHelp(false)}
        onPick={(code) => {
          setQ(code);
          setPage(1);
          setSearchKey((k) => k + 1);
          setHelp(false);
        }}
      />
    </div>
  );
}

/** Popup giải thích các mã hành động trong nhật ký admin; bấm "Lọc" để lọc theo mã đó. */
function ActionHelp(props: { open: boolean; onClose: () => void; onPick: (code: string) => void }) {
  return (
    <Dialog open={props.open} onOpenChange={(open) => !open && props.onClose()}>
      <DialogContent className="max-h-[85svh] overflow-y-auto sm:max-w-3xl">
        <DialogHeader>
          <DialogTitle>Mã hành động</DialogTitle>
          <DialogDescription>
            Gõ 1 phần của mã để lọc, vd <code>ai.key</code> ra mọi thao tác với API key. Bấm “Lọc” để lọc đúng mã.
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-4">
          {ADMIN_ACTIONS.map((g) => (
            <section key={g.group} className="space-y-2">
              <h3 className="text-sm font-medium">{g.group}</h3>
              <div className="overflow-hidden rounded-lg border">
                <Table>
                  <TableHeader>
                    <TableRow className="bg-muted/50 hover:bg-muted/50">
                      <TableHead className="w-56 pl-4">Mã</TableHead>
                      <TableHead>Ý nghĩa</TableHead>
                      <TableHead />
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {g.items.map((a) => (
                      <TableRow key={a.code}>
                        <TableCell className="pl-4 align-top font-mono text-xs">{a.code}</TableCell>
                        <TableCell className="whitespace-normal">
                          <div className="font-medium">{actionLabel(a.code)}</div>
                          <div className="text-xs text-muted-foreground">{a.hint}</div>
                        </TableCell>
                        <TableCell className="pr-4 text-right align-top">
                          <Button size="sm" variant="ghost" onClick={() => props.onPick(a.code)}>
                            Lọc
                          </Button>
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </div>
            </section>
          ))}
        </div>
      </DialogContent>
    </Dialog>
  );
}
