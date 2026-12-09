import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { Link, createFileRoute, redirect, useNavigate } from "@tanstack/react-router";
import { api, errorMessage, unwrap } from "@/api/client";
import { AuthLayout, Field, FormError } from "@/components/auth-layout";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { loginSearch, meQuery, safeRedirect } from "@/lib/auth";

export const Route = createFileRoute("/register")({
  validateSearch: loginSearch,
  beforeLoad: async ({ context, search }) => {
    if (await context.queryClient.ensureQueryData(meQuery)) throw redirect({ to: safeRedirect(search.redirect) });
  },
  component: Register,
});

function Register() {
  const search = Route.useSearch();
  const navigate = useNavigate();
  const [name, setName] = useState("");
  const [email, setEmail] = useState(search.email ?? "");
  const [password, setPassword] = useState("");

  const register = useMutation({
    mutationFn: async () => unwrap(await api.POST("/api/auth/register", { body: { name, email, password } })),
    onSuccess: () => navigate({ to: "/verify", search: { email: email.trim(), redirect: search.redirect } }),
  });

  return (
    <AuthLayout
      title="Tạo tài khoản"
      footer={
        <>
          Đã có tài khoản?{" "}
          <Link to="/login" search={{ redirect: search.redirect }} className="font-medium text-foreground underline-offset-4 hover:underline">
            Đăng nhập
          </Link>
        </>
      }
    >
      <form
        className="grid gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          register.mutate();
        }}
      >
        <Field id="name" label="Tên của bạn">
          <Input id="name" autoComplete="name" required maxLength={100} value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <Field id="email" label="Email">
          <Input id="email" type="email" autoComplete="email" required value={email} onChange={(e) => setEmail(e.target.value)} />
        </Field>
        <Field id="password" label="Mật khẩu" hint="Ít nhất 8 ký tự, tránh mật khẩu dễ đoán.">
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
        <FormError message={register.isError ? errorMessage(register.error) : null} />
        <Button type="submit" disabled={register.isPending}>
          {register.isPending ? "Đang gửi mã…" : "Đăng ký"}
        </Button>
      </form>
    </AuthLayout>
  );
}
