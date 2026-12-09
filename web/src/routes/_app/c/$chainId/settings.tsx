import { useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { Plus } from "lucide-react";
import { api, errorMessage, unwrap } from "@/api/client";
import { Field, FormError, FormNotice } from "@/components/auth-layout";
import { BranchFields, type BranchFormValue, toBranchInput } from "@/components/branch-form";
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
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { type Branch, branchesQuery, chainQuery, defaultHours, summarizeHours } from "@/lib/org";

export const Route = createFileRoute("/_app/c/$chainId/settings")({
  component: Settings,
});

function Settings() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  if (!chain.menus.some((m) => m.key === "settings")) {
    return <p className="text-sm text-muted-foreground">Bạn không có quyền xem Cài đặt.</p>;
  }
  return (
    <div className="max-w-3xl space-y-6">
      <h1 className="text-2xl font-semibold tracking-tight">Cài đặt</h1>
      <ChainInfo chainId={chainId} />
      <Branches chainId={chainId} />
    </div>
  );
}

function ChainInfo({ chainId }: { chainId: string }) {
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const queryClient = useQueryClient();
  const [name, setName] = useState(chain.name);
  const [phone, setPhone] = useState(chain.phone ?? "");
  const [saved, setSaved] = useState(false);
  const owner = chain.me.is_owner;

  const save = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.PATCH("/api/chains/{chain_id}", {
          params: { path: { chain_id: chainId } },
          body: { name, phone: phone.trim() || null },
        }),
      ),
    onSuccess: () => {
      setSaved(true);
      queryClient.invalidateQueries({ queryKey: ["chains"] });
    },
  });

  return (
    <Card>
      <CardHeader>
        <CardTitle>Thông tin chuỗi</CardTitle>
        <CardDescription>{owner ? "Chỉ chủ chuỗi sửa được." : "Chỉ chủ chuỗi sửa được phần này."}</CardDescription>
      </CardHeader>
      <CardContent>
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            setSaved(false);
            save.mutate();
          }}
        >
          <Field id="chain-name" label="Tên chuỗi">
            <Input
              id="chain-name"
              required
              maxLength={100}
              disabled={!owner}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          </Field>
          <Field id="chain-phone" label="Số điện thoại">
            <Input
              id="chain-phone"
              type="tel"
              maxLength={20}
              disabled={!owner}
              value={phone}
              onChange={(e) => setPhone(e.target.value)}
            />
          </Field>
          <p className="text-sm text-muted-foreground">Ngách: {chain.niche_name}</p>
          <FormError message={save.isError ? errorMessage(save.error) : null} />
          <FormNotice message={saved ? "Đã lưu." : null} />
          {owner && (
            <Button type="submit" className="justify-self-start" disabled={save.isPending}>
              {save.isPending ? "Đang lưu…" : "Lưu"}
            </Button>
          )}
        </form>
      </CardContent>
    </Card>
  );
}

type Editing = { mode: "create" } | { mode: "edit"; branch: Branch };

function Branches({ chainId }: { chainId: string }) {
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const branches = useQuery(branchesQuery(chainId));
  const queryClient = useQueryClient();
  const [editing, setEditing] = useState<Editing | null>(null);
  const [closing, setClosing] = useState<Branch | null>(null);
  const owner = chain.me.is_owner;

  const refresh = () => {
    queryClient.invalidateQueries({ queryKey: ["chains", chainId, "branches"] });
    queryClient.invalidateQueries({ queryKey: ["chains"], exact: true });
  };

  const setStatus = useMutation({
    mutationFn: async ({ branch, action }: { branch: Branch; action: "close" | "reopen" }) => {
      const params = { path: { chain_id: chainId, branch_id: branch.id } };
      return unwrap(
        action === "close"
          ? await api.POST("/api/chains/{chain_id}/branches/{branch_id}/close", { params })
          : await api.POST("/api/chains/{chain_id}/branches/{branch_id}/reopen", { params }),
      );
    },
    onSettled: () => {
      setClosing(null);
      refresh();
    },
  });

  return (
    <Card>
      <CardHeader className="flex flex-row items-start gap-4">
        <div className="flex-1 space-y-1.5">
          <CardTitle>Chi nhánh</CardTitle>
          <CardDescription>
            Chi nhánh không xoá được (đơn, lịch hẹn cũ vẫn gắn vào), chỉ đóng / mở lại.
          </CardDescription>
        </div>
        {owner && (
          <Button size="sm" onClick={() => setEditing({ mode: "create" })}>
            <Plus /> Thêm chi nhánh
          </Button>
        )}
      </CardHeader>
      <CardContent className="space-y-3">
        {branches.isPending && <p className="text-sm text-muted-foreground">Đang tải…</p>}
        <FormError message={branches.isError ? errorMessage(branches.error) : null} />
        <FormError message={setStatus.isError ? errorMessage(setStatus.error) : null} />
        <ul className="divide-y">
          {branches.data?.map((b) => (
            <li key={b.id} className="flex flex-wrap items-start gap-3 py-3">
              <div className="min-w-0 flex-1 space-y-0.5">
                <p className="flex items-center gap-2 font-medium">
                  {b.name}
                  {b.status === "closed" && <Badge variant="secondary">Đã đóng</Badge>}
                </p>
                <p className="text-sm text-muted-foreground">
                  {[b.address, b.phone].filter(Boolean).join(" · ") || "Chưa có địa chỉ"}
                </p>
                <p className="text-xs text-muted-foreground">{summarizeHours(b.opening_hours)}</p>
              </div>
              {owner && (
                <div className="flex gap-2">
                  <Button variant="outline" size="sm" onClick={() => setEditing({ mode: "edit", branch: b })}>
                    Sửa
                  </Button>
                  {b.status === "open" ? (
                    <Button variant="ghost" size="sm" onClick={() => setClosing(b)}>
                      Đóng
                    </Button>
                  ) : (
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={setStatus.isPending}
                      onClick={() => setStatus.mutate({ branch: b, action: "reopen" })}
                    >
                      Mở lại
                    </Button>
                  )}
                </div>
              )}
            </li>
          ))}
        </ul>
      </CardContent>

      {editing && (
        <BranchDialog
          chainId={chainId}
          editing={editing}
          onDone={() => {
            setEditing(null);
            refresh();
          }}
          onCancel={() => setEditing(null)}
        />
      )}

      <AlertDialog open={closing !== null} onOpenChange={(open) => !open && setClosing(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Đóng chi nhánh {closing?.name}?</AlertDialogTitle>
            <AlertDialogDescription>
              Dữ liệu cũ của chi nhánh vẫn giữ nguyên. Có thể mở lại bất cứ lúc nào.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Huỷ</AlertDialogCancel>
            <AlertDialogAction
              disabled={setStatus.isPending}
              onClick={() => closing && setStatus.mutate({ branch: closing, action: "close" })}
            >
              Đóng chi nhánh
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Card>
  );
}

function BranchDialog(props: { chainId: string; editing: Editing; onDone: () => void; onCancel: () => void }) {
  const initial: BranchFormValue =
    props.editing.mode === "edit"
      ? {
          name: props.editing.branch.name,
          address: props.editing.branch.address,
          phone: props.editing.branch.phone ?? "",
          opening_hours: props.editing.branch.opening_hours,
        }
      : { name: "", address: "", phone: "", opening_hours: defaultHours() };
  const [value, setValue] = useState(initial);

  const save = useMutation({
    mutationFn: async () => {
      const body = toBranchInput(value);
      if (props.editing.mode === "edit") {
        return unwrap(
          await api.PATCH("/api/chains/{chain_id}/branches/{branch_id}", {
            params: { path: { chain_id: props.chainId, branch_id: props.editing.branch.id } },
            body,
          }),
        );
      }
      return unwrap(
        await api.POST("/api/chains/{chain_id}/branches", {
          params: { path: { chain_id: props.chainId } },
          body,
        }),
      );
    },
    onSuccess: props.onDone,
  });

  return (
    <Dialog open onOpenChange={(open) => !open && props.onCancel()}>
      <DialogContent className="max-h-[90svh] overflow-y-auto sm:max-w-xl">
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <DialogHeader>
            <DialogTitle>{props.editing.mode === "edit" ? "Sửa chi nhánh" : "Thêm chi nhánh"}</DialogTitle>
            <DialogDescription>Giờ mở cửa theo giờ Việt Nam.</DialogDescription>
          </DialogHeader>
          <BranchFields value={value} onChange={setValue} idPrefix="dialog-branch" />
          <FormError message={save.isError ? errorMessage(save.error) : null} />
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={props.onCancel}>
              Huỷ
            </Button>
            <Button type="submit" disabled={save.isPending}>
              {save.isPending ? "Đang lưu…" : "Lưu"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
