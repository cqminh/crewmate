import { Plus, X } from "lucide-react";
import { BranchScope, PermissionMatrix, type AccessValue } from "@/components/access-form";
import { Field } from "@/components/auth-layout";
import { OpeningHoursEditor } from "@/components/branch-form";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import {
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
import { cn } from "cn";

const MAX_SAMPLES = 10;

export const selectClass =
  "h-9 w-full rounded-md border border-input bg-transparent px-3 text-sm shadow-xs outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:opacity-50";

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
      <Field id="agent-voice" label="Giọng văn" hint="Mô tả ngắn, vd: thân thiện, lễ phép, hay dùng 'dạ', không dùng icon.">
        <Textarea
          id="agent-voice"
          rows={2}
          maxLength={500}
          disabled={disabled}
          value={persona.voice ?? ""}
          onChange={(e) => setPersona({ voice: e.target.value })}
        />
      </Field>
      <div className="grid gap-2">
        <p className="text-sm font-medium">Câu mẫu</p>
        <p className="text-xs text-muted-foreground">
          Vài tin nhắn bạn hay gửi khách để agent học cách viết. Giá, tên hàng, lời hứa trong câu mẫu không được dùng
          làm dữ kiện.
        </p>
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
      </div>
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
    return <p className="text-sm text-muted-foreground">Chuỗi chưa có thư mục tri thức nào.</p>;
  }
  return (
    <div className="grid gap-2 rounded-md border p-3">
      {props.folders.map((f) => (
        <label key={f.id} className="flex items-center gap-2 text-sm">
          <Checkbox
            disabled={props.disabled}
            checked={props.value.includes(f.id)}
            onCheckedChange={(v) =>
              props.onChange(v === true ? [...props.value, f.id] : props.value.filter((x) => x !== f.id))
            }
          />
          {f.name}
          <span className="text-xs text-muted-foreground">({f.doc_count} tài liệu)</span>
        </label>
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
  return (
    <fieldset className="grid gap-2">
      <legend className="mb-1 text-sm font-medium">{props.label}</legend>
      {[...AUTONOMY_ORDER].reverse().map((a) => {
        const over = AUTONOMY_ORDER.indexOf(a) > maxIdx;
        return (
          <label key={a} className={cn("flex items-center gap-2 text-sm", over && "opacity-50")}>
            <input
              type="radio"
              name={props.label}
              disabled={props.disabled || over}
              checked={props.value === a}
              onChange={() => props.onChange(a)}
            />
            {AUTONOMY_LABEL[a]}
            {over && <span className="text-xs text-muted-foreground">(vượt mức chủ chuỗi cho phép)</span>}
          </label>
        );
      })}
    </fieldset>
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
      hint={props.max ? `Tối đa ${props.max} (chủ chuỗi đặt).` : "Bỏ trống = không giới hạn."}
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
      <div className="grid gap-2">
        <label className="flex items-center gap-2 text-sm font-medium">
          <Checkbox
            disabled={disabled}
            checked={value.schedule != null}
            onCheckedChange={(v) => onChange({ ...value, schedule: v === true ? defaultHours() : null })}
          />
          Chỉ hoạt động theo giờ (giờ Việt Nam)
        </label>
        {value.schedule ? (
          <OpeningHoursEditor value={value.schedule} onChange={(schedule) => onChange({ ...value, schedule })} />
        ) : (
          <p className="text-xs text-muted-foreground">Không chọn = hoạt động cả ngày.</p>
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
          <p className="rounded-md bg-amber-500/10 px-3 py-2 text-sm text-amber-700 dark:text-amber-400">
            Thiếu quyền, agent sẽ không dùng được:{" "}
            {missing
              .map((t) => `${t.label} (cần ${t.level === "edit" ? "sửa" : "xem"} ${t.menu_label ?? t.menu})`)
              .join(", ")}
            .
          </p>
        )}
        <p className="text-xs text-muted-foreground">
          Agent không làm được gì mà nhân viên cùng quyền không làm được.
        </p>
      </div>
      <Field id="agent-supervisor" label="Người phụ trách" hint="Người nhận báo cáo, quản lý agent trong mức bạn cho phép.">
        <select
          id="agent-supervisor"
          className={selectClass}
          value={value.supervisor_id ?? ""}
          onChange={(e) => onChange({ ...value, supervisor_id: e.target.value || null })}
        >
          <option value="">Chủ chuỗi (bạn)</option>
          {humans
            .filter((m) => !m.is_owner)
            .map((m) => (
              <option key={m.id} value={m.id}>
                {m.display_name}
                {m.email ? ` (${m.email})` : ""}
              </option>
            ))}
        </select>
      </Field>
      <fieldset className="grid gap-4 rounded-md border p-3">
        <legend className="px-1 text-sm font-medium">Mức tối đa người phụ trách được chỉnh</legend>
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
      </fieldset>
    </div>
  );
}
