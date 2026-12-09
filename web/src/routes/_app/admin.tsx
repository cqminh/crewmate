import { Link, Outlet, createFileRoute, redirect } from "@tanstack/react-router";
import { meQuery } from "@/lib/auth";

/** Khu quản trị hệ thống: chỉ admin (server cũng trả 404 cho người khác). */
export const Route = createFileRoute("/_app/admin")({
  beforeLoad: async ({ context }) => {
    const me = await context.queryClient.ensureQueryData(meQuery);
    if (me?.system_role !== "admin") throw redirect({ to: "/" });
  },
  component: AdminLayout,
});

const TABS = [
  { to: "/admin/users", label: "Người dùng" },
  { to: "/admin/chains", label: "Chuỗi" },
  { to: "/admin/ai", label: "AI chung" },
  { to: "/admin/audit", label: "Nhật ký admin" },
] as const;

function AdminLayout() {
  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center gap-4 border-b pb-3">
        <h1 className="text-xl font-semibold tracking-tight">Quản trị</h1>
        <nav className="flex flex-wrap gap-1">
          {TABS.map((t) => (
            <Link
              key={t.to}
              to={t.to}
              className="rounded-md px-3 py-1.5 text-sm text-muted-foreground hover:bg-accent hover:text-foreground"
              activeProps={{ className: "bg-accent text-foreground" }}
            >
              {t.label}
            </Link>
          ))}
        </nav>
      </div>
      <Outlet />
    </div>
  );
}
