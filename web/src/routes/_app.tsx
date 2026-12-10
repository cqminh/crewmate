import { Outlet, createFileRoute, redirect } from "@tanstack/react-router";
import { AppShell } from "@/components/app-shell";
import { ReauthProvider } from "@/components/reauth";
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
  return (
    <AppShell>
      <ReauthProvider>
        <Outlet />
      </ReauthProvider>
    </AppShell>
  );
}
