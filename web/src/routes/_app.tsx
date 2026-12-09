import { useMutation, useQueryClient, useSuspenseQuery } from "@tanstack/react-query";
import { Link, Outlet, createFileRoute, redirect, useNavigate } from "@tanstack/react-router";
import { api, ensureOk } from "@/api/client";
import { ReauthProvider } from "@/components/reauth";
import { Button } from "@/components/ui/button";
import { meQuery } from "@/lib/auth";

/** Khung cho mọi trang cần đăng nhập. */
export const Route = createFileRoute("/_app")({
  beforeLoad: async ({ context, location }) => {
    const me = await context.queryClient.ensureQueryData(meQuery);
    if (!me) throw redirect({ to: "/login", search: { redirect: location.href } });
  },
  component: AppLayout,
});

function AppLayout() {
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

  return (
    <div className="min-h-svh">
      <header className="border-b">
        <div className="mx-auto flex h-14 max-w-6xl items-center gap-4 px-4">
          <Link to="/" search={{ pick: true }} className="font-semibold tracking-tight">
            Crewmate
          </Link>
          <div className="ml-auto flex items-center gap-2">
            {me?.system_role === "admin" && (
              <Link
                to="/admin"
                className="text-sm text-muted-foreground hover:text-foreground"
                activeProps={{ className: "text-foreground" }}
              >
                Quản trị
              </Link>
            )}
            <Link
              to="/account"
              className="text-sm text-muted-foreground hover:text-foreground"
              activeProps={{ className: "text-foreground" }}
            >
              {me?.name ?? "Tài khoản"}
            </Link>
            <Button variant="ghost" size="sm" disabled={logout.isPending} onClick={() => logout.mutate()}>
              Đăng xuất
            </Button>
          </div>
        </div>
      </header>
      <main className="mx-auto max-w-6xl p-4 md:p-6">
        <ReauthProvider>
          <Outlet />
        </ReauthProvider>
      </main>
    </div>
  );
}
