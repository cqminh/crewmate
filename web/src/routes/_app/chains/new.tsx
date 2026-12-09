import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, createFileRoute, useNavigate } from "@tanstack/react-router";
import { Check } from "lucide-react";
import { api, errorMessage, unwrap } from "@/api/client";
import { Field, FormError } from "@/components/auth-layout";
import { BranchFields, type BranchFormValue, toBranchInput } from "@/components/branch-form";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { cn } from "cn";
import { chainsQuery, defaultHours, lastChain, nichesQuery, summarizeHours } from "@/lib/org";

export const Route = createFileRoute("/_app/chains/new")({
  component: NewChain,
});

const STEPS = ["Thông tin chuỗi", "Chi nhánh đầu tiên", "Chọn ngách", "Xác nhận"] as const;

/** Tạo chuỗi theo bước. Chưa bấm "Tạo chuỗi" thì chưa ghi gì vào hệ thống. */
function NewChain() {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const niches = useQuery(nichesQuery);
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

  const create = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.POST("/api/chains", {
          body: {
            request_id: requestId,
            name,
            phone: phone.trim() || null,
            niche_key: nicheKey,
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
      <div>
        <h1 className="text-2xl font-semibold tracking-tight">Tạo chuỗi cửa hàng</h1>
        <p className="text-sm text-muted-foreground">
          1 tiệm = 1 chuỗi có 1 chi nhánh. Có nhiều chi nhánh thì thêm sau trong Cài đặt.
        </p>
      </div>

      <ol className="flex flex-wrap gap-x-4 gap-y-1 text-sm">
        {STEPS.map((label, i) => (
          <li
            key={label}
            className={cn(
              "flex items-center gap-1.5",
              i === step ? "font-medium text-foreground" : "text-muted-foreground",
            )}
          >
            <span
              className={cn(
                "grid size-5 place-items-center rounded-full border text-xs",
                i < step && "border-primary bg-primary text-primary-foreground",
                i === step && "border-foreground",
              )}
            >
              {i < step ? <Check className="size-3" /> : i + 1}
            </span>
            {label}
          </li>
        ))}
      </ol>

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
                <CardTitle>Thông tin chuỗi</CardTitle>
                <CardDescription>Tên khách hàng và nhân viên sẽ thấy.</CardDescription>
              </CardHeader>
              <CardContent className="grid gap-4">
                <Field id="chain-name" label="Tên chuỗi / tiệm">
                  <Input
                    id="chain-name"
                    required
                    autoFocus
                    maxLength={100}
                    placeholder="VD: Tiệm Hoa Hồng"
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
              <CardContent className="grid gap-3">
                {niches.isPending && <p className="text-sm text-muted-foreground">Đang tải…</p>}
                {niches.data?.map((n) => (
                  <button
                    key={n.key}
                    type="button"
                    onClick={() => setNicheKey(n.key)}
                    className={cn(
                      "rounded-lg border p-4 text-left transition-colors hover:bg-muted/50",
                      n.key === nicheKey && "border-primary ring-1 ring-primary",
                    )}
                  >
                    <p className="font-medium">{n.name}</p>
                    <p className="text-sm text-muted-foreground">{n.summary}</p>
                  </button>
                ))}
              </CardContent>
            </>
          )}

          {step === 3 && (
            <>
              <CardHeader>
                <CardTitle>Xác nhận</CardTitle>
                <CardDescription>Kiểm tra lại trước khi tạo.</CardDescription>
              </CardHeader>
              <CardContent>
                <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">
                  <dt className="text-muted-foreground">Chuỗi</dt>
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
                  <dt className="text-muted-foreground">Có sẵn</dt>
                  <dd>Đội ngũ, Agent, Tri thức, Cài đặt</dd>
                </dl>
              </CardContent>
            </>
          )}

          <CardContent className="space-y-3">
            <FormError message={create.isError ? errorMessage(create.error) : null} />
            <div className="flex items-center gap-2">
              {step > 0 ? (
                <Button type="button" variant="ghost" onClick={() => setStep(step - 1)}>
                  Quay lại
                </Button>
              ) : (
                (chains.data?.length ?? 0) > 0 && (
                  <Button asChild variant="ghost">
                    <Link to="/" search={{ pick: true }}>
                      Huỷ
                    </Link>
                  </Button>
                )
              )}
              <Button type="submit" className="ml-auto" disabled={create.isPending}>
                {step < STEPS.length - 1 ? "Tiếp" : create.isPending ? "Đang tạo…" : "Tạo chuỗi"}
              </Button>
            </div>
          </CardContent>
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
