import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { cn } from "@/lib/utils";

export type SelectOption<V extends string = string> = { value: V; label: string; disabled?: boolean };

/** Ô chọn 1 giá trị từ danh sách cố định (bọc Select của shadcn, hiện đúng nhãn thay vì giá trị thô). */
export function SimpleSelect<V extends string>(props: {
  id?: string;
  value: V | "";
  onChange: (value: V) => void;
  options: SelectOption<V>[];
  placeholder?: string;
  disabled?: boolean;
  className?: string;
  "aria-label"?: string;
  size?: "sm" | "default";
}) {
  return (
    <Select
      items={props.options}
      value={props.value === "" ? null : props.value}
      onValueChange={(v) => v !== null && props.onChange(v as V)}
      disabled={props.disabled}
    >
      <SelectTrigger
        id={props.id}
        size={props.size}
        aria-label={props["aria-label"]}
        className={cn("w-full", props.className)}
      >
        <SelectValue placeholder={props.placeholder ?? "Chọn…"} />
      </SelectTrigger>
      <SelectContent>
        {props.options.map((o) => (
          <SelectItem key={o.value} value={o.value} disabled={o.disabled}>
            {o.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}
