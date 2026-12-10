import { useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { Building2, DoorClosed, DoorOpen, Pencil, Plus } from "lucide-react";
import { toast } from "sonner";
import { api, errorMessage, unwrap } from "@/api/client";
import { FormError, FormNotice } from "@/components/auth-layout";
import { BranchFields, type BranchFormValue, toBranchInput } from "@/components/branch-form";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { PageHeader } from "@/components/page-header";
import { RowMenu } from "@/components/row-menu";
import { LoadingRows } from "@/components/states";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { DropdownMenuItem, DropdownMenuSeparator } from "@/components/ui/dropdown-menu";
import { Spinner } from "@/components/ui/spinner";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { type Branch, branchesQuery, chainQuery, defaultHours, summarizeHours } from "@/lib/org";

/** Chi nhánh: xem trong phạm vi của mình; thêm / sửa / đóng / mở lại chỉ chủ doanh nghiệp. Không xoá, chỉ đóng. */
export const Route = createFileRoute("/_app/c/$chainId/branches")({
  component: BranchesPage,
});

type Editing = { mode: "create" } | { mode: "edit"; branch: Branch };

function BranchesPage() {
  const { chainId } = Route.useParams();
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
    onSuccess: (_, v) =>
      toast.success(v.action === "close" ? `Đã đóng ${v.branch.name}` : `Đã mở lại ${v.branch.name}`),
    onError: (err) => toast.error(errorMessage(err)),
    onSettled: refresh,
  });

  if (!chain.menus.some((m) => m.key === "branches")) {
    return <FormNotice message="Bạn không có quyền xem Chi nhánh." />;
  }

  return (
    <div className="space-y-6">
      <PageHeader
        title="Chi nhánh"
        actions={
          owner && (
            <Button onClick={() => setEditing({ mode: "create" })}>
              <Plus /> Thêm chi nhánh
            </Button>
          )
        }
      />
      {branches.isPending && <LoadingRows rows={2} />}
      <FormError message={branches.isError ? errorMessage(branches.error) : null} />
      {branches.data && (
        <div className="overflow-hidden rounded-lg border">
          <Table>
            <TableHeader>
              <TableRow className="bg-muted/50 hover:bg-muted/50">
                <TableHead className="pl-4">Chi nhánh</TableHead>
                <TableHead>Giờ mở cửa</TableHead>
                <TableHead className="w-12" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {branches.data.map((b) => (
                <TableRow key={b.id} className={b.status === "closed" ? "text-muted-foreground" : undefined}>
                  <TableCell className="pl-4">
                    <div className="flex items-start gap-3">
                      <Building2 className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                      <div className="min-w-0">
                        <p className="flex items-center gap-2 font-medium">
                          {b.name}
                          {b.status === "closed" && <Badge variant="secondary">Đã đóng</Badge>}
                        </p>
                        <p className="truncate text-xs text-muted-foreground">
                          {[b.address, b.phone].filter(Boolean).join(" · ") || "Chưa có địa chỉ"}
                        </p>
                      </div>
                    </div>
                  </TableCell>
                  <TableCell className="max-w-64 whitespace-normal text-muted-foreground">
                    {summarizeHours(b.opening_hours)}
                  </TableCell>
                  <TableCell className="pr-4 text-right">
                    {owner && (
                      <RowMenu label={`Thao tác với ${b.name}`}>
                        <DropdownMenuItem onClick={() => setEditing({ mode: "edit", branch: b })}>
                          <Pencil /> Sửa
                        </DropdownMenuItem>
                        <DropdownMenuSeparator />
                        {b.status === "open" ? (
                          <DropdownMenuItem variant="destructive" onClick={() => setClosing(b)}>
                            <DoorClosed /> Đóng chi nhánh
                          </DropdownMenuItem>
                        ) : (
                          <DropdownMenuItem
                            disabled={setStatus.isPending}
                            onClick={() => setStatus.mutate({ branch: b, action: "reopen" })}
                          >
                            <DoorOpen /> Mở lại
                          </DropdownMenuItem>
                        )}
                      </RowMenu>
                    )}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      )}

      {editing && (
        <BranchDialog
          chainId={chainId}
          editing={editing}
          onDone={() => {
            toast.success("Đã lưu chi nhánh");
            setEditing(null);
            refresh();
          }}
          onCancel={() => setEditing(null)}
        />
      )}

      <ConfirmDialog
        open={closing !== null}
        title={`Đóng chi nhánh ${closing?.name ?? ""}?`}
        description="Dữ liệu cũ của chi nhánh vẫn giữ nguyên. Có thể mở lại bất cứ lúc nào."
        confirmLabel="Đóng chi nhánh"
        destructive
        onCancel={() => setClosing(null)}
        onConfirm={() => {
          if (closing) setStatus.mutate({ branch: closing, action: "close" });
          setClosing(null);
        }}
      />
    </div>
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
          className="grid gap-4 sm:grid-cols-2"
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
              {save.isPending && <Spinner />} Lưu
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
