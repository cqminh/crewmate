import { useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { Link, createFileRoute, useNavigate } from "@tanstack/react-router";
import { ChevronRight, Lock } from "lucide-react";
import { toast } from "sonner";
import { api, errorMessage, unwrap } from "@/api/client";
import { AccessFields, KnowledgePicker, OperationFields, PersonaFields } from "@/components/agent-form";
import { FormError, FormNotice } from "@/components/auth-layout";
import { PageHeader } from "@/components/page-header";
import { LoadingRows } from "@/components/states";
import { Stepper } from "@/components/stepper";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from "@/components/ui/breadcrumb";
import { Item, ItemActions, ItemContent, ItemDescription, ItemGroup, ItemTitle } from "@/components/ui/item";
import { Spinner } from "@/components/ui/spinner";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import {
  AUTONOMY_LABEL,
  type AgentAccessInput,
  type AgentSettingsInput,
  type AgentTemplate,
  agentTemplatesQuery,
  defaultPersona,
  minimalPermissions,
} from "@/lib/agents";
import { foldersQuery } from "@/lib/knowledge";
import { branchesQuery, chainQuery, membersQuery } from "@/lib/org";

export const Route = createFileRoute("/_app/c/$chainId/agents/new")({
  component: NewAgentPage,
});

const STEPS = ["Mẫu", "Nhân cách", "Tri thức", "Quyền", "Vận hành", "Nguồn việc"] as const;

function NewAgentPage() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  if (!chain.me.is_owner) {
    return <FormNotice message="Chỉ chủ doanh nghiệp tạo được agent." />;
  }
  return <Wizard chainId={chainId} />;
}

function Wizard({ chainId }: { chainId: string }) {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));
  const templates = useQuery(agentTemplatesQuery(chainId));
  const folders = useQuery(foldersQuery(chainId));
  const branches = useQuery(branchesQuery(chainId));
  const members = useQuery(membersQuery(chainId));

  const [step, setStep] = useState(0);
  const [template, setTemplate] = useState<AgentTemplate | null>(null);
  const [settings, setSettings] = useState<AgentSettingsInput>({
    display_name: "",
    persona: defaultPersona(),
    knowledge_folder_ids: [],
    autonomy: "draft",
    daily_limit: null,
    monthly_limit: null,
    schedule: null,
  });
  const [access, setAccess] = useState<AgentAccessInput>({
    all_branches: true,
    branch_ids: [],
    permissions: [],
    supervisor_id: null,
    autonomy_cap: "auto",
    daily_limit_cap: null,
    monthly_limit_cap: null,
  });

  const pick = (t: AgentTemplate) => {
    setTemplate(t);
    setSettings((s) => ({
      ...s,
      display_name: s.display_name || t.name,
      autonomy: t.default_autonomy,
      // Gán sẵn mọi thư mục tri thức (bỏ chọn được).
      knowledge_folder_ids: s.knowledge_folder_ids?.length
        ? s.knowledge_folder_ids
        : (folders.data ?? []).map((f) => f.id),
    }));
    setAccess((a) => ({ ...a, permissions: minimalPermissions(t) }));
    setStep(1);
  };

  const create = useMutation({
    mutationFn: async () =>
      unwrap(
        await api.POST("/api/chains/{chain_id}/agents", {
          params: { path: { chain_id: chainId } },
          body: {
            template_key: template!.key,
            settings: {
              ...settings,
              persona: { ...settings.persona, samples: (settings.persona.samples ?? []).filter((s) => s.trim()) },
            },
            access,
          },
        }),
      ),
    onSuccess: (agent) => {
      toast.success(`Đã tạo ${agent.display_name}. Chạy thử rồi bật agent.`);
      void queryClient.invalidateQueries({ queryKey: ["chains", chainId] });
      void navigate({ to: "/c/$chainId/agents/$agentId", params: { chainId, agentId: agent.id } });
    },
  });

  const canNext = step !== 1 || settings.display_name.trim().length > 0;

  return (
    <div className="mx-auto max-w-3xl space-y-6">
      <div className="space-y-3">
        <Breadcrumb>
          <BreadcrumbList>
            <BreadcrumbItem>
              <BreadcrumbLink render={<Link to="/c/$chainId/agents" params={{ chainId }} />}>Agent</BreadcrumbLink>
            </BreadcrumbItem>
            <BreadcrumbSeparator />
            <BreadcrumbItem>
              <BreadcrumbPage>Tạo agent</BreadcrumbPage>
            </BreadcrumbItem>
          </BreadcrumbList>
        </Breadcrumb>
        <PageHeader title="Tạo agent" />
      </div>

      <Stepper steps={STEPS} current={step} onPick={setStep} canPick={(i) => i === 0 || Boolean(template)} />

      <form
        className="space-y-6"
        onSubmit={(e) => {
          e.preventDefault();
          if (step < STEPS.length - 1) setStep(step + 1);
          else create.mutate();
        }}
      >
        <Card>
          <CardHeader>
            <CardTitle>{STEPS[step]}</CardTitle>
            <CardDescription>{STEP_HINT[step]}</CardDescription>
          </CardHeader>
          <CardContent>
            {step === 0 && (
              <ItemGroup className="gap-3">
                {templates.isPending && <LoadingRows rows={2} />}
                {templates.data?.map((t) => (
                  <Item
                    key={t.key}
                    variant="outline"
                    render={<button type="button" disabled={!t.app_enabled} onClick={() => pick(t)} />}
                    className={
                      template?.key === t.key
                        ? "border-primary text-left ring-1 ring-primary"
                        : "text-left hover:bg-muted/50 disabled:cursor-not-allowed disabled:opacity-60"
                    }
                  >
                    <ItemContent>
                      <ItemTitle>
                        {t.name}
                        <Badge variant="outline">{t.app_name}</Badge>
                      </ItemTitle>
                      <ItemDescription>{t.description}</ItemDescription>
                      <p className="text-xs text-muted-foreground">
                        Công cụ: {t.tools.map((x) => x.label).join(", ")} · Mặc định:{" "}
                        {AUTONOMY_LABEL[t.default_autonomy]}
                      </p>
                    </ItemContent>
                    <ItemActions>
                      {t.app_enabled ? (
                        <ChevronRight className="size-4 text-muted-foreground" />
                      ) : (
                        <Badge variant="secondary">
                          <Lock /> Cần bật app {t.app_name}
                        </Badge>
                      )}
                    </ItemActions>
                  </Item>
                ))}
              </ItemGroup>
            )}
            {step === 1 && <PersonaFields value={settings} onChange={setSettings} />}
            {step === 2 && (
              <KnowledgePicker
                folders={folders.data ?? []}
                value={settings.knowledge_folder_ids ?? []}
                onChange={(knowledge_folder_ids) => setSettings({ ...settings, knowledge_folder_ids })}
              />
            )}
            {step === 3 && (
              <AccessFields
                value={access}
                onChange={setAccess}
                branches={branches.data ?? []}
                menus={chain.menus}
                members={members.data ?? []}
                template={template ?? undefined}
              />
            )}
            {step === 4 && <OperationFields value={settings} onChange={setSettings} />}
            {step === 5 && (
              <div className="space-y-2 text-sm">
                <p>Doanh nghiệp chưa kết nối kênh nào (Facebook, Zalo…), nên agent hiện chỉ nhận việc từ Chạy thử.</p>
                <p className="text-muted-foreground">Khi có kênh, mỗi nguồn (vd 1 Page) chỉ do 1 agent phụ trách.</p>
                <p className="text-muted-foreground">
                  Agent tạo xong ở trạng thái <strong>tạm dừng</strong>: chạy thử trong trang agent rồi mới bật.
                </p>
              </div>
            )}
          </CardContent>
        </Card>

        <FormError message={create.isError ? errorMessage(create.error) : null} />
        <div className="flex gap-2">
          {step > 0 && (
            <Button type="button" variant="outline" onClick={() => setStep(step - 1)}>
              Quay lại
            </Button>
          )}
          {step > 0 && (
            <Button type="submit" disabled={!canNext || create.isPending}>
              {create.isPending && <Spinner />}
              {step < STEPS.length - 1 ? "Tiếp" : "Tạo agent"}
            </Button>
          )}
        </div>
      </form>
    </div>
  );
}

const STEP_HINT = [
  "Chọn việc agent sẽ làm. Chỉ có mẫu của các app đang bật.",
  "Tên, cách xưng hô, giọng văn, câu mẫu để agent viết giống cách bạn vẫn nhắn với khách.",
  "Thư mục tri thức agent được đọc. Agent chỉ trả lời theo tri thức có căn cứ.",
  "Agent được vào chi nhánh nào, menu nào. Đã gợi ý sẵn quyền tối thiểu cho công cụ của mẫu.",
  "Agent tự trả lời hay soạn nháp chờ duyệt, hạn mức, giờ hoạt động.",
  "Agent nhận việc từ đâu.",
];
