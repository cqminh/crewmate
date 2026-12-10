import { actionLabel, changesSummary, formatDateTime } from "@/lib/audit";

export type AuditEntry = {
  id: string | number;
  action: string;
  actor: string;
  target?: string | null;
  ip?: string | null;
  created_at: string;
  changes: unknown;
};

/** Dòng thời gian nhật ký (chuỗi / admin): việc gì, ai làm, lúc nào, thay đổi gì. */
export function AuditList({ items }: { items: AuditEntry[] }) {
  return (
    <ol className="relative space-y-0 rounded-lg border">
      {items.map((e) => {
        const changes = changesSummary(e.changes);
        return (
          <li key={e.id} className="flex gap-3 border-b px-4 py-3 text-sm last:border-b-0">
            <span className="mt-1.5 size-2 shrink-0 rounded-full bg-primary/60" />
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-baseline gap-x-2">
                <span className="font-medium">{actionLabel(e.action)}</span>
                {e.target && <span>{e.target}</span>}
                <span className="text-muted-foreground">bởi {e.actor}</span>
                <span className="ml-auto text-xs text-muted-foreground tabular-nums">
                  {formatDateTime(e.created_at)}
                  {e.ip ? ` · ${e.ip}` : ""}
                </span>
              </div>
              {changes && <div className="mt-0.5 break-words text-xs text-muted-foreground">{changes}</div>}
            </div>
          </li>
        );
      })}
    </ol>
  );
}
