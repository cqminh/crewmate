import { createFileRoute, redirect } from "@tanstack/react-router";

export const Route = createFileRoute("/_app/admin/ai/")({
  beforeLoad: () => {
    throw redirect({ to: "/admin/ai/usage" });
  },
});
