import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { FileText, FolderPlus, Pencil, Plus, Search, Trash2, Upload } from "lucide-react";
import { api, errorMessage, unwrap } from "@/api/client";
import { Field, FormError } from "@/components/auth-layout";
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
import { Textarea } from "@/components/ui/textarea";
import {
  type DocKind,
  type DocSummary,
  type Folder,
  KIND_LABEL,
  MAX_CONTENT,
  type SearchHit,
  docQuery,
  docsQuery,
  foldersQuery,
} from "@/lib/knowledge";
import { chainQuery } from "@/lib/org";
import { cn } from "cn";

export const Route = createFileRoute("/_app/c/$chainId/knowledge")({
  component: KnowledgePage,
});

const selectClass =
  "h-9 w-full rounded-md border border-input bg-transparent px-3 text-sm shadow-xs outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50";

function KnowledgePage() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const menu = chain.menus.find((m) => m.key === "knowledge");
  if (!menu) return <p className="text-sm text-muted-foreground">Bạn không có quyền xem Tri thức.</p>;
  const canEdit = menu.level === "edit";
  return (
    <div className="max-w-5xl space-y-6">
      <div>
        <h1 className="text-2xl font-semibold tracking-tight">Tri thức</h1>
        <p className="text-sm text-muted-foreground">
          FAQ, chính sách, thông tin tiệm để agent tra cứu. Agent chỉ đọc các thư mục được gán cho nó.
        </p>
      </div>
      <SearchBox chainId={chainId} />
      <Library chainId={chainId} canEdit={canEdit} />
    </div>
  );
}

function SearchBox({ chainId }: { chainId: string }) {
  const [q, setQ] = useState("");
  const search = useMutation({
    mutationFn: async (text: string) =>
      unwrap(
        await api.GET("/api/chains/{chain_id}/knowledge/search", {
          params: { path: { chain_id: chainId }, query: { q: text } },
        }),
      ),
  });
  return (
    <Card>
      <CardHeader>
        <CardTitle className="text-base">Tìm thử</CardTitle>
        <CardDescription>Gõ câu khách hay hỏi để xem agent sẽ tìm thấy đoạn nào. Không cần gõ dấu.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        <form
          className="flex gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            if (q.trim().length >= 2) search.mutate(q.trim());
          }}
        >
          <Input
            value={q}
            maxLength={200}
            placeholder="VD: phi giao hang bao nhieu"
            onChange={(e) => setQ(e.target.value)}
            aria-label="Câu tìm"
          />
          <Button type="submit" disabled={search.isPending || q.trim().length < 2}>
            <Search className="size-4" /> Tìm
          </Button>
        </form>
        <FormError message={search.isError ? errorMessage(search.error) : null} />
        {search.data && search.data.length === 0 && (
          <p className="text-sm text-muted-foreground">Không tìm thấy đoạn nào. Agent sẽ trả lời "chưa có thông tin".</p>
        )}
        {search.data && search.data.length > 0 && (
          <ol className="space-y-2">
            {search.data.map((h: SearchHit) => (
              <li key={`${h.doc_id}-${h.chunk_no}`} className="rounded-md border p-3 text-sm">
                <p className="flex flex-wrap items-center gap-2 font-medium">
                  {h.heading}
                  <Badge variant="secondary">{KIND_LABEL[h.kind]}</Badge>
                </p>
                <p className="mt-1 line-clamp-4 whitespace-pre-line text-muted-foreground">{h.content}</p>
              </li>
            ))}
          </ol>
        )}
      </CardContent>
    </Card>
  );
}

function Library({ chainId, canEdit }: { chainId: string; canEdit: boolean }) {
  const queryClient = useQueryClient();
  const folders = useQuery(foldersQuery(chainId));
  const [selected, setSelected] = useState<string | null>(null);
  const docs = useQuery(docsQuery(chainId, selected));
  const [folderDialog, setFolderDialog] = useState<{ folder: Folder | null } | null>(null);
  const [deletingFolder, setDeletingFolder] = useState<Folder | null>(null);
  const [docDialog, setDocDialog] = useState<{ docId: string | null } | null>(null);
  const current = folders.data?.find((f) => f.id === selected) ?? null;

  const deleteFolder = useMutation({
    mutationFn: async (f: Folder) =>
      unwrap(
        await api.DELETE("/api/chains/{chain_id}/knowledge/folders/{folder_id}", {
          params: { path: { chain_id: chainId, folder_id: f.id } },
        }),
      ),
    onSuccess: async () => {
      setDeletingFolder(null);
      setSelected(null);
      await queryClient.invalidateQueries({ queryKey: ["chains", chainId, "knowledge"] });
    },
    onError: () => setDeletingFolder(null),
  });

  return (
    <div className="grid gap-6 md:grid-cols-[15rem_1fr]">
      <nav className="space-y-1 text-sm" aria-label="Thư mục">
        <FolderButton active={selected === null} onClick={() => setSelected(null)}>
          Tất cả tài liệu
        </FolderButton>
        {folders.data?.map((f) => (
          <FolderButton key={f.id} active={selected === f.id} onClick={() => setSelected(f.id)}>
            <span className="flex-1 truncate">{f.name}</span>
            <span className="text-xs text-muted-foreground">{f.doc_count}</span>
          </FolderButton>
        ))}
        {canEdit && (
          <Button variant="ghost" size="sm" className="w-full justify-start" onClick={() => setFolderDialog({ folder: null })}>
            <FolderPlus className="size-4" /> Thư mục mới
          </Button>
        )}
      </nav>

      <Card>
        <CardHeader className="flex flex-row flex-wrap items-center gap-2">
          <CardTitle className="mr-auto text-base">{current?.name ?? "Tất cả tài liệu"}</CardTitle>
          {canEdit && current && (
            <>
              <Button variant="ghost" size="sm" onClick={() => setFolderDialog({ folder: current })}>
                <Pencil className="size-4" /> Đổi tên
              </Button>
              <Button variant="ghost" size="sm" onClick={() => setDeletingFolder(current)}>
                <Trash2 className="size-4" /> Xoá thư mục
              </Button>
            </>
          )}
          {canEdit && (folders.data?.length ?? 0) > 0 && (
            <Button size="sm" onClick={() => setDocDialog({ docId: null })}>
              <Plus className="size-4" /> Tài liệu
            </Button>
          )}
        </CardHeader>
        <CardContent className="space-y-3">
          <FormError message={deleteFolder.isError ? errorMessage(deleteFolder.error) : null} />
          {docs.isPending && <p className="text-sm text-muted-foreground">Đang tải…</p>}
          {docs.data?.length === 0 && (
            <p className="text-sm text-muted-foreground">
              Chưa có tài liệu. {canEdit && "Thêm câu hỏi thường gặp, chính sách giao hàng / đổi trả, giới thiệu tiệm…"}
            </p>
          )}
          <ul className="divide-y">
            {docs.data?.map((d: DocSummary) => (
              <li key={d.id}>
                <button
                  type="button"
                  className="flex w-full items-start gap-3 py-3 text-left hover:bg-muted/50"
                  onClick={() => setDocDialog({ docId: d.id })}
                >
                  <FileText className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                  <span className="grid flex-1 gap-0.5">
                    <span className="flex flex-wrap items-center gap-2 text-sm font-medium">
                      {d.title}
                      <Badge variant="secondary">{KIND_LABEL[d.kind]}</Badge>
                    </span>
                    <span className="text-xs text-muted-foreground">
                      {d.chars.toLocaleString("vi-VN")} ký tự · {d.updated_by_name} sửa{" "}
                      {new Date(d.updated_at).toLocaleString("vi-VN")}
                      {selected === null && ` · ${folders.data?.find((f) => f.id === d.folder_id)?.name ?? ""}`}
                    </span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </CardContent>
      </Card>

      {folderDialog && (
        <FolderDialog
          chainId={chainId}
          folder={folderDialog.folder}
          onClose={(id) => {
            setFolderDialog(null);
            if (id) setSelected(id);
          }}
        />
      )}
      {docDialog && (
        <DocDialog
          chainId={chainId}
          docId={docDialog.docId}
          folders={folders.data ?? []}
          defaultFolder={selected ?? folders.data?.[0]?.id ?? ""}
          canEdit={canEdit}
          onClose={() => setDocDialog(null)}
        />
      )}

      <AlertDialog open={deletingFolder !== null} onOpenChange={(open) => !open && setDeletingFolder(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Xoá thư mục {deletingFolder?.name}?</AlertDialogTitle>
            <AlertDialogDescription>
              Chỉ xoá được thư mục trống. Còn tài liệu thì chuyển sang thư mục khác hoặc xoá tài liệu trước.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Huỷ</AlertDialogCancel>
            <AlertDialogAction
              disabled={deleteFolder.isPending}
              onClick={() => deletingFolder && deleteFolder.mutate(deletingFolder)}
            >
              Xoá
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}

function FolderButton(props: { active: boolean; onClick: () => void; children: React.ReactNode }) {
  return (
    <button
      type="button"
      onClick={props.onClick}
      className={cn(
        "flex w-full items-center gap-2 rounded-md px-3 py-2 text-left text-muted-foreground hover:bg-muted hover:text-foreground",
        props.active && "bg-muted font-medium text-foreground",
      )}
    >
      {props.children}
    </button>
  );
}

function FolderDialog(props: { chainId: string; folder: Folder | null; onClose: (createdId?: string) => void }) {
  const queryClient = useQueryClient();
  const [name, setName] = useState(props.folder?.name ?? "");
  const save = useMutation({
    mutationFn: async () => {
      if (props.folder) {
        unwrap(
          await api.PATCH("/api/chains/{chain_id}/knowledge/folders/{folder_id}", {
            params: { path: { chain_id: props.chainId, folder_id: props.folder.id } },
            body: { name },
          }),
        );
        return undefined;
      }
      const created = unwrap(
        await api.POST("/api/chains/{chain_id}/knowledge/folders", {
          params: { path: { chain_id: props.chainId } },
          body: { name },
        }),
      );
      return created.id;
    },
    onSuccess: async (id) => {
      await queryClient.invalidateQueries({ queryKey: ["chains", props.chainId, "knowledge"] });
      props.onClose(id);
    },
  });
  return (
    <Dialog open onOpenChange={(open) => !open && props.onClose()}>
      <DialogContent>
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <DialogHeader>
            <DialogTitle>{props.folder ? "Đổi tên thư mục" : "Thư mục mới"}</DialogTitle>
            <DialogDescription>VD: Hỏi đáp, Chính sách, Bảng giá dịch vụ.</DialogDescription>
          </DialogHeader>
          <Field id="folder-name" label="Tên thư mục">
            <Input id="folder-name" required autoFocus maxLength={100} value={name} onChange={(e) => setName(e.target.value)} />
          </Field>
          <FormError message={save.isError ? errorMessage(save.error) : null} />
          <DialogFooter>
            <Button type="submit" disabled={save.isPending}>
              Lưu
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function DocDialog(props: {
  chainId: string;
  docId: string | null;
  folders: Folder[];
  defaultFolder: string;
  canEdit: boolean;
  onClose: () => void;
}) {
  const { chainId, docId } = props;
  const queryClient = useQueryClient();
  const existing = useQuery({ ...docQuery(chainId, docId ?? ""), enabled: docId !== null });
  const [folderId, setFolderId] = useState(props.defaultFolder);
  const [title, setTitle] = useState("");
  const [kind, setKind] = useState<DocKind>("faq");
  const [content, setContent] = useState("");
  const [fileError, setFileError] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);

  // Mở tài liệu có sẵn: điền form khi tải xong.
  useEffect(() => {
    const d = existing.data;
    if (!d) return;
    setFolderId(d.folder_id);
    setTitle(d.title);
    setKind(d.kind);
    setContent(d.content);
  }, [existing.data]);

  const done = async () => {
    await queryClient.invalidateQueries({ queryKey: ["chains", chainId, "knowledge"] });
    props.onClose();
  };
  const save = useMutation({
    mutationFn: async () => {
      const body = { folder_id: folderId, title, kind, content };
      if (docId)
        unwrap(
          await api.PATCH("/api/chains/{chain_id}/knowledge/docs/{doc_id}", {
            params: { path: { chain_id: chainId, doc_id: docId } },
            body,
          }),
        );
      else
        unwrap(await api.POST("/api/chains/{chain_id}/knowledge/docs", { params: { path: { chain_id: chainId } }, body }));
    },
    onSuccess: done,
  });
  const remove = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.DELETE("/api/chains/{chain_id}/knowledge/docs/{doc_id}", {
          params: { path: { chain_id: chainId, doc_id: docId! } },
        }),
      ),
    onSuccess: done,
    onError: () => setConfirmDelete(false),
  });

  const loadFile = async (file: File | undefined) => {
    setFileError(null);
    if (!file) return;
    if (!/\.(txt|md)$/i.test(file.name)) return setFileError("Chỉ nhận file .txt hoặc .md.");
    const text = await file.text();
    if (text.length > MAX_CONTENT) return setFileError(`File dài quá ${MAX_CONTENT.toLocaleString("vi-VN")} ký tự.`);
    setContent(text);
    if (!title.trim()) setTitle(file.name.replace(/\.(txt|md)$/i, ""));
  };

  const readOnly = !props.canEdit;
  const loading = docId !== null && existing.isPending;

  return (
    <Dialog open onOpenChange={(open) => !open && props.onClose()}>
      <DialogContent className="sm:max-w-3xl">
        <form
          className="grid gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <DialogHeader>
            <DialogTitle>{docId ? (readOnly ? title : "Sửa tài liệu") : "Tài liệu mới"}</DialogTitle>
            <DialogDescription>
              Dòng bắt đầu bằng <code>#</code> là tiêu đề mục: agent tìm theo từng mục nên chia mục rõ thì trả lời chuẩn
              hơn.
            </DialogDescription>
          </DialogHeader>
          {loading ? (
            <p className="text-sm text-muted-foreground">Đang tải…</p>
          ) : (
            <fieldset disabled={readOnly} className="grid gap-4">
              <div className="grid gap-4 sm:grid-cols-[1fr_10rem_12rem]">
                <Field id="doc-title" label="Tiêu đề">
                  <Input id="doc-title" required maxLength={200} value={title} onChange={(e) => setTitle(e.target.value)} />
                </Field>
                <Field id="doc-kind" label="Loại">
                  <select id="doc-kind" className={selectClass} value={kind} onChange={(e) => setKind(e.target.value as DocKind)}>
                    {(Object.keys(KIND_LABEL) as DocKind[]).map((k) => (
                      <option key={k} value={k}>
                        {KIND_LABEL[k]}
                      </option>
                    ))}
                  </select>
                </Field>
                <Field id="doc-folder" label="Thư mục">
                  <select id="doc-folder" className={selectClass} value={folderId} onChange={(e) => setFolderId(e.target.value)}>
                    {props.folders.map((f) => (
                      <option key={f.id} value={f.id}>
                        {f.name}
                      </option>
                    ))}
                  </select>
                </Field>
              </div>
              <Field
                id="doc-content"
                label="Nội dung"
                hint={`${content.length.toLocaleString("vi-VN")} / ${MAX_CONTENT.toLocaleString("vi-VN")} ký tự`}
              >
                <Textarea
                  id="doc-content"
                  required
                  rows={14}
                  maxLength={MAX_CONTENT}
                  className="font-mono text-sm"
                  placeholder={"# Giao hàng\nGiao nội thành trong 2 giờ, phí 30.000đ.\n\n# Đổi trả\nHoa héo trong 24 giờ đầu được đổi bó mới."}
                  value={content}
                  onChange={(e) => setContent(e.target.value)}
                />
              </Field>
              {!readOnly && (
                <label className="inline-flex w-fit cursor-pointer items-center gap-2 text-sm text-muted-foreground hover:text-foreground">
                  <Upload className="size-4" /> Lấy nội dung từ file .txt / .md
                  <input
                    type="file"
                    accept=".txt,.md,text/plain,text/markdown"
                    className="sr-only"
                    onChange={(e) => {
                      void loadFile(e.target.files?.[0]);
                      e.target.value = "";
                    }}
                  />
                </label>
              )}
            </fieldset>
          )}
          <FormError
            message={
              fileError ??
              (save.isError ? errorMessage(save.error) : remove.isError ? errorMessage(remove.error) : null) ??
              (existing.isError ? errorMessage(existing.error) : null)
            }
          />
          {!readOnly && (
            <DialogFooter className="gap-2">
              {docId && (
                <Button type="button" variant="ghost" className="mr-auto" onClick={() => setConfirmDelete(true)}>
                  <Trash2 className="size-4" /> Xoá
                </Button>
              )}
              <Button type="submit" disabled={save.isPending || loading || !folderId}>
                {save.isPending ? "Đang lưu…" : "Lưu"}
              </Button>
            </DialogFooter>
          )}
        </form>
      </DialogContent>

      <AlertDialog open={confirmDelete} onOpenChange={setConfirmDelete}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Xoá tài liệu {title}?</AlertDialogTitle>
            <AlertDialogDescription>Agent sẽ không tìm thấy nội dung này nữa. Không hoàn tác được.</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Huỷ</AlertDialogCancel>
            <AlertDialogAction disabled={remove.isPending} onClick={() => remove.mutate()}>
              Xoá
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Dialog>
  );
}
