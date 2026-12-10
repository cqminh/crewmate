import { useEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import {
  BookOpen,
  FileText,
  Folder as FolderIcon,
  FolderPlus,
  Pencil,
  Plus,
  Search,
  SearchX,
  Trash2,
  Upload,
} from "lucide-react";
import { toast } from "sonner";
import { api, errorMessage, unwrap } from "@/api/client";
import { Field, FormError } from "@/components/auth-layout";
import { ConfirmDialog } from "@/components/confirm-dialog";
import { PageHeader } from "@/components/page-header";
import { RowMenu } from "@/components/row-menu";
import { SimpleSelect } from "@/components/simple-select";
import { EmptyState, LoadingRows } from "@/components/states";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { DropdownMenuItem, DropdownMenuSeparator } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Item, ItemActions, ItemContent, ItemDescription, ItemGroup, ItemMedia, ItemTitle } from "@/components/ui/item";
import { Spinner } from "@/components/ui/spinner";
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
import { cn } from "@/lib/utils";

export const Route = createFileRoute("/_app/c/$chainId/knowledge")({
  component: KnowledgePage,
});

function KnowledgePage() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const menu = chain.menus.find((m) => m.key === "knowledge");
  if (!menu) return <FormError message="Bạn không có quyền xem Tri thức." />;
  const canEdit = menu.level === "edit";
  return (
    <div className="space-y-6">
      <PageHeader
        title="Tri thức"
        description="FAQ, chính sách, thông tin doanh nghiệp để agent tra cứu. Agent chỉ đọc các thư mục được gán cho nó."
      />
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
        <CardTitle>Tìm thử</CardTitle>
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
            {search.isPending ? <Spinner /> : <Search />} Tìm
          </Button>
        </form>
        <FormError message={search.isError ? errorMessage(search.error) : null} />
        {search.data && search.data.length === 0 && (
          <EmptyState
            icon={SearchX}
            className="border-0 p-4"
            title="Không tìm thấy đoạn nào"
            description='Agent sẽ trả lời "chưa có thông tin" và chuyển cho người.'
          />
        )}
        {search.data && search.data.length > 0 && (
          <ItemGroup className="gap-2">
            {search.data.map((h: SearchHit, i) => (
              <Item key={`${h.doc_id}-${h.chunk_no}`} variant="outline" size="sm">
                <ItemMedia variant="icon">{i + 1}</ItemMedia>
                <ItemContent>
                  <ItemTitle>
                    {h.heading}
                    <Badge variant="secondary">{KIND_LABEL[h.kind]}</Badge>
                  </ItemTitle>
                  <ItemDescription className="line-clamp-4 whitespace-pre-line">{h.content}</ItemDescription>
                </ItemContent>
              </Item>
            ))}
          </ItemGroup>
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
    onSuccess: async (_, f) => {
      toast.success(`Đã xoá thư mục ${f.name}`);
      setSelected(null);
      await queryClient.invalidateQueries({ queryKey: ["chains", chainId, "knowledge"] });
    },
    onError: (err) => toast.error(errorMessage(err)),
  });

  return (
    <div className="grid items-start gap-6 md:grid-cols-[15rem_1fr]">
      <nav className="space-y-1 text-sm" aria-label="Thư mục">
        <p className="px-3 pb-1 text-xs font-medium text-muted-foreground">Thư mục</p>
        <FolderButton active={selected === null} onClick={() => setSelected(null)}>
          <BookOpen className="size-4" />
          Tất cả tài liệu
        </FolderButton>
        {folders.data?.map((f) => (
          <FolderButton key={f.id} active={selected === f.id} onClick={() => setSelected(f.id)}>
            <FolderIcon className="size-4" />
            <span className="flex-1 truncate">{f.name}</span>
            <span className="text-xs text-muted-foreground">{f.doc_count}</span>
          </FolderButton>
        ))}
        {canEdit && (
          <Button
            variant="ghost"
            size="sm"
            className="w-full justify-start text-muted-foreground"
            onClick={() => setFolderDialog({ folder: null })}
          >
            <FolderPlus /> Thư mục mới
          </Button>
        )}
      </nav>

      <Card>
        <CardHeader>
          <CardTitle>{current?.name ?? "Tất cả tài liệu"}</CardTitle>
          <CardDescription>{docs.data ? `${docs.data.length} tài liệu` : " "}</CardDescription>
          {canEdit && (
            <CardAction className="flex items-center gap-1">
              {(folders.data?.length ?? 0) > 0 && (
                <Button size="sm" onClick={() => setDocDialog({ docId: null })}>
                  <Plus /> Tài liệu
                </Button>
              )}
              {current && (
                <RowMenu label={`Thao tác với thư mục ${current.name}`}>
                  <DropdownMenuItem onClick={() => setFolderDialog({ folder: current })}>
                    <Pencil /> Đổi tên thư mục
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem variant="destructive" onClick={() => setDeletingFolder(current)}>
                    <Trash2 /> Xoá thư mục
                  </DropdownMenuItem>
                </RowMenu>
              )}
            </CardAction>
          )}
        </CardHeader>
        <CardContent className="space-y-3">
          {docs.isPending && <LoadingRows />}
          {docs.data?.length === 0 && (
            <EmptyState
              icon={FileText}
              title={(folders.data?.length ?? 0) === 0 ? "Chưa có thư mục nào" : "Chưa có tài liệu"}
              description={
                canEdit
                  ? (folders.data?.length ?? 0) === 0
                    ? "Tạo thư mục trước (vd Hỏi đáp, Chính sách), rồi thêm tài liệu."
                    : "Thêm câu hỏi thường gặp, chính sách giao hàng / đổi trả, giới thiệu doanh nghiệp…"
                  : undefined
              }
              action={
                canEdit &&
                ((folders.data?.length ?? 0) === 0 ? (
                  <Button variant="outline" onClick={() => setFolderDialog({ folder: null })}>
                    <FolderPlus /> Thư mục mới
                  </Button>
                ) : (
                  <Button variant="outline" onClick={() => setDocDialog({ docId: null })}>
                    <Plus /> Tài liệu
                  </Button>
                ))
              }
            />
          )}
          {!!docs.data?.length && (
            <ItemGroup>
              {docs.data.map((d: DocSummary) => (
                <Item
                  key={d.id}
                  size="sm"
                  render={<button type="button" onClick={() => setDocDialog({ docId: d.id })} />}
                  className="text-left hover:bg-muted/50"
                >
                  <ItemMedia variant="icon">
                    <FileText />
                  </ItemMedia>
                  <ItemContent>
                    <ItemTitle>
                      {d.title}
                      <Badge variant="secondary">{KIND_LABEL[d.kind]}</Badge>
                    </ItemTitle>
                    <ItemDescription>
                      {d.chars.toLocaleString("vi-VN")} ký tự · {d.updated_by_name} sửa{" "}
                      {new Date(d.updated_at).toLocaleString("vi-VN")}
                      {selected === null && ` · ${folders.data?.find((f) => f.id === d.folder_id)?.name ?? ""}`}
                    </ItemDescription>
                  </ItemContent>
                  <ItemActions />
                </Item>
              ))}
            </ItemGroup>
          )}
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

      <ConfirmDialog
        open={deletingFolder !== null}
        title={`Xoá thư mục ${deletingFolder?.name ?? ""}?`}
        description="Chỉ xoá được thư mục trống. Còn tài liệu thì chuyển sang thư mục khác hoặc xoá tài liệu trước."
        confirmLabel="Xoá"
        destructive
        onCancel={() => setDeletingFolder(null)}
        onConfirm={() => {
          if (deletingFolder) deleteFolder.mutate(deletingFolder);
          setDeletingFolder(null);
        }}
      />
    </div>
  );
}

function FolderButton(props: { active: boolean; onClick: () => void; children: React.ReactNode }) {
  return (
    <button
      type="button"
      onClick={props.onClick}
      className={cn(
        "flex w-full items-center gap-2 rounded-md px-3 py-2 text-left text-muted-foreground hover:bg-muted hover:text-foreground [&_svg]:shrink-0",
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
      toast.success(props.folder ? "Đã đổi tên thư mục" : "Đã tạo thư mục");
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
            <Input
              id="folder-name"
              required
              autoFocus
              maxLength={100}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          </Field>
          <FormError message={save.isError ? errorMessage(save.error) : null} />
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => props.onClose()}>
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
  const fileInput = useRef<HTMLInputElement>(null);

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
        unwrap(
          await api.POST("/api/chains/{chain_id}/knowledge/docs", { params: { path: { chain_id: chainId } }, body }),
        );
    },
    onSuccess: async () => {
      toast.success("Đã lưu tài liệu");
      await done();
    },
  });
  const remove = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.DELETE("/api/chains/{chain_id}/knowledge/docs/{doc_id}", {
          params: { path: { chain_id: chainId, doc_id: docId! } },
        }),
      ),
    onSuccess: async () => {
      toast.success("Đã xoá tài liệu");
      await done();
    },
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
            <LoadingRows rows={4} />
          ) : (
            <fieldset disabled={readOnly} className="grid gap-4">
              <div className="grid gap-4 sm:grid-cols-[1fr_10rem_12rem]">
                <Field id="doc-title" label="Tiêu đề">
                  <Input
                    id="doc-title"
                    required
                    maxLength={200}
                    value={title}
                    onChange={(e) => setTitle(e.target.value)}
                  />
                </Field>
                <Field id="doc-kind" label="Loại">
                  <SimpleSelect
                    id="doc-kind"
                    disabled={readOnly}
                    value={kind}
                    onChange={setKind}
                    options={(Object.keys(KIND_LABEL) as DocKind[]).map((k) => ({ value: k, label: KIND_LABEL[k] }))}
                  />
                </Field>
                <Field id="doc-folder" label="Thư mục">
                  <SimpleSelect
                    id="doc-folder"
                    disabled={readOnly}
                    value={folderId}
                    onChange={setFolderId}
                    options={props.folders.map((f) => ({ value: f.id, label: f.name }))}
                  />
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
                  placeholder={
                    "# Giao hàng\nGiao nội thành trong 2 giờ, phí 30.000đ.\n\n# Đổi trả\nHoa héo trong 24 giờ đầu được đổi bó mới."
                  }
                  value={content}
                  onChange={(e) => setContent(e.target.value)}
                />
              </Field>
              {!readOnly && (
                <div>
                  <Button type="button" variant="outline" size="sm" onClick={() => fileInput.current?.click()}>
                    <Upload /> Lấy nội dung từ file .txt / .md
                  </Button>
                  <input
                    ref={fileInput}
                    type="file"
                    accept=".txt,.md,text/plain,text/markdown"
                    className="hidden"
                    onChange={(e) => {
                      void loadFile(e.target.files?.[0]);
                      e.target.value = "";
                    }}
                  />
                </div>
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
                <Button
                  type="button"
                  variant="destructive"
                  className="sm:mr-auto"
                  onClick={() => setConfirmDelete(true)}
                >
                  <Trash2 /> Xoá
                </Button>
              )}
              <Button type="submit" disabled={save.isPending || loading || !folderId}>
                {save.isPending && <Spinner />} Lưu
              </Button>
            </DialogFooter>
          )}
        </form>
      </DialogContent>

      <ConfirmDialog
        open={confirmDelete}
        title={`Xoá tài liệu ${title}?`}
        description="Agent sẽ không tìm thấy nội dung này nữa. Không hoàn tác được."
        confirmLabel="Xoá"
        destructive
        onCancel={() => setConfirmDelete(false)}
        onConfirm={() => {
          setConfirmDelete(false);
          remove.mutate();
        }}
      />
    </Dialog>
  );
}
