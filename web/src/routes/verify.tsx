import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, createFileRoute, useNavigate } from "@tanstack/react-router";
import { api, errorMessage, unwrap } from "@/api/client";
import { AuthLayout, Field, FormError } from "@/components/auth-layout";
import { CodeInput } from "@/components/code-input";
import { ResendCode } from "@/components/resend-code";
import { Button } from "@/components/ui/button";
import { meQuery, safeRedirect, verifySearch } from "@/lib/auth";

export const Route = createFileRoute("/verify")({
  validateSearch: verifySearch,
  component: Verify,
});

function Verify() {
  const { email, redirect } = Route.useSearch();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [code, setCode] = useState("");

  const verify = useMutation({
    mutationFn: async () => unwrap(await api.POST("/api/auth/verify", { body: { email, code } })),
    onSuccess: (data) => {
      queryClient.setQueryData(meQuery.queryKey, data.user);
      navigate({ to: safeRedirect(redirect) });
    },
  });

  return (
    <AuthLayout
      title="Xác minh email"
      description={
        <>
          Nhập mã 6 số đã gửi tới <strong className="text-foreground">{email || "email của bạn"}</strong>. Mã có hạn 15
          phút.
        </>
      }
      footer={
        <Link to="/register" search={{ email, redirect }} className="underline-offset-4 hover:underline">
          Sai email? Đăng ký lại
        </Link>
      }
    >
      <form
        className="grid gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          verify.mutate();
        }}
      >
        <Field id="code" label="Mã xác nhận">
          <CodeInput id="code" value={code} onChange={setCode} />
        </Field>
        <FormError message={verify.isError ? errorMessage(verify.error) : null} />
        <Button type="submit" disabled={verify.isPending || code.length !== 6 || !email}>
          {verify.isPending ? "Đang kiểm tra…" : "Xác minh"}
        </Button>
        <ResendCode email={email} purpose="verify" />
      </form>
    </AuthLayout>
  );
}
