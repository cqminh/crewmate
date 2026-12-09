import { useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { api, ensureOk, errorMessage, unwrap } from "@/api/client";
import type { components } from "@/api/schema";
import { Field, FormError, FormNotice } from "@/components/auth-layout";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { meQuery } from "@/lib/auth";

type Session = components["schemas"]["SessionView"];

export const Route = createFileRoute("/_app/account")({
  component: Account,
});

function Account() {
  const { data: me } = useSuspenseQuery(meQuery);
  return (
    <div className="max-w-2xl space-y-6">
      <h1 className="text-2xl font-semibold tracking-tight">Tài khoản</h1>
      <Card>
        <CardHeader>
          <CardTitle>{me?.name}</CardTitle>
          <CardDescription>{me?.email}</CardDescription>
        </CardHeader>
      </Card>
      <ChangePassword />
      <Sessions />
    </div>
  );
}

function ChangePassword() {
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [done, setDone] = useState(false);
  const queryClient = useQueryClient();

  const change = useMutation({
    mutationFn: async () =>
      ensureOk(
        await api.POST("/api/auth/password", { body: { current_password: current, new_password: next } }),
      ),
    onSuccess: () => {
      setCurrent("");
      setNext("");
      setDone(true);
      queryClient.invalidateQueries({ queryKey: ["sessions"] });
    },
  });

  return (
    <Card>
      <CardHeader>
        <CardTitle>Đổi mật khẩu</CardTitle>
        <CardDescription>Đổi xong, các thiết bị khác sẽ bị đăng xuất.</CardDescription>
      </CardHeader>
      <CardContent>
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            setDone(false);
            change.mutate();
          }}
        >
          <Field id="current" label="Mật khẩu hiện tại">
            <Input
              id="current"
              type="password"
              autoComplete="current-password"
              required
              value={current}
              onChange={(e) => setCurrent(e.target.value)}
            />
          </Field>
          <Field id="next" label="Mật khẩu mới" hint="Ít nhất 8 ký tự, tránh mật khẩu dễ đoán.">
            <Input
              id="next"
              type="password"
              autoComplete="new-password"
              required
              maxLength={128}
              value={next}
              onChange={(e) => setNext(e.target.value)}
            />
          </Field>
          <FormError message={change.isError ? errorMessage(change.error) : null} />
          <FormNotice message={done ? "Đã đổi mật khẩu." : null} />
          <Button type="submit" className="justify-self-start" disabled={change.isPending}>
            {change.isPending ? "Đang lưu…" : "Đổi mật khẩu"}
          </Button>
        </form>
      </CardContent>
    </Card>
  );
}

function Sessions() {
  const queryClient = useQueryClient();
  const [target, setTarget] = useState<Session | null>(null);
  const sessions = useQuery({
    queryKey: ["sessions"],
    queryFn: async () => unwrap(await api.GET("/api/auth/sessions")),
  });

  const revoke = useMutation({
    mutationFn: async (id: string) =>
      ensureOk(await api.DELETE("/api/auth/sessions/{id}", { params: { path: { id } } })),
    onSettled: () => {
      setTarget(null);
      queryClient.invalidateQueries({ queryKey: ["sessions"] });
    },
  });

  return (
    <Card>
      <CardHeader>
        <CardTitle>Thiết bị đang đăng nhập</CardTitle>
        <CardDescription>Thấy thiết bị lạ? Đăng xuất nó rồi đổi mật khẩu.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        {sessions.isPending && <p className="text-sm text-muted-foreground">Đang tải…</p>}
        <FormError message={sessions.isError ? errorMessage(sessions.error) : null} />
        <FormError message={revoke.isError ? errorMessage(revoke.error) : null} />
        <ul className="divide-y">
          {sessions.data?.map((s) => (
            <li key={s.id} className="flex items-center gap-3 py-3">
              <div className="min-w-0 flex-1">
                <p className="text-sm font-medium">
                  {describeDevice(s.user_agent)}
                  {s.current && <span className="ml-2 text-xs font-normal text-emerald-600">(thiết bị này)</span>}
                </p>
                <p className="text-xs text-muted-foreground">
                  {s.ip ?? "IP không rõ"} · dùng lần cuối {formatTime(s.last_seen_at)} · đăng nhập{" "}
                  {formatTime(s.created_at)}
                </p>
              </div>
              {!s.current && (
                <Button variant="outline" size="sm" onClick={() => setTarget(s)}>
                  Đăng xuất
                </Button>
              )}
            </li>
          ))}
        </ul>
      </CardContent>

      <AlertDialog open={target !== null} onOpenChange={(open) => !open && setTarget(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Đăng xuất thiết bị này?</AlertDialogTitle>
            <AlertDialogDescription>
              {target && `${describeDevice(target.user_agent)} (${target.ip ?? "IP không rõ"})`} sẽ phải đăng nhập lại.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Huỷ</AlertDialogCancel>
            <AlertDialogAction disabled={revoke.isPending} onClick={() => target && revoke.mutate(target.id)}>
              Đăng xuất
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Card>
  );
}

/** Tên trình duyệt + hệ điều hành đọc thô từ User-Agent. */
function describeDevice(ua?: string | null): string {
  if (!ua) return "Thiết bị không rõ";
  const browser = /Edg\//.test(ua)
    ? "Edge"
    : /OPR\/|Opera/.test(ua)
      ? "Opera"
      : /CocCoc/.test(ua)
        ? "Cốc Cốc"
        : /Chrome\//.test(ua)
          ? "Chrome"
          : /Firefox\//.test(ua)
            ? "Firefox"
            : /Safari\//.test(ua)
              ? "Safari"
              : "Trình duyệt khác";
  const os = /Windows/.test(ua)
    ? "Windows"
    : /Android/.test(ua)
      ? "Android"
      : /iPhone|iPad/.test(ua)
        ? "iOS"
        : /Mac OS X/.test(ua)
          ? "macOS"
          : /Linux/.test(ua)
            ? "Linux"
            : "";
  return os ? `${browser} trên ${os}` : browser;
}

function formatTime(iso: string): string {
  return new Date(iso).toLocaleString("vi-VN", { dateStyle: "short", timeStyle: "short" });
}
