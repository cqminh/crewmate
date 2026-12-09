import { createContext, useCallback, useContext, useState, type ReactNode } from "react";
import { useMutation } from "@tanstack/react-query";
import { ApiError, api, ensureOk, errorMessage } from "@/api/client";
import { Field, FormError } from "@/components/auth-layout";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";

/**
 * Xác nhận lại mật khẩu trước việc nhạy cảm (mời / gỡ thành viên…). Server trả `reauth_required` khi lần
 * nhập mật khẩu gần nhất đã quá 15 phút → hỏi mật khẩu → gửi lại request 1 lần.
 */
const ReauthContext = createContext<(() => Promise<boolean>) | null>(null);

export function ReauthProvider({ children }: { children: ReactNode }) {
  const [resolve, setResolve] = useState<((ok: boolean) => void) | null>(null);
  const ask = useCallback(() => new Promise<boolean>((r) => setResolve(() => r)), []);
  const done = (ok: boolean) => {
    resolve?.(ok);
    setResolve(null);
  };
  return (
    <ReauthContext.Provider value={ask}>
      {children}
      {resolve && <ReauthDialog onDone={done} />}
    </ReauthContext.Provider>
  );
}

/** Bọc 1 lời gọi API: server đòi xác nhận lại mật khẩu → hỏi rồi gọi lại. Người dùng huỷ → ném lỗi gốc. */
export function useWithReauth() {
  const ask = useContext(ReauthContext);
  return useCallback(
    async <T,>(fn: () => Promise<T>): Promise<T> => {
      try {
        return await fn();
      } catch (err) {
        if (!(err instanceof ApiError && err.code === "reauth_required") || !ask) throw err;
        if (!(await ask())) throw err;
        return fn();
      }
    },
    [ask],
  );
}

function ReauthDialog(props: { onDone: (ok: boolean) => void }) {
  const [password, setPassword] = useState("");
  const confirm = useMutation({
    mutationFn: async () => ensureOk(await api.POST("/api/auth/reauth", { body: { password } })),
    onSuccess: () => props.onDone(true),
  });
  return (
    <Dialog open onOpenChange={(open) => !open && props.onDone(false)}>
      <DialogContent className="sm:max-w-sm">
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            confirm.mutate();
          }}
        >
          <DialogHeader>
            <DialogTitle>Nhập lại mật khẩu</DialogTitle>
            <DialogDescription>Việc này cần xác nhận lại mật khẩu (có hiệu lực 15 phút).</DialogDescription>
          </DialogHeader>
          <Field id="reauth-password" label="Mật khẩu">
            <Input
              id="reauth-password"
              type="password"
              autoComplete="current-password"
              autoFocus
              required
              value={password}
              onChange={(e) => setPassword(e.target.value)}
            />
          </Field>
          <FormError message={confirm.isError ? errorMessage(confirm.error) : null} />
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={() => props.onDone(false)}>
              Huỷ
            </Button>
            <Button type="submit" disabled={confirm.isPending || !password}>
              {confirm.isPending ? "Đang kiểm tra…" : "Xác nhận"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
