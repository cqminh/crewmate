import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { Link, useLocation, useMatchRoute, useNavigate, useParams, type LinkProps } from "@tanstack/react-router";
import {
  Bot,
  BookOpen,
  Check,
  ChevronsUpDown,
  Circle,
  LayoutDashboard,
  LayoutGrid,
  LogOut,
  MapPin,
  Package,
  Plus,
  ScrollText,
  Settings,
  Shield,
  ShoppingCart,
  Sparkles,
  Store,
  UserCog,
  Users,
  type LucideIcon,
} from "lucide-react";
import { api, ensureOk } from "@/api/client";
import { Avatar, AvatarFallback } from "@/components/ui/avatar";
import { Badge } from "@/components/ui/badge";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarInset,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarProvider,
  SidebarRail,
  SidebarTrigger,
} from "@/components/ui/sidebar";
import { meQuery } from "@/lib/auth";
import { chainQuery, chainsQuery, type ChainDetail } from "@/lib/org";

type NavItem = {
  label: string;
  icon: LucideIcon;
  link: LinkProps;
  exact?: boolean;
  /** Trang khác cũng tính là mục này đang mở (vd Tri thức nằm trong mục Agent). */
  also?: LinkProps[];
};
type NavGroup = { label?: string; items: NavItem[] };

/** Menu đã có màn hình riêng. Menu khác → trang "đang xây dựng" (`/c/$chainId/$`). */
const PAGES = {
  settings: "/c/$chainId/settings",
  agents: "/c/$chainId/agents",
  team: "/c/$chainId/team",
  apps: "/c/$chainId/apps",
  knowledge: "/c/$chainId/knowledge",
  branches: "/c/$chainId/branches",
} as const;

/** Menu của app lõi: xếp vào nhóm "Quản lý", menu app nghiệp vụ vào nhóm "Kinh doanh". */
const CORE_MENUS = new Set(["branches", "team", "agents", "knowledge", "apps", "settings"]);

const ICONS: Record<string, LucideIcon> = {
  branches: MapPin,
  team: Users,
  agents: Bot,
  knowledge: BookOpen,
  apps: LayoutGrid,
  settings: Settings,
  products: Package,
  orders: ShoppingCart,
};

function chainNav(chain: ChainDetail): NavGroup[] {
  const chainId = chain.id;
  const item = (key: string, label: string): NavItem => {
    const page = PAGES[key as keyof typeof PAGES];
    return {
      label,
      icon: ICONS[key] ?? Circle,
      link: page ? { to: page, params: { chainId } } : { to: "/c/$chainId/$", params: { chainId, _splat: key } },
    };
  };
  const business = chain.menus.filter((m) => !CORE_MENUS.has(m.key)).map((m) => item(m.key, m.label));
  const core: NavItem[] = [];
  for (const m of chain.menus.filter((m) => CORE_MENUS.has(m.key))) {
    // Agent + Tri thức = 1 mục "Agent" (2 tab trong trang); quyền 2 menu vẫn tách.
    if (m.key === "knowledge" || m.key === "agents") {
      if (core.some((i) => i.label === "Agent")) continue;
      const hasAgents = chain.menus.some((x) => x.key === "agents");
      const hasKnowledge = chain.menus.some((x) => x.key === "knowledge");
      core.push({
        ...item(hasAgents ? "agents" : "knowledge", "Agent"),
        icon: Bot,
        also: hasAgents && hasKnowledge ? [{ to: PAGES.knowledge, params: { chainId } }] : undefined,
      });
      continue;
    }
    core.push(item(m.key, m.label));
  }
  return [
    {
      items: [
        { label: "Tổng quan", icon: LayoutDashboard, link: { to: "/c/$chainId", params: { chainId } }, exact: true },
        ...business,
      ],
    },
    ...(core.length ? [{ label: "Quản lý", items: core }] : []),
  ];
}

const ADMIN_NAV: NavGroup[] = [
  {
    label: "Quản trị hệ thống",
    items: [
      { label: "Người dùng", icon: UserCog, link: { to: "/admin/users" } },
      { label: "Doanh nghiệp", icon: Store, link: { to: "/admin/chains" } },
      { label: "Quản trị AI", icon: Sparkles, link: { to: "/admin/ai" } },
      { label: "Nhật ký admin", icon: ScrollText, link: { to: "/admin/audit" } },
    ],
  },
];

const HOME_NAV: NavGroup[] = [
  { items: [{ label: "Doanh nghiệp của tôi", icon: Store, link: { to: "/", search: { pick: true } }, exact: true }] },
];

function initials(name: string) {
  const parts = name.trim().split(/\s+/);
  return ((parts.at(-1)?.[0] ?? "") + (parts.length > 1 ? (parts[0]?.[0] ?? "") : "")).toUpperCase() || "?";
}

/** Khung sau đăng nhập: thanh bên (đổi chuỗi, menu theo app đang bật, tài khoản) + nội dung. */
export function AppShell({ children }: { children: React.ReactNode }) {
  const { chainId } = useParams({ strict: false });
  const { pathname } = useLocation();
  const chain = useQuery({ ...chainQuery(chainId ?? ""), enabled: !!chainId });
  const inAdmin = pathname === "/admin" || pathname.startsWith("/admin/");

  const nav = inAdmin ? ADMIN_NAV : chainId && chain.data ? chainNav(chain.data) : HOME_NAV;

  return (
    <SidebarProvider>
      <Sidebar collapsible="icon">
        <SidebarHeader>
          <SidebarMenu>
            <SidebarMenuItem>
              <ChainSwitcher current={chainId && !inAdmin ? chain.data : undefined} />
            </SidebarMenuItem>
          </SidebarMenu>
        </SidebarHeader>
        <SidebarContent>
          {nav.map((group, i) => (
            <SidebarGroup key={i}>
              {group.label && <SidebarGroupLabel>{group.label}</SidebarGroupLabel>}
              <SidebarMenu>
                {group.items.map((item) => (
                  <SidebarMenuItem key={item.label}>
                    <NavButton item={item} />
                  </SidebarMenuItem>
                ))}
              </SidebarMenu>
            </SidebarGroup>
          ))}
        </SidebarContent>
        <SidebarFooter>
          <SidebarMenu>
            <SidebarMenuItem>
              <UserMenu />
            </SidebarMenuItem>
          </SidebarMenu>
        </SidebarFooter>
        <SidebarRail />
      </Sidebar>
      <SidebarInset>
        <header className="sticky top-0 z-10 flex h-14 shrink-0 items-center gap-2 border-b bg-background/95 px-4 backdrop-blur">
          <SidebarTrigger className="-ml-1" />
          <span className="truncate text-sm text-muted-foreground">
            {inAdmin ? "Quản trị hệ thống" : (chain.data?.name ?? "Crewmate")}
          </span>
          {chain.data?.status === "locked" && !inAdmin && (
            <Badge variant="destructive" className="ml-1">
              Đang khoá
            </Badge>
          )}
        </header>
        <div className="mx-auto w-full max-w-6xl flex-1 p-4 md:p-6">{children}</div>
      </SidebarInset>
    </SidebarProvider>
  );
}

function NavButton({ item }: { item: NavItem }) {
  const matchRoute = useMatchRoute();
  const isActive = [item.link, ...(item.also ?? [])].some(
    (link) => !!matchRoute({ ...link, fuzzy: !item.exact } as Parameters<typeof matchRoute>[0]),
  );
  return (
    <SidebarMenuButton render={<Link {...item.link} />} isActive={isActive} tooltip={item.label}>
      <item.icon />
      <span>{item.label}</span>
    </SidebarMenuButton>
  );
}

function ChainSwitcher({ current }: { current?: ChainDetail }) {
  const chains = useQuery(chainsQuery);
  const navigate = useNavigate();
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<SidebarMenuButton size="lg" />}>
        <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-primary text-primary-foreground">
          <Store className="size-4" />
        </span>
        <span className="grid flex-1 text-left leading-tight">
          <span className="truncate font-semibold">{current?.name ?? "Crewmate"}</span>
          <span className="truncate text-xs text-muted-foreground">
            {current ? (current.me.is_owner ? "Chủ" : "Thành viên") : "Chọn doanh nghiệp"}
          </span>
        </span>
        <ChevronsUpDown className="ml-auto size-4" />
      </DropdownMenuTrigger>
      <DropdownMenuContent className="min-w-60" align="start">
        <DropdownMenuGroup>
          <DropdownMenuLabel>Doanh nghiệp của bạn</DropdownMenuLabel>
          {chains.data?.map((c) => (
            <DropdownMenuItem key={c.id} onClick={() => navigate({ to: "/c/$chainId", params: { chainId: c.id } })}>
              <Store />
              <span className="flex-1 truncate">{c.name}</span>
              {c.status === "locked" && <span className="text-xs text-destructive">khoá</span>}
              {c.id === current?.id && <Check />}
            </DropdownMenuItem>
          ))}
        </DropdownMenuGroup>
        <DropdownMenuSeparator />
        <DropdownMenuItem onClick={() => navigate({ to: "/chains/new" })}>
          <Plus />
          Tạo doanh nghiệp mới
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function UserMenu() {
  const { data: me } = useSuspenseQuery(meQuery);
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const logout = useMutation({
    mutationFn: async () => ensureOk(await api.POST("/api/auth/logout")),
    onSettled: () => {
      queryClient.clear();
      navigate({ to: "/login" });
    },
  });
  if (!me) return null;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<SidebarMenuButton size="lg" />}>
        <Avatar className="size-8 rounded-lg">
          <AvatarFallback className="rounded-lg">{initials(me.name)}</AvatarFallback>
        </Avatar>
        <span className="grid flex-1 text-left leading-tight">
          <span className="truncate font-medium">{me.name}</span>
          <span className="truncate text-xs text-muted-foreground">{me.email}</span>
        </span>
        <ChevronsUpDown className="ml-auto size-4" />
      </DropdownMenuTrigger>
      <DropdownMenuContent className="min-w-56" side="top" align="start">
        <DropdownMenuItem onClick={() => navigate({ to: "/account" })}>
          <UserCog />
          Tài khoản
        </DropdownMenuItem>
        {me.system_role === "admin" && (
          <DropdownMenuItem onClick={() => navigate({ to: "/admin/users" })}>
            <Shield />
            Quản trị hệ thống
          </DropdownMenuItem>
        )}
        <DropdownMenuSeparator />
        <DropdownMenuItem variant="destructive" disabled={logout.isPending} onClick={() => logout.mutate()}>
          <LogOut />
          Đăng xuất
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
