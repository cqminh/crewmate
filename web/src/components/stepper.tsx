import { Check } from "lucide-react";
import { cn } from "@/lib/utils";

/**
 * Các bước của màn nhiều bước (tạo doanh nghiệp, tạo agent): 1 hàng chia đều, số ở trên, tên bước ở dưới,
 * đường nối giữa các số. `onPick` có → bấm để quay lại bước đã qua.
 */
export function Stepper(props: {
  steps: readonly string[];
  current: number;
  onPick?: (i: number) => void;
  canPick?: (i: number) => boolean;
}) {
  return (
    <ol className="flex w-full items-start">
      {props.steps.map((label, i) => {
        const done = i < props.current;
        const active = i === props.current;
        const clickable = props.onPick && (props.canPick?.(i) ?? done);
        return (
          <li key={label} className="relative flex flex-1 flex-col items-center">
            {i > 0 && (
              <span
                aria-hidden
                className={cn(
                  "absolute top-3 right-[calc(50%+1.25rem)] left-[calc(-50%+1.25rem)] h-px bg-border",
                  (done || active) && "bg-primary",
                )}
              />
            )}
            <button
              type="button"
              disabled={!clickable}
              aria-current={active ? "step" : undefined}
              onClick={() => props.onPick?.(i)}
              className={cn(
                "group flex flex-col items-center gap-2 rounded-md px-1 text-center outline-none focus-visible:ring-3 focus-visible:ring-ring/50",
                clickable && "cursor-pointer",
              )}
            >
              <span
                className={cn(
                  "grid size-6 shrink-0 place-items-center rounded-full border bg-background text-xs transition-colors",
                  done && "border-primary bg-primary text-primary-foreground",
                  active && "border-primary bg-primary text-primary-foreground ring-4 ring-primary/15",
                  !done && !active && "text-muted-foreground",
                )}
              >
                {done ? <Check className="size-3.5" /> : i + 1}
              </span>
              <span
                className={cn(
                  "text-xs leading-tight sm:text-sm",
                  active ? "font-medium text-foreground" : "text-muted-foreground",
                  clickable && "group-hover:text-foreground",
                )}
              >
                {label}
              </span>
            </button>
          </li>
        );
      })}
    </ol>
  );
}
