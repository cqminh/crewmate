import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { Link, useLocation, useMatchRoute, useNavigate, useParams, type LinkProps } from "@tanstack/react-router";
import {
  Bell,
  Bot,
  BookOpen,
  Check,
  ChevronRight,
  ChevronsUpDown,
  Circle,
  Inbox,
  LayoutDashboard,
  LayoutGrid,
  LogOut,
  MapPin,
  Package,
  Plug,
  Plus,
  ScrollText,
  Settings,
  Shield,
  Share2,
  ShoppingCart,
  Sparkles,
  Store,
  UserCog,
  Users,
  Warehouse,
  type LucideIcon,
  Megaphone,
  MessagesSquare,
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
  SidebarMenuBadge,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarMenuSub,
  SidebarMenuSubButton,
  SidebarMenuSubItem,
  SidebarProvider,
  SidebarRail,
  SidebarTrigger,
  useSidebar,
} from "@/components/ui/sidebar";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { meQuery } from "@/lib/auth";
import { chainQuery, chainsQuery, type ChainDetail } from "@/lib/org";
import { unreadQuery, useChainEvents } from "@/lib/threads";
import { ButtonLink } from "@/components/button-link";

type NavItem = {
  label: string;
  icon: LucideIcon;
  link: LinkProps;
  exact?: boolean;
  /** Trang khác cũng tính là mục này đang mở (vd Tri thức nằm trong mục Agent). */
  also?: LinkProps[];
  /** Số hiện ở cuối mục (vd tin chưa đọc). */
  badge?: number;
  /** Mục mẹ: bấm để sổ xuống các mục con (không có trang riêng). */
  children?: NavItem[];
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
  channels: "/c/$chainId/channels",
  conversations: "/c/$chainId/conversations",
  posts: "/c/$chainId/posts",
  products: "/c/$chainId/products",
  inventory: "/c/$chainId/inventory",
} as const;

/** Menu nằm trong mục mẹ "Mạng xã hội" (ngay dưới Hộp thư nội bộ), theo thứ tự này. */
const SOCIAL_MENUS = ["conversations", "posts"];

/** Menu của app lõi: xếp vào nhóm "Quản lý", menu app nghiệp vụ vào nhóm "Kinh doanh". */
const CORE_MENUS = new Set([
  "branches",
  "team",
  "agents",
  "knowledge",
  "channels",
  "apps",
  "settings",
  ...SOCIAL_MENUS,
]);

const ICONS: Record<string, LucideIcon> = {
  branches: MapPin,
  team: Users,
  agents: Bot,
  knowledge: BookOpen,
  channels: Plug,
  conversations: MessagesSquare,
  posts: Megaphone,
  apps: LayoutGrid,
  settings: Settings,
  products: Package,
  orders: ShoppingCart,
  inventory: Warehouse,
};

function chainNav(chain: ChainDetail, unread: number): NavGroup[] {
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
  const social = SOCIAL_MENUS.flatMap((key) => {
    const m = chain.menus.find((x) => x.key === key);
    return m ? [item(m.key, m.label)] : [];
  });
  const core: NavItem[] = [];
  for (const m of chain.menus.filter((m) => CORE_MENUS.has(m.key) && !SOCIAL_MENUS.includes(m.key))) {
    // Agent + Tri thức = 1 mục "Agent" (2 tab trong trang); quyền 2 menu vẫn tách.
    if (m.key === "knowledge" || m.key === "agents") {
      if (core.some((i) => i.label === "Agent")) continue;
      const hasAgents = chain.menus.some((x) => x.key === "agents");
      const hasKnowledge = chain.menus.some((x) => x.key === "knowledge");
      core.push({
        ...item(hasAgents ? "agents" : "knowledge", "Agent"),
        icon: Bot,
        also: [
          ...(hasAgents && hasKnowledge ? [{ to: PAGES.knowledge, params: { chainId } }] : []),
          { to: "/c/$chainId/ai-key", params: { chainId } },
        ],
      });
      continue;
    }
    core.push(item(m.key, m.label));
  }
  return [
    {
      items: [
        { label: "Tổng quan", icon: LayoutDashboard, link: { to: "/c/$chainId", params: { chainId } }, exact: true },
        {
          label: "Hộp thư nội bộ",
          icon: Inbox,
          link: { to: "/c/$chainId/inbox", params: { chainId } },
          badge: unread,
        },
        ...(social.length
          ? [{ label: "Mạng xã hội", icon: Share2, link: social[0]!.link, children: social } satisfies NavItem]
          : []),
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
  const activeChain = chainId && !inAdmin && chain.data ? chainId : undefined;
  useChainEvents(activeChain);
  const unread = useQuery({ ...unreadQuery(activeChain ?? ""), enabled: !!activeChain });
  const unreadCount = unread.data?.count ?? 0;

  const nav = inAdmin ? ADMIN_NAV : chainId && chain.data ? chainNav(chain.data, unreadCount) : HOME_NAV;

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
                {group.items.map((item) =>
                  item.children ? (
                    <NavParent key={item.label} item={item} />
                  ) : (
                    <SidebarMenuItem key={item.label}>
                      <NavButton item={item} />
                      <NavBadge count={item.badge} />
                    </SidebarMenuItem>
                  ),
                )}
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
          {activeChain && (
            <ButtonLink
              to="/c/$chainId/inbox"
              params={{ chainId: activeChain }}
              variant="ghost"
              size="icon"
              className="relative ml-auto"
              aria-label={unreadCount > 0 ? `Hộp thư nội bộ: ${unreadCount} chưa đọc` : "Hộp thư nội bộ"}
            >
              <Bell />
              {unreadCount > 0 && (
                <span className="absolute top-1 right-1 grid min-w-4 place-items-center rounded-full bg-destructive px-1 text-[10px] leading-4 font-medium text-white">
                  {unreadCount > 99 ? "99+" : unreadCount}
                </span>
              )}
            </ButtonLink>
          )}
        </header>
        <div className="mx-auto w-full max-w-6xl flex-1 p-4 md:p-6">{children}</div>
      </SidebarInset>
    </SidebarProvider>
  );
}

function useIsActive() {
  const matchRoute = useMatchRoute();
  return (item: NavItem) =>
    [item.link, ...(item.also ?? [])].some(
      (link) => !!matchRoute({ ...link, fuzzy: !item.exact } as Parameters<typeof matchRoute>[0]),
    );
}

/** Mục mẹ sổ xuống mục con. Tự mở khi đang ở trang con; thanh bên thu nhỏ → bấm thì mở rộng thanh bên. */
function NavParent({ item }: { item: NavItem }) {
  const isActive = useIsActive();
  const { state, setOpen: setSidebarOpen } = useSidebar();
  const childActive = (item.children ?? []).some(isActive);
  const [open, setOpen] = useState(childActive);
  useEffect(() => {
    if (childActive) setOpen(true);
  }, [childActive]);
  return (
    <Collapsible
      open={open}
      onOpenChange={(next) => {
        if (state === "collapsed") {
          setSidebarOpen(true);
          setOpen(true);
        } else setOpen(next);
      }}
      render={<SidebarMenuItem />}
    >
      <CollapsibleTrigger
        render={<SidebarMenuButton isActive={childActive && (state === "collapsed" || !open)} tooltip={item.label} />}
      >
        <item.icon />
        <span>{item.label}</span>
        <ChevronRight className={`ml-auto transition-transform ${open ? "rotate-90" : ""}`} />
      </CollapsibleTrigger>
      <CollapsibleContent>
        <SidebarMenuSub>
          {item.children!.map((child) => (
            <SidebarMenuSubItem key={child.label}>
              <SidebarMenuSubButton render={<Link {...child.link} />} isActive={isActive(child)}>
                <child.icon />
                <span>{child.label}</span>
              </SidebarMenuSubButton>
            </SidebarMenuSubItem>
          ))}
        </SidebarMenuSub>
      </CollapsibleContent>
    </Collapsible>
  );
}

function NavButton({ item }: { item: NavItem }) {
  const isActive = useIsActive()(item);
  return (
    <SidebarMenuButton render={<Link {...item.link} />} isActive={isActive} tooltip={item.label}>
      <item.icon />
      <span>{item.label}</span>
    </SidebarMenuButton>
  );
}

function NavBadge({ count }: { count?: number }) {
  if (!count) return null;
  return <SidebarMenuBadge>{count > 99 ? "99+" : count}</SidebarMenuBadge>;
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
