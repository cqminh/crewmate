import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { Link, createFileRoute, useNavigate } from "@tanstack/react-router";
import { api, errorMessage, unwrap } from "@/api/client";
import { AuthLayout, Field, FormError } from "@/components/auth-layout";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";

export const Route = createFileRoute("/forgot")({
  component: Forgot,
});

function Forgot() {
  const navigate = useNavigate();
  const [email, setEmail] = useState("");

  const forgot = useMutation({
    mutationFn: async () => unwrap(await api.POST("/api/auth/forgot", { body: { email } })),
    onSuccess: () => navigate({ to: "/reset", search: { email: email.trim() } }),
  });

  return (
    <AuthLayout
      title="Quên mật khẩu"
      description="Nhập email đăng nhập, chúng tôi sẽ gửi mã 6 số để đặt lại mật khẩu."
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
          forgot.mutate();
        }}
      >
        <Field id="email" label="Email">
          <Input id="email" type="email" autoComplete="email" required value={email} onChange={(e) => setEmail(e.target.value)} />
        </Field>
        <FormError message={forgot.isError ? errorMessage(forgot.error) : null} />
        <Button type="submit" disabled={forgot.isPending}>
          {forgot.isPending ? "Đang gửi…" : "Gửi mã"}
        </Button>
      </form>
    </AuthLayout>
  );
}
