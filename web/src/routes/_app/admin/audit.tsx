import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { errorMessage } from "@/api/client";
import { FormError } from "@/components/auth-layout";
import { Pager, SearchInput } from "@/components/list-controls";
import { adminAuditQuery } from "@/lib/admin";
import { actionLabel, changesSummary, formatDateTime } from "@/lib/audit";

export const Route = createFileRoute("/_app/admin/audit")({
  component: AdminAudit,
});

function AdminAudit() {
  const [q, setQ] = useState("");
  const [page, setPage] = useState(1);
  const log = useQuery(adminAuditQuery(q, page));
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <SearchInput
          placeholder="Lọc theo mã hành động, vd user.lock"
          onSearch={(v) => {
            setQ(v);
            setPage(1);
          }}
        />
        {log.data && <Pager page={log.data.page} onPage={setPage} />}
      </div>
      <FormError message={log.isError ? errorMessage(log.error) : null} />
      <ul className="divide-y rounded-md border text-sm">
        {log.data?.items.map((e) => (
          <li key={e.id} className="px-3 py-2">
            <div className="flex flex-wrap items-baseline gap-x-2">
              <span className="font-medium">{actionLabel(e.action)}</span>
              {e.target_label && <span>{e.target_label}</span>}
              <span className="text-muted-foreground">
                bởi {e.actor_kind === "system" ? "lệnh trên máy chủ" : (e.actor_email ?? "—")}
              </span>
              <span className="ml-auto text-xs text-muted-foreground">
                {formatDateTime(e.created_at)}
                {e.ip ? ` · ${e.ip}` : ""}
              </span>
            </div>
            {changesSummary(e.changes) && (
              <div className="mt-0.5 break-words text-xs text-muted-foreground">{changesSummary(e.changes)}</div>
            )}
          </li>
        ))}
        {log.data?.items.length === 0 && <li className="p-4 text-muted-foreground">Chưa có thao tác nào.</li>}
      </ul>
    </div>
  );
}
