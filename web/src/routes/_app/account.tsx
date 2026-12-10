import { useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { api, ensureOk, errorMessage, unwrap } from "@/api/client";
import type { components } from "@/api/schema";
import { LogOut, Monitor, Smartphone } from "lucide-react";
import { toast } from "sonner";
import { Field, FormError } from "@/components/auth-layout";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { PageHeader } from "@/components/page-header";
import { LoadingRows } from "@/components/states";
import { Avatar, AvatarFallback } from "@/components/ui/avatar";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Item, ItemActions, ItemContent, ItemDescription, ItemGroup, ItemMedia, ItemTitle } from "@/components/ui/item";
import { Spinner } from "@/components/ui/spinner";
import { meQuery } from "@/lib/auth";

type Session = components["schemas"]["SessionView"];

export const Route = createFileRoute("/_app/account")({
  component: Account,
});

function Account() {
  const { data: me } = useSuspenseQuery(meQuery);
  return (
    <div className="max-w-2xl space-y-6">
      <PageHeader title="Tài khoản" />
      <Card>
        <CardContent className="flex items-center gap-4">
          <Avatar className="size-12">
            <AvatarFallback className="text-base">
              {(me?.name ?? "?").trim().split(/\s+/).at(-1)?.[0]?.toUpperCase()}
            </AvatarFallback>
          </Avatar>
          <div className="min-w-0">
            <p className="font-semibold">{me?.name}</p>
            <p className="truncate text-sm text-muted-foreground">{me?.email}</p>
          </div>
          {me?.system_role === "admin" && (
            <Badge variant="secondary" className="ml-auto">
              Quản trị hệ thống
            </Badge>
          )}
        </CardContent>
      </Card>
      <ChangePassword />
      <Sessions />
    </div>
  );
}

function ChangePassword() {
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const queryClient = useQueryClient();

  const change = useMutation({
    mutationFn: async () =>
      ensureOk(await api.POST("/api/auth/password", { body: { current_password: current, new_password: next } })),
    onSuccess: () => {
      setCurrent("");
      setNext("");
      toast.success("Đã đổi mật khẩu. Các thiết bị khác đã bị đăng xuất.");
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
          <Button type="submit" className="justify-self-start" disabled={change.isPending}>
            {change.isPending && <Spinner />} Đổi mật khẩu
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
    onSuccess: () => toast.success("Đã đăng xuất thiết bị"),
    onError: (err) => toast.error(errorMessage(err)),
    onSettled: () => {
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
        {sessions.isPending && <LoadingRows rows={2} />}
        <FormError message={sessions.isError ? errorMessage(sessions.error) : null} />
        <ItemGroup className="gap-2">
          {sessions.data?.map((s) => {
            const mobile = /Android|iPhone|iPad/.test(s.user_agent ?? "");
            return (
              <Item key={s.id} variant="outline" size="sm">
                <ItemMedia variant="icon">{mobile ? <Smartphone /> : <Monitor />}</ItemMedia>
                <ItemContent>
                  <ItemTitle>
                    {describeDevice(s.user_agent)}
                    {s.current && <Badge variant="secondary">Thiết bị này</Badge>}
                  </ItemTitle>
                  <ItemDescription>
                    {s.ip ?? "IP không rõ"} · dùng lần cuối {formatTime(s.last_seen_at)} · đăng nhập{" "}
                    {formatTime(s.created_at)}
                  </ItemDescription>
                </ItemContent>
                {!s.current && (
                  <ItemActions>
                    <Button variant="outline" size="sm" onClick={() => setTarget(s)}>
                      <LogOut /> Đăng xuất
                    </Button>
                  </ItemActions>
                )}
              </Item>
            );
          })}
        </ItemGroup>
      </CardContent>

      <ConfirmDialog
        open={target !== null}
        title="Đăng xuất thiết bị này?"
        description={`${target ? `${describeDevice(target.user_agent)} (${target.ip ?? "IP không rõ"})` : ""} sẽ phải đăng nhập lại.`}
        confirmLabel="Đăng xuất"
        destructive
        onCancel={() => setTarget(null)}
        onConfirm={() => {
          if (target) revoke.mutate(target.id);
          setTarget(null);
        }}
      />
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
