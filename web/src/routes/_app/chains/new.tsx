import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { api, errorMessage, unwrap } from "@/api/client";
import { Field, FormError } from "@/components/auth-layout";
import { BranchFields, type BranchFormValue, toBranchInput } from "@/components/branch-form";
import { ButtonLink } from "@/components/button-link";
import { PageHeader } from "@/components/page-header";
import { LoadingRows } from "@/components/states";
import { Stepper } from "@/components/stepper";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/checkbox";
import { FieldContent, FieldDescription, FieldLabel, FieldTitle, Field as UiField } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import { Spinner } from "@/components/ui/spinner";
import {
  appsQuery,
  chainsQuery,
  defaultHours,
  dependentsOf,
  lastChain,
  nichesQuery,
  summarizeHours,
  withDependencies,
} from "@/lib/org";

export const Route = createFileRoute("/_app/chains/new")({
  component: NewChain,
});

const STEPS = ["Thông tin doanh nghiệp", "Chi nhánh đầu tiên", "Chọn ngách", "Chọn app", "Xác nhận"] as const;

/** Tạo chuỗi theo bước. Chưa bấm "Tạo chuỗi" thì chưa ghi gì vào hệ thống. */
function NewChain() {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const niches = useQuery(nichesQuery);
  const apps = useQuery(appsQuery);
  const chains = useQuery(chainsQuery);
  // 1 mã cho lần tạo này: bấm 2 lần / mạng gửi lại → server vẫn chỉ tạo 1 chuỗi.
  const [requestId] = useState(newUuid);
  const [step, setStep] = useState(0);
  const [name, setName] = useState("");
  const [phone, setPhone] = useState("");
  const [branch, setBranch] = useState<BranchFormValue>({
    name: "",
    address: "",
    phone: "",
    opening_hours: defaultHours(),
  });
  const [nicheKey, setNicheKey] = useState("other");
  const niche = niches.data?.find((n) => n.key === nicheKey);
  // App (ngoài app lõi) sẽ cài. Đổi ngách → về app gợi ý của ngách đó.
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const catalog = apps.data ?? [];
  const coreApps = catalog.filter((a) => a.core);
  const optionalApps = catalog.filter((a) => !a.core);
  const toggleApp = (id: string, on: boolean) => {
    if (on) setSelected(new Set([...selected, ...withDependencies(catalog, [id])]));
    else {
      const drop = new Set([id, ...dependentsOf(catalog, id, selected).map((a) => a.id)]);
      setSelected(new Set([...selected].filter((x) => !drop.has(x))));
    }
  };

  const create = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.POST("/api/chains", {
          body: {
            request_id: requestId,
            name,
            phone: phone.trim() || null,
            niche_key: nicheKey,
            app_ids: [...selected],
            branch: toBranchInput(branch),
          },
        }),
      ),
    onSuccess: async (chain) => {
      lastChain.set(chain.id);
      await queryClient.invalidateQueries({ queryKey: ["chains"] });
      navigate({ to: "/c/$chainId", params: { chainId: chain.id } });
    },
  });

  const next = () => {
    if (step === 0 && !branch.name.trim()) setBranch({ ...branch, name: name.trim() });
    setStep(step + 1);
  };

  return (
    <div className="mx-auto max-w-2xl space-y-6">
      <PageHeader title="Tạo doanh nghiệp" description="Có nhiều chi nhánh thì thêm sau trong Cài đặt." />

      <Stepper steps={STEPS} current={step} onPick={setStep} />

      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (step < STEPS.length - 1) next();
          else create.mutate();
        }}
      >
        <Card>
          {step === 0 && (
            <>
              <CardHeader>
                <CardTitle>Thông tin doanh nghiệp</CardTitle>
                <CardDescription>Tên khách hàng và nhân viên sẽ thấy.</CardDescription>
              </CardHeader>
              <CardContent className="grid gap-4">
                <Field id="chain-name" label="Tên doanh nghiệp">
                  <Input
                    id="chain-name"
                    required
                    autoFocus
                    maxLength={100}
                    placeholder="VD: Hoa Hồng Spa"
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                  />
                </Field>
                <Field id="chain-phone" label="Số điện thoại" hint="Không bắt buộc.">
                  <Input
                    id="chain-phone"
                    type="tel"
                    inputMode="tel"
                    maxLength={20}
                    value={phone}
                    onChange={(e) => setPhone(e.target.value)}
                  />
                </Field>
              </CardContent>
            </>
          )}

          {step === 1 && (
            <>
              <CardHeader>
                <CardTitle>Chi nhánh đầu tiên</CardTitle>
                <CardDescription>Địa chỉ và giờ mở cửa, dùng cho giờ giao hàng / lịch hẹn sau này.</CardDescription>
              </CardHeader>
              <CardContent>
                <BranchFields value={branch} onChange={setBranch} />
              </CardContent>
            </>
          )}

          {step === 2 && (
            <>
              <CardHeader>
                <CardTitle>Chọn ngách</CardTitle>
                <CardDescription>
                  Ngách quyết định app và agent được bật sẵn. Sau này vẫn tự cài thêm app được.
                </CardDescription>
              </CardHeader>
              <CardContent>
                {niches.isPending && <LoadingRows rows={2} />}
                <RadioGroup
                  value={nicheKey}
                  onValueChange={(key) => {
                    const n = niches.data?.find((x) => x.key === key);
                    setNicheKey(key as string);
                    if (n) setSelected(new Set(n.apps));
                  }}
                  className="grid gap-3"
                >
                  {niches.data?.map((n) => (
                    <FieldLabel key={n.key} htmlFor={`niche-${n.key}`}>
                      <UiField orientation="horizontal">
                        <FieldContent>
                          <FieldTitle>{n.name}</FieldTitle>
                          <FieldDescription>{n.summary}</FieldDescription>
                        </FieldContent>
                        <RadioGroupItem id={`niche-${n.key}`} value={n.key} />
                      </UiField>
                    </FieldLabel>
                  ))}
                </RadioGroup>
              </CardContent>
            </>
          )}

          {step === 3 && (
            <>
              <CardHeader>
                <CardTitle>Chọn app</CardTitle>
                <CardDescription>
                  App gợi ý cho ngách {niche?.name ?? ""} đã được chọn sẵn, bỏ được. Cần thêm thì cài sau trong Danh mục
                  app.
                </CardDescription>
              </CardHeader>
              <CardContent className="grid gap-4">
                {apps.isPending && <LoadingRows rows={2} />}
                {optionalApps.length > 0 && (
                  <div className="grid gap-3">
                    {optionalApps.map((a) => {
                      const deps = a.depends_on.map((d) => catalog.find((x) => x.id === d)?.name ?? d).join(", ");
                      return (
                        <FieldLabel key={a.id} htmlFor={`app-${a.id}`}>
                          <UiField orientation="horizontal">
                            <Checkbox
                              id={`app-${a.id}`}
                              checked={selected.has(a.id)}
                              onCheckedChange={(v) => toggleApp(a.id, v === true)}
                            />
                            <FieldContent>
                              <FieldTitle>
                                {a.name}
                                {niche?.apps.includes(a.id) && <Badge variant="secondary">Gợi ý</Badge>}
                              </FieldTitle>
                              <FieldDescription>
                                {a.summary}
                                {deps && ` Cần: ${deps} (tự chọn kèm).`}
                              </FieldDescription>
                            </FieldContent>
                          </UiField>
                        </FieldLabel>
                      );
                    })}
                  </div>
                )}
                <div className="text-sm">
                  <p className="font-medium">Luôn có</p>
                  <p className="text-muted-foreground">{coreApps.map((a) => a.name).join(", ")}</p>
                </div>
              </CardContent>
            </>
          )}

          {step === 4 && (
            <>
              <CardHeader>
                <CardTitle>Xác nhận</CardTitle>
                <CardDescription>Kiểm tra lại trước khi tạo.</CardDescription>
              </CardHeader>
              <CardContent>
                <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">
                  <dt className="text-muted-foreground">Doanh nghiệp</dt>
                  <dd>
                    {name}
                    {phone.trim() && ` · ${phone.trim()}`}
                  </dd>
                  <dt className="text-muted-foreground">Chi nhánh</dt>
                  <dd>
                    {branch.name}
                    {branch.address.trim() && ` · ${branch.address.trim()}`}
                  </dd>
                  <dt className="text-muted-foreground">Giờ mở cửa</dt>
                  <dd>{summarizeHours(branch.opening_hours)}</dd>
                  <dt className="text-muted-foreground">Ngách</dt>
                  <dd>{niche?.name ?? nicheKey}</dd>
                  <dt className="text-muted-foreground">App</dt>
                  <dd>
                    {[...coreApps, ...optionalApps.filter((a) => selected.has(a.id))].map((a) => a.name).join(", ")}
                  </dd>
                </dl>
              </CardContent>
            </>
          )}

          {create.isError && (
            <CardContent>
              <FormError message={errorMessage(create.error)} />
            </CardContent>
          )}
          <CardFooter className="gap-2 border-t">
            {step > 0 ? (
              <Button type="button" variant="ghost" onClick={() => setStep(step - 1)}>
                Quay lại
              </Button>
            ) : (
              (chains.data?.length ?? 0) > 0 && (
                <ButtonLink variant="ghost" to="/" search={{ pick: true }}>
                  Huỷ
                </ButtonLink>
              )
            )}
            <Button type="submit" className="ml-auto" disabled={create.isPending}>
              {create.isPending && <Spinner />}
              {step < STEPS.length - 1 ? "Tiếp" : "Tạo doanh nghiệp"}
            </Button>
          </CardFooter>
        </Card>
      </form>
    </div>
  );
}

/** UUID v4. `crypto.randomUUID` chỉ có trên https / localhost; mở qua IP trong LAN (http) thì tự tạo. */
function newUuid(): string {
  if (typeof crypto.randomUUID === "function") return crypto.randomUUID();
  const b = crypto.getRandomValues(new Uint8Array(16));
  b[6] = (b[6]! & 0x0f) | 0x40;
  b[8] = (b[8]! & 0x3f) | 0x80;
  const h = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}
