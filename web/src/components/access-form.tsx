import { Badge } from "@/components/ui/badge";
import { Checkbox } from "@/components/ui/checkbox";
import { Label } from "@/components/ui/label";
import type { Branch, Level, MenuView, Permission } from "@/lib/org";
import { cn } from "cn";

/** Phạm vi chi nhánh + quyền menu của 1 thành viên / lời mời / vai mẫu. */
export type AccessValue = {
  all_branches: boolean;
  branch_ids: string[];
  permissions: Permission[];
};

export const LEVEL_LABEL: Record<Level | "none", string> = { none: "Không thấy", view: "Xem", edit: "Sửa" };

/** Menu giao được cho thành viên (bỏ menu chỉ chủ chuỗi). */
export function assignableMenus(menus: MenuView[]): MenuView[] {
  return menus.filter((m) => !m.owner_only);
}

/** "Đội ngũ: Xem · Cài đặt: Sửa" */
export function summarizePermissions(permissions: Permission[], menus: MenuView[]): string {
  if (permissions.length === 0) return "Chưa có quyền menu nào";
  return permissions
    .map((p) => `${menus.find((m) => m.key === p.menu)?.label ?? p.menu}: ${LEVEL_LABEL[p.level]}`)
    .join(" · ");
}

export function summarizeBranches(value: { all_branches: boolean; branch_ids: string[] }, branches: Branch[]): string {
  if (value.all_branches) return "Mọi chi nhánh";
  const names = value.branch_ids.map((id) => branches.find((b) => b.id === id)?.name).filter(Boolean);
  return names.length > 0 ? names.join(", ") : "Chưa chọn chi nhánh";
}

export function BranchScope(props: {
  value: AccessValue;
  onChange: (v: AccessValue) => void;
  branches: Branch[];
  idPrefix: string;
}) {
  const { value, onChange } = props;
  const toggle = (id: string, on: boolean) =>
    onChange({
      ...value,
      branch_ids: on ? [...value.branch_ids, id] : value.branch_ids.filter((b) => b !== id),
    });
  return (
    <fieldset className="grid gap-2">
      <legend className="mb-2 text-sm font-medium">Chi nhánh</legend>
      <label className="flex items-center gap-2 text-sm">
        <Checkbox
          checked={value.all_branches}
          onCheckedChange={(v) => onChange({ ...value, all_branches: v === true })}
        />
        Mọi chi nhánh (kể cả chi nhánh mở sau này)
      </label>
      {!value.all_branches && (
        <div className="grid gap-2 rounded-md border p-3">
          {props.branches.map((b) => (
            <label key={b.id} className="flex items-center gap-2 text-sm">
              <Checkbox
                id={`${props.idPrefix}-branch-${b.id}`}
                checked={value.branch_ids.includes(b.id)}
                onCheckedChange={(v) => toggle(b.id, v === true)}
              />
              {b.name}
              {b.status === "closed" && <Badge variant="secondary">Đã đóng</Badge>}
            </label>
          ))}
        </div>
      )}
    </fieldset>
  );
}

export function PermissionMatrix(props: {
  value: Permission[];
  onChange: (v: Permission[]) => void;
  menus: MenuView[];
}) {
  const set = (menu: string, level: Level | "none") => {
    const rest = props.value.filter((p) => p.menu !== menu);
    props.onChange(level === "none" ? rest : [...rest, { menu, level }]);
  };
  return (
    <fieldset className="grid gap-2">
      <legend className="mb-2 text-sm font-medium">Quyền theo menu</legend>
      <div className="divide-y rounded-md border">
        {assignableMenus(props.menus).map((m) => {
          const current = props.value.find((p) => p.menu === m.key)?.level ?? "none";
          return (
            <div key={m.key} className="flex flex-wrap items-center gap-2 px-3 py-2">
              <Label className="flex-1">{m.label}</Label>
              <div role="radiogroup" aria-label={m.label} className="inline-flex rounded-md border p-0.5">
                {(["none", "view", "edit"] as const).map((level) => (
                  <button
                    key={level}
                    type="button"
                    role="radio"
                    aria-checked={current === level}
                    onClick={() => set(m.key, level)}
                    className={cn(
                      "rounded px-2.5 py-1 text-xs transition-colors",
                      current === level
                        ? "bg-primary text-primary-foreground"
                        : "text-muted-foreground hover:bg-muted hover:text-foreground",
                    )}
                  >
                    {LEVEL_LABEL[level]}
                  </button>
                ))}
              </div>
            </div>
          );
        })}
      </div>
      <p className="text-xs text-muted-foreground">
        Danh mục app, mời / gỡ thành viên, key, sửa thông tin chuỗi: chỉ chủ chuỗi làm được.
      </p>
    </fieldset>
  );
}
