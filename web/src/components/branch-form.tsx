import { Field } from "@/components/auth-layout";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { type DayHours, WEEKDAYS } from "@/lib/org";

export type BranchFormValue = {
  name: string;
  address: string;
  phone: string;
  opening_hours: DayHours[];
};

/** Thông tin 1 chi nhánh: tên, địa chỉ, điện thoại, giờ mở cửa. */
export function BranchFields(props: {
  value: BranchFormValue;
  onChange: (v: BranchFormValue) => void;
  idPrefix?: string;
}) {
  const id = (k: string) => `${props.idPrefix ?? "branch"}-${k}`;
  const set = (patch: Partial<BranchFormValue>) => props.onChange({ ...props.value, ...patch });
  return (
    <div className="grid gap-4">
      <Field id={id("name")} label="Tên chi nhánh">
        <Input
          id={id("name")}
          required
          maxLength={100}
          value={props.value.name}
          onChange={(e) => set({ name: e.target.value })}
        />
      </Field>
      <Field id={id("address")} label="Địa chỉ">
        <Input
          id={id("address")}
          maxLength={300}
          placeholder="Số nhà, đường, phường, quận"
          value={props.value.address}
          onChange={(e) => set({ address: e.target.value })}
        />
      </Field>
      <Field id={id("phone")} label="Số điện thoại chi nhánh" hint="Không bắt buộc.">
        <Input
          id={id("phone")}
          type="tel"
          inputMode="tel"
          maxLength={20}
          value={props.value.phone}
          onChange={(e) => set({ phone: e.target.value })}
        />
      </Field>
      <div className="grid gap-2">
        <p className="text-sm font-medium">Giờ mở cửa</p>
        <OpeningHoursEditor value={props.value.opening_hours} onChange={(opening_hours) => set({ opening_hours })} />
      </div>
    </div>
  );
}

export function OpeningHoursEditor(props: { value: DayHours[]; onChange: (v: DayHours[]) => void }) {
  const update = (i: number, patch: Partial<DayHours>) =>
    props.onChange(props.value.map((d, j) => (j === i ? { ...d, ...patch } : d)));
  return (
    <div className="grid gap-2">
      {props.value.map((d, i) => (
        <div key={WEEKDAYS[i]} className="flex flex-wrap items-center gap-x-3 gap-y-1">
          <span className="w-20 text-sm">{WEEKDAYS[i]}</span>
          <Input
            type="time"
            aria-label={`Giờ mở ${WEEKDAYS[i]}`}
            className="w-32"
            disabled={d.closed}
            required={!d.closed}
            value={d.open}
            onChange={(e) => update(i, { open: e.target.value })}
          />
          <span className="text-muted-foreground">–</span>
          <Input
            type="time"
            aria-label={`Giờ đóng ${WEEKDAYS[i]}`}
            className="w-32"
            disabled={d.closed}
            required={!d.closed}
            value={d.close}
            onChange={(e) => update(i, { close: e.target.value })}
          />
          <label className="flex items-center gap-2 text-sm text-muted-foreground">
            <Checkbox checked={d.closed} onCheckedChange={(v) => update(i, { closed: v === true })} />
            Nghỉ
          </label>
        </div>
      ))}
      <Button
        type="button"
        variant="link"
        size="sm"
        className="justify-self-start px-0"
        onClick={() => {
          const first = props.value[0];
          if (first) props.onChange(props.value.map(() => ({ ...first })));
        }}
      >
        Dùng giờ {WEEKDAYS[0]} cho mọi ngày
      </Button>
    </div>
  );
}

/** Dữ liệu form → thân request API (số điện thoại trống = không có). */
export function toBranchInput(v: BranchFormValue) {
  return {
    name: v.name,
    address: v.address,
    phone: v.phone.trim() || null,
    opening_hours: v.opening_hours,
  };
}
