import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, createFileRoute, redirect, useNavigate } from "@tanstack/react-router";
import { ApiError, api, errorMessage, unwrap } from "@/api/client";
import { AuthLayout, Field, FormError } from "@/components/auth-layout";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { meQuery, safeRedirect } from "@/lib/auth";

export const Route = createFileRoute("/login")({
  validateSearch: (s: Record<string, unknown>): { redirect?: string } =>
    typeof s.redirect === "string" ? { redirect: s.redirect } : {},
  beforeLoad: async ({ context, search }) => {
    if (await context.queryClient.ensureQueryData(meQuery)) throw redirect({ to: safeRedirect(search.redirect) });
  },
  component: Login,
});

function Login() {
  const search = Route.useSearch();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");

  const login = useMutation({
    mutationFn: async () => unwrap(await api.POST("/api/auth/login", { body: { email, password } })),
    onSuccess: (data) => {
      queryClient.setQueryData(meQuery.queryKey, data.user);
      navigate({ to: safeRedirect(search.redirect) });
    },
    onError: (err) => {
      if (err instanceof ApiError && err.code === "email_unverified") {
        navigate({ to: "/verify", search: { email: email.trim() } });
      }
    },
  });

  return (
    <AuthLayout
      title="Đăng nhập"
      footer={
        <>
          Chưa có tài khoản?{" "}
          <Link to="/register" className="font-medium text-foreground underline-offset-4 hover:underline">
            Đăng ký
          </Link>
        </>
      }
    >
      <form
        className="grid gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          login.mutate();
        }}
      >
        <Field id="email" label="Email">
          <Input id="email" type="email" autoComplete="email" required value={email} onChange={(e) => setEmail(e.target.value)} />
        </Field>
        <Field id="password" label="Mật khẩu">
          <Input
            id="password"
            type="password"
            autoComplete="current-password"
            required
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
        </Field>
        <FormError message={login.isError ? errorMessage(login.error) : null} />
        <Button type="submit" disabled={login.isPending}>
          {login.isPending ? "Đang đăng nhập…" : "Đăng nhập"}
        </Button>
        <Link to="/forgot" className="text-center text-sm text-muted-foreground underline-offset-4 hover:underline">
          Quên mật khẩu?
        </Link>
      </form>
    </AuthLayout>
  );
}
