import { Outlet, createFileRoute, redirect } from "@tanstack/react-router";
import { meQuery } from "@/lib/auth";

/** Khu quản trị hệ thống: chỉ admin (server cũng trả 404 cho người khác). Menu ở thanh bên (AppShell). */
export const Route = createFileRoute("/_app/admin")({
  beforeLoad: async ({ context }) => {
    const me = await context.queryClient.ensureQueryData(meQuery);
    if (me?.system_role !== "admin") throw redirect({ to: "/" });
  },
  component: Outlet,
});
