import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, createFileRoute, useNavigate } from "@tanstack/react-router";
import { api, errorMessage, unwrap } from "@/api/client";
import { AuthLayout, Field, FormError } from "@/components/auth-layout";
import { CodeInput } from "@/components/code-input";
import { ResendCode } from "@/components/resend-code";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { emailSearch, meQuery } from "@/lib/auth";

export const Route = createFileRoute("/reset")({
  validateSearch: emailSearch,
  component: Reset,
});

function Reset() {
  const { email } = Route.useSearch();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [code, setCode] = useState("");
  const [password, setPassword] = useState("");

  const reset = useMutation({
    mutationFn: async () => unwrap(await api.POST("/api/auth/reset", { body: { email, code, password } })),
    onSuccess: (data) => {
      queryClient.setQueryData(meQuery.queryKey, data.user);
      navigate({ to: "/" });
    },
  });

  return (
    <AuthLayout
      title="Đặt lại mật khẩu"
      description={
        <>
          Nếu <strong className="text-foreground">{email || "email"}</strong> có tài khoản, mã 6 số đã được gửi tới hộp
          thư. Đặt lại xong, mọi thiết bị khác sẽ bị đăng xuất.
        </>
      }
      footer={
        <Link to="/login" className="underline-offset-4 hover:underline">
          Quay lại đăng nhập
        </Link>
      }
    >
      <form
        className="grid gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          reset.mutate();
        }}
      >
        <Field id="code" label="Mã xác nhận">
          <CodeInput id="code" value={code} onChange={setCode} />
        </Field>
        <Field id="password" label="Mật khẩu mới" hint="Ít nhất 8 ký tự, tránh mật khẩu dễ đoán.">
          <Input
            id="password"
            type="password"
            autoComplete="new-password"
            required
            maxLength={128}
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
        </Field>
        <FormError message={reset.isError ? errorMessage(reset.error) : null} />
        <Button type="submit" disabled={reset.isPending || code.length !== 6 || !email}>
          {reset.isPending ? "Đang lưu…" : "Đặt lại mật khẩu"}
        </Button>
        <ResendCode email={email} purpose="reset" />
      </form>
    </AuthLayout>
  );
}
