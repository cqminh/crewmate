import { Check } from "lucide-react";
import { cn } from "@/lib/utils";

/** Các bước của màn nhiều bước (tạo chuỗi, tạo agent). `onPick` có → bấm để quay lại bước đã qua. */
export function Stepper(props: {
  steps: readonly string[];
  current: number;
  onPick?: (i: number) => void;
  canPick?: (i: number) => boolean;
}) {
  return (
    <ol className="flex flex-wrap items-center gap-x-2 gap-y-2 text-sm">
      {props.steps.map((label, i) => {
        const done = i < props.current;
        const active = i === props.current;
        const clickable = props.onPick && (props.canPick?.(i) ?? done);
        return (
          <li key={label} className="flex items-center gap-2">
            {i > 0 && <span className={cn("h-px w-4 bg-border sm:w-6", done || active ? "bg-primary/60" : "")} />}
            <button
              type="button"
              disabled={!clickable}
              aria-current={active ? "step" : undefined}
              onClick={() => props.onPick?.(i)}
              className={cn(
                "flex items-center gap-2 rounded-md py-1 pr-1 outline-none focus-visible:ring-3 focus-visible:ring-ring/50",
                active ? "font-medium text-foreground" : "text-muted-foreground",
                clickable && "hover:text-foreground",
              )}
            >
              <span
                className={cn(
                  "grid size-6 shrink-0 place-items-center rounded-full border text-xs",
                  done && "border-primary bg-primary text-primary-foreground",
                  active && "border-primary text-primary ring-3 ring-primary/15",
                )}
              >
                {done ? <Check className="size-3.5" /> : i + 1}
              </span>
              {label}
            </button>
          </li>
        );
      })}
    </ol>
  );
}
