import { Plus, TriangleAlert, X } from "lucide-react";
import { BranchScope, PermissionMatrix, type AccessValue } from "@/components/access-form";
import { Field } from "@/components/auth-layout";
import { OpeningHoursEditor } from "@/components/branch-form";
import { SimpleSelect } from "@/components/simple-select";
import { Badge } from "@/components/ui/badge";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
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
import { Input } from "@/components/ui/input";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import {
  AUTONOMY_HINT,
  AUTONOMY_LABEL,
  AUTONOMY_ORDER,
  type AgentAccessInput,
  type AgentSettingsInput,
  type AgentTemplate,
  type Autonomy,
  missingTools,
} from "@/lib/agents";
import type { Folder } from "@/lib/knowledge";
import { type Branch, type Member, type MenuView, defaultHours } from "@/lib/org";

const MAX_SAMPLES = 10;
/** Giá trị ô chọn "người phụ trách = chủ chuỗi" (API: `supervisor_id = null`). */
const OWNER = "owner";

/** Tên + nhân cách: xưng hô, giọng văn, câu mẫu. */
export function PersonaFields(props: {
  value: AgentSettingsInput;
  onChange: (v: AgentSettingsInput) => void;
  disabled?: boolean;
}) {
  const { value, onChange, disabled } = props;
  const persona = value.persona;
  const setPersona = (patch: Partial<typeof persona>) => onChange({ ...value, persona: { ...persona, ...patch } });
  const samples = persona.samples ?? [];
  return (
    <div className="grid gap-4">
      <Field id="agent-name" label="Tên agent" hint="Tên hiện trong đội ngũ và với khách (vd Lan).">
        <Input
          id="agent-name"
          required
          maxLength={100}
          disabled={disabled}
          value={value.display_name}
          onChange={(e) => onChange({ ...value, display_name: e.target.value })}
        />
      </Field>
      <div className="grid gap-4 sm:grid-cols-2">
        <Field id="agent-self" label="Agent tự xưng">
          <Input
            id="agent-self"
            maxLength={30}
            placeholder="em"
            disabled={disabled}
            value={persona.self_name ?? ""}
            onChange={(e) => setPersona({ self_name: e.target.value })}
          />
        </Field>
        <Field id="agent-customer" label="Gọi khách là">
          <Input
            id="agent-customer"
            maxLength={30}
            placeholder="anh/chị"
            disabled={disabled}
            value={persona.customer_term ?? ""}
            onChange={(e) => setPersona({ customer_term: e.target.value })}
          />
        </Field>
      </div>
      <Field
        id="agent-voice"
        label="Giọng văn"
        hint="Mô tả ngắn, vd: thân thiện, lễ phép, hay dùng 'dạ', không dùng icon."
      >
        <Textarea
          id="agent-voice"
          rows={2}
          maxLength={500}
          disabled={disabled}
          value={persona.voice ?? ""}
          onChange={(e) => setPersona({ voice: e.target.value })}
        />
      </Field>
      <FieldSet className="gap-2">
        <FieldLegend variant="label">Câu mẫu</FieldLegend>
        <FieldDescription>
          Vài tin nhắn bạn hay gửi khách để agent học cách viết. Giá, tên hàng, lời hứa trong câu mẫu không được dùng
          làm dữ kiện.
        </FieldDescription>
        {samples.map((s, i) => (
          <div key={i} className="flex gap-2">
            <Textarea
              rows={2}
              maxLength={500}
              aria-label={`Câu mẫu ${i + 1}`}
              disabled={disabled}
              value={s}
              onChange={(e) => setPersona({ samples: samples.map((x, j) => (j === i ? e.target.value : x)) })}
            />
            {!disabled && (
              <Button
                type="button"
                variant="ghost"
                size="icon"
                aria-label="Bỏ câu mẫu"
                onClick={() => setPersona({ samples: samples.filter((_, j) => j !== i) })}
              >
                <X />
              </Button>
            )}
          </div>
        ))}
        {!disabled && samples.length < MAX_SAMPLES && (
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="justify-self-start"
            onClick={() => setPersona({ samples: [...samples, ""] })}
          >
            <Plus /> Thêm câu mẫu
          </Button>
        )}
      </FieldSet>
    </div>
  );
}

/** Chọn thư mục tri thức agent được đọc. */
export function KnowledgePicker(props: {
  folders: Folder[];
  value: string[];
  onChange: (v: string[]) => void;
  disabled?: boolean;
}) {
  if (props.folders.length === 0) {
    return <p className="text-sm text-muted-foreground">Doanh nghiệp chưa có thư mục tri thức nào.</p>;
  }
  return (
    <div className="grid gap-2 sm:grid-cols-2">
      {props.folders.map((f) => (
        <FieldLabel key={f.id} htmlFor={`kn-${f.id}`}>
          <UiField orientation="horizontal">
            <Checkbox
              id={`kn-${f.id}`}
              disabled={props.disabled}
              checked={props.value.includes(f.id)}
              onCheckedChange={(v) =>
                props.onChange(v === true ? [...props.value, f.id] : props.value.filter((x) => x !== f.id))
              }
            />
            <FieldContent>
              <FieldTitle>{f.name}</FieldTitle>
              <FieldDescription>{f.doc_count} tài liệu</FieldDescription>
            </FieldContent>
          </UiField>
        </FieldLabel>
      ))}
    </div>
  );
}

function AutonomyPicker(props: {
  value: Autonomy;
  onChange: (v: Autonomy) => void;
  max?: Autonomy;
  disabled?: boolean;
  label: string;
}) {
  const maxIdx = props.max ? AUTONOMY_ORDER.indexOf(props.max) : AUTONOMY_ORDER.length - 1;
  const name = props.label.replace(/\s+/g, "-");
  return (
    <FieldSet>
      <FieldLegend variant="label">{props.label}</FieldLegend>
      <RadioGroup
        value={props.value}
        onValueChange={(v) => props.onChange(v as Autonomy)}
        disabled={props.disabled}
        className="grid gap-2 sm:grid-cols-3"
      >
        {[...AUTONOMY_ORDER].reverse().map((a) => {
          const over = AUTONOMY_ORDER.indexOf(a) > maxIdx;
          return (
            <FieldLabel key={a} htmlFor={`${name}-${a}`}>
              <UiField orientation="horizontal" data-disabled={props.disabled || over || undefined}>
                <FieldContent>
                  <FieldTitle>{AUTONOMY_LABEL[a]}</FieldTitle>
                  <FieldDescription>{over ? "Vượt mức chủ doanh nghiệp cho phép." : AUTONOMY_HINT[a]}</FieldDescription>
                </FieldContent>
                <RadioGroupItem id={`${name}-${a}`} value={a} disabled={props.disabled || over} />
              </UiField>
            </FieldLabel>
          );
        })}
      </RadioGroup>
    </FieldSet>
  );
}

/** Ô số tuỳ chọn: trống = không giới hạn. */
export function LimitInput(props: {
  id: string;
  label: string;
  value: number | null | undefined;
  onChange: (v: number | null) => void;
  max?: number | null;
  disabled?: boolean;
}) {
  return (
    <Field
      id={props.id}
      label={props.label}
      hint={props.max ? `Tối đa ${props.max} (chủ doanh nghiệp đặt).` : "Bỏ trống = không giới hạn."}
    >
      <Input
        id={props.id}
        type="number"
        min={1}
        max={props.max ?? 1_000_000}
        required={Boolean(props.max)}
        disabled={props.disabled}
        value={props.value ?? ""}
        onChange={(e) => props.onChange(e.target.value === "" ? null : Number(e.target.value))}
      />
    </Field>
  );
}

/** Vận hành: tự chủ, hạn mức, giờ hoạt động. `caps` = trần chủ chuỗi đặt (người phụ trách không vượt). */
export function OperationFields(props: {
  value: AgentSettingsInput;
  onChange: (v: AgentSettingsInput) => void;
  caps?: { autonomy: Autonomy; daily: number | null; monthly: number | null };
  disabled?: boolean;
}) {
  const { value, onChange, caps, disabled } = props;
  return (
    <div className="grid gap-4">
      <AutonomyPicker
        label="Tự chủ"
        value={value.autonomy}
        max={caps?.autonomy}
        disabled={disabled}
        onChange={(autonomy) => onChange({ ...value, autonomy })}
      />
      <div className="grid gap-4 sm:grid-cols-2">
        <LimitInput
          id="agent-daily"
          label="Hạn mức lượt trả lời / ngày"
          value={value.daily_limit}
          max={caps?.daily}
          disabled={disabled}
          onChange={(daily_limit) => onChange({ ...value, daily_limit })}
        />
        <LimitInput
          id="agent-monthly"
          label="Hạn mức lượt trả lời / tháng"
          value={value.monthly_limit}
          max={caps?.monthly}
          disabled={disabled}
          onChange={(monthly_limit) => onChange({ ...value, monthly_limit })}
        />
      </div>
      <p className="text-xs text-muted-foreground">
        Hết hạn mức → agent dừng nhận việc tới hôm sau / tháng sau, việc chuyển cho người. Chạy thử không tính.
      </p>
      <div className="grid gap-3">
        <UiField orientation="horizontal">
          <FieldContent>
            <FieldLabel htmlFor="agent-schedule">Chỉ hoạt động theo giờ</FieldLabel>
            <FieldDescription>Giờ Việt Nam. Tắt = hoạt động cả ngày.</FieldDescription>
          </FieldContent>
          <Switch
            id="agent-schedule"
            disabled={disabled}
            checked={value.schedule != null}
            onCheckedChange={(on) => onChange({ ...value, schedule: on ? defaultHours() : null })}
          />
        </UiField>
        {value.schedule && (
          <OpeningHoursEditor value={value.schedule} onChange={(schedule) => onChange({ ...value, schedule })} />
        )}
      </div>
    </div>
  );
}

/** Quyền (chỉ chủ chuỗi): phạm vi chi nhánh, quyền menu, người phụ trách, trần cho người phụ trách. */
export function AccessFields(props: {
  value: AgentAccessInput;
  onChange: (v: AgentAccessInput) => void;
  branches: Branch[];
  menus: MenuView[];
  members: Member[];
  template?: AgentTemplate;
}) {
  const { value, onChange } = props;
  const access: AccessValue = {
    all_branches: value.all_branches,
    branch_ids: value.branch_ids ?? [],
    permissions: value.permissions,
  };
  const missing = props.template ? missingTools(props.template, value.permissions) : [];
  const humans = props.members.filter((m) => m.kind === "human" && m.status === "active");
  return (
    <div className="grid gap-6">
      <BranchScope
        idPrefix="agent"
        branches={props.branches}
        value={access}
        onChange={(v) => onChange({ ...value, ...v })}
      />
      <div className="grid gap-2">
        <PermissionMatrix
          menus={props.menus}
          value={value.permissions}
          onChange={(permissions) => onChange({ ...value, permissions })}
        />
        {missing.length > 0 && (
          <Alert className="border-amber-500/40 text-amber-800 dark:text-amber-300">
            <TriangleAlert />
            <AlertTitle>Thiếu quyền, agent sẽ không dùng được</AlertTitle>
            <AlertDescription>
              {missing
                .map((t) => `${t.label} (cần ${t.level === "edit" ? "sửa" : "xem"} ${t.menu_label ?? t.menu})`)
                .join(", ")}
            </AlertDescription>
          </Alert>
        )}
        <p className="text-xs text-muted-foreground">Agent không làm được gì mà nhân viên cùng quyền không làm được.</p>
      </div>
      <Field
        id="agent-supervisor"
        label="Người phụ trách"
        hint="Người nhận báo cáo, quản lý agent trong mức bạn cho phép."
      >
        <SimpleSelect
          id="agent-supervisor"
          value={value.supervisor_id ?? OWNER}
          onChange={(v) => onChange({ ...value, supervisor_id: v === OWNER ? null : v })}
          options={[
            { value: OWNER, label: "Chủ (bạn)" },
            ...humans
              .filter((m) => !m.is_owner)
              .map((m) => ({ value: m.id, label: m.email ? `${m.display_name} (${m.email})` : m.display_name })),
          ]}
        />
      </Field>
      <FieldSet className="rounded-lg border p-4">
        <FieldLegend variant="label">Mức tối đa người phụ trách được chỉnh</FieldLegend>
        <AutonomyPicker
          label="Tự chủ cao nhất"
          value={value.autonomy_cap}
          onChange={(autonomy_cap) => onChange({ ...value, autonomy_cap })}
        />
        <div className="grid gap-4 sm:grid-cols-2">
          <LimitInput
            id="agent-daily-cap"
            label="Hạn mức / ngày cao nhất"
            value={value.daily_limit_cap}
            onChange={(daily_limit_cap) => onChange({ ...value, daily_limit_cap })}
          />
          <LimitInput
            id="agent-monthly-cap"
            label="Hạn mức / tháng cao nhất"
            value={value.monthly_limit_cap}
            onChange={(monthly_limit_cap) => onChange({ ...value, monthly_limit_cap })}
          />
        </div>
      </FieldSet>
    </div>
  );
}

/** Trạng thái agent: chấm xanh = đang bật, xám = tạm dừng. */
export function AgentStatusBadge({ status }: { status: string }) {
  const on = status === "active";
  return (
    <Badge variant={on ? "secondary" : "outline"} className="gap-1.5">
      <span className={on ? "size-1.5 rounded-full bg-emerald-500" : "size-1.5 rounded-full bg-muted-foreground"} />
      {on ? "Đang bật" : "Tạm dừng"}
    </Badge>
  );
}
