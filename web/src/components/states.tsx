import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Skeleton } from "@/components/ui/skeleton";

/** Danh sách trống: biểu tượng + câu giải thích + (tuỳ chọn) nút làm việc đầu tiên. */
export function EmptyState(props: {
  icon?: LucideIcon;
  title: string;
  description?: ReactNode;
  action?: ReactNode;
  className?: string;
}) {
  const Icon = props.icon;
  return (
    <Empty className={props.className ?? "border border-dashed"}>
      <EmptyHeader>
        {Icon && (
          <EmptyMedia variant="icon">
            <Icon />
          </EmptyMedia>
        )}
        <EmptyTitle>{props.title}</EmptyTitle>
        {props.description && <EmptyDescription>{props.description}</EmptyDescription>}
      </EmptyHeader>
      {props.action && <EmptyContent>{props.action}</EmptyContent>}
    </Empty>
  );
}

/** Đang tải 1 danh sách: vài dòng xám thay cho chữ "Đang tải…". */
export function LoadingRows(props: { rows?: number; className?: string }) {
  return (
    <div className={props.className ?? "grid gap-2"} aria-busy="true" aria-label="Đang tải">
      {Array.from({ length: props.rows ?? 3 }, (_, i) => (
        <Skeleton key={i} className="h-12 w-full" />
      ))}
    </div>
  );
}
