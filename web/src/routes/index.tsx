import { useQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { api, unwrap } from "@/api/client";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";

export const Route = createFileRoute("/")({
  component: Home,
});

// Trang tạm cho bước dựng khung: kiểm web → server → Postgres thông suốt.
function Home() {
  const health = useQuery({
    queryKey: ["health"],
    queryFn: async () => unwrap(await api.GET("/api/health")),
  });

  return (
    <main className="grid min-h-svh place-items-center p-6">
      <Card className="w-full max-w-sm">
        <CardHeader>
          <CardTitle>Crewmate</CardTitle>
          <CardDescription>Khung dự án đang dựng.</CardDescription>
        </CardHeader>
        <CardContent className="text-sm">
          {health.isPending && "Đang kiểm tra server…"}
          {health.isError && <span className="text-destructive">{health.error.message}</span>}
          {health.data && (
            <span>
              Server + Postgres: <strong>{health.data.status}</strong> (v{health.data.version})
            </span>
          )}
        </CardContent>
      </Card>
    </main>
  );
}
