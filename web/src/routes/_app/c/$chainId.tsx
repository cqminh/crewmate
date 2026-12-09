import { useQuery, useSuspenseQuery } from "@tanstack/react-query";
import { Link, Outlet, createFileRoute, type ErrorComponentProps } from "@tanstack/react-router";
import { Check, ChevronsUpDown, LayoutDashboard, Plus } from "lucide-react";
import { ApiError } from "@/api/client";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { chainQuery, chainsQuery, lastChain } from "@/lib/org";

/** Khung trong 1 chuỗi. Chuỗi nằm trên URL (không lưu trong phiên) → mở 2 tab 2 chuỗi được. */
export const Route = createFileRoute("/_app/c/$chainId")({
  loader: async ({ context, params }) => {
    await context.queryClient.ensureQueryData(chainQuery(params.chainId));
    lastChain.set(params.chainId);
  },
  component: ChainLayout,
  errorComponent: ChainError,
});

function ChainLayout() {
  const { chainId } = Route.useParams();
  const { data: chain } = useSuspenseQuery(chainQuery(chainId));

  return (
    <div className="grid gap-6 md:grid-cols-[14rem_1fr]">
      <aside className="space-y-4">
        <ChainSwitcher current={chain.name} chainId={chainId} />
        <nav className="grid gap-1 text-sm">
          <NavLink to="/c/$chainId" params={{ chainId }} exact>
            <LayoutDashboard className="size-4" /> Tổng quan
          </NavLink>
          {chain.menus.map((m) => {
            const to = PAGES[m.key];
            return to ? (
              <NavLink key={m.key} to={to} params={{ chainId }}>
                {m.label}
              </NavLink>
            ) : (
              <NavLink key={m.key} to="/c/$chainId/$" params={{ chainId, _splat: m.key }}>
                {m.label}
              </NavLink>
            );
          })}
        </nav>
      </aside>
      <section className="min-w-0">
        <Outlet />
      </section>
    </div>
  );
}

/** Menu đã có màn hình riêng. Menu khác → trang "đang xây dựng". */
const PAGES: Record<
  string,
  | "/c/$chainId/settings"
  | "/c/$chainId/team"
  | "/c/$chainId/apps"
  | "/c/$chainId/knowledge"
  | "/c/$chainId/agents"
> = {
  settings: "/c/$chainId/settings",
  agents: "/c/$chainId/agents",
  team: "/c/$chainId/team",
  apps: "/c/$chainId/apps",
  knowledge: "/c/$chainId/knowledge",
};

function NavLink(props: {
  to:
    | "/c/$chainId"
    | "/c/$chainId/settings"
    | "/c/$chainId/team"
    | "/c/$chainId/apps"
    | "/c/$chainId/knowledge"
    | "/c/$chainId/agents"
    | "/c/$chainId/$";
  params: { chainId: string; _splat?: string };
  exact?: boolean;
  children: React.ReactNode;
}) {
  return (
    <Link
      to={props.to}
      params={props.params}
      activeOptions={{ exact: props.exact }}
      className="flex items-center gap-2 rounded-md px-3 py-2 text-muted-foreground hover:bg-muted hover:text-foreground"
      activeProps={{ className: "bg-muted font-medium text-foreground" }}
    >
      {props.children}
    </Link>
  );
}

function ChainSwitcher(props: { current: string; chainId: string }) {
  const chains = useQuery(chainsQuery);
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="outline" className="w-full justify-between">
          <span className="truncate">{props.current}</span>
          <ChevronsUpDown className="opacity-50" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-64">
        <DropdownMenuLabel>Chuỗi của bạn</DropdownMenuLabel>
        {chains.data?.map((c) => (
          <DropdownMenuItem key={c.id} asChild>
            <Link to="/c/$chainId" params={{ chainId: c.id }}>
              <span className="flex-1 truncate">{c.name}</span>
              {c.status === "locked" && <span className="text-xs text-destructive">khoá</span>}
              {c.id === props.chainId && <Check className="size-4" />}
            </Link>
          </DropdownMenuItem>
        ))}
        <DropdownMenuSeparator />
        <DropdownMenuItem asChild>
          <Link to="/chains/new">
            <Plus className="size-4" /> Tạo chuỗi mới
          </Link>
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function ChainError({ error }: ErrorComponentProps) {
  const locked = error instanceof ApiError && error.status === 423;
  const missing = error instanceof ApiError && error.status === 404;
  return (
    <div className="mx-auto max-w-md space-y-3 py-12 text-center">
      <h1 className="text-xl font-semibold">
        {locked ? "Chuỗi đang bị khoá" : missing ? "Không tìm thấy chuỗi" : "Có lỗi xảy ra"}
      </h1>
      <p className="text-sm text-muted-foreground">
        {locked
          ? "Chuỗi này đang bị khoá. Vui lòng liên hệ hỗ trợ Crewmate."
          : missing
            ? "Chuỗi không tồn tại hoặc bạn không còn là thành viên."
            : error instanceof ApiError
              ? error.message
              : "Vui lòng tải lại trang."}
      </p>
      <Button asChild variant="outline">
        <Link to="/" search={{ pick: true }}>
          Chọn chuỗi khác
        </Link>
      </Button>
    </div>
  );
}
