import { Badge } from "@/components/ui/badge";
import { Checkbox } from "@/components/ui/checkbox";
import {
  FieldContent,
  FieldDescription,
  FieldLabel,
  FieldLegend,
  FieldSet,
  FieldTitle,
  Field as UiField,
} from "@/components/ui/field";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { Branch, Level, MenuView, Permission } from "@/lib/org";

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
    <FieldSet className="gap-3">
      <FieldLegend variant="label">Chi nhánh</FieldLegend>
      <UiField orientation="horizontal">
        <FieldContent>
          <FieldLabel htmlFor={`${props.idPrefix}-all-branches`}>Mọi chi nhánh</FieldLabel>
          <FieldDescription>Kể cả chi nhánh mở sau này.</FieldDescription>
        </FieldContent>
        <Switch
          id={`${props.idPrefix}-all-branches`}
          checked={value.all_branches}
          onCheckedChange={(on) => onChange({ ...value, all_branches: on })}
        />
      </UiField>
      {!value.all_branches && (
        <div className="grid gap-2 sm:grid-cols-2">
          {props.branches.map((b) => (
            <FieldLabel key={b.id} htmlFor={`${props.idPrefix}-branch-${b.id}`}>
              <UiField orientation="horizontal">
                <Checkbox
                  id={`${props.idPrefix}-branch-${b.id}`}
                  checked={value.branch_ids.includes(b.id)}
                  onCheckedChange={(v) => toggle(b.id, v === true)}
                />
                <FieldContent>
                  <FieldTitle>
                    {b.name}
                    {b.status === "closed" && <Badge variant="secondary">Đã đóng</Badge>}
                  </FieldTitle>
                </FieldContent>
              </UiField>
            </FieldLabel>
          ))}
        </div>
      )}
    </FieldSet>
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
    <FieldSet className="gap-3">
      <FieldLegend variant="label">Quyền theo menu</FieldLegend>
      <div className="divide-y rounded-lg border">
        {assignableMenus(props.menus).map((m) => {
          const current = props.value.find((p) => p.menu === m.key)?.level ?? "none";
          return (
            <div key={m.key} className="flex flex-wrap items-center gap-2 px-3 py-2">
              <Label className="flex-1">{m.label}</Label>
              <ToggleGroup
                aria-label={m.label}
                variant="outline"
                size="sm"
                spacing={0}
                value={[current]}
                onValueChange={(v) => v[0] && set(m.key, v[0] as Level | "none")}
              >
                {(["none", "view", "edit"] as const).map((level) => (
                  <ToggleGroupItem
                    key={level}
                    value={level}
                    className="px-3 aria-pressed:bg-primary aria-pressed:text-primary-foreground"
                  >
                    {LEVEL_LABEL[level]}
                  </ToggleGroupItem>
                ))}
              </ToggleGroup>
            </div>
          );
        })}
      </div>
      <FieldDescription>
        Danh mục app, mời / gỡ thành viên, key, sửa thông tin doanh nghiệp: chỉ chủ doanh nghiệp làm được.
      </FieldDescription>
    </FieldSet>
  );
}
