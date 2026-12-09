import type { ReactNode } from "react";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Label } from "@/components/ui/label";

/** Khung chung cho các màn ngoài (đăng nhập, đăng ký…). */
export function AuthLayout(props: { title: string; description?: ReactNode; children: ReactNode; footer?: ReactNode }) {
  return (
    <main className="grid min-h-svh place-items-center bg-muted/40 p-6">
      <div className="w-full max-w-sm space-y-4">
        <p className="text-center text-lg font-semibold tracking-tight">Crewmate</p>
        <Card>
          <CardHeader>
            <CardTitle>{props.title}</CardTitle>
            {props.description && <CardDescription>{props.description}</CardDescription>}
          </CardHeader>
          <CardContent>{props.children}</CardContent>
        </Card>
        {props.footer && <div className="text-center text-sm text-muted-foreground">{props.footer}</div>}
      </div>
    </main>
  );
}

export function Field(props: { id: string; label: string; children: ReactNode; hint?: ReactNode }) {
  return (
    <div className="grid gap-2">
      <Label htmlFor={props.id}>{props.label}</Label>
      {props.children}
      {props.hint && <p className="text-xs text-muted-foreground">{props.hint}</p>}
    </div>
  );
}

export function FormError(props: { message?: string | null }) {
  if (!props.message) return null;
  return (
    <p role="alert" className="rounded-md bg-destructive/10 px-3 py-2 text-sm text-destructive">
      {props.message}
    </p>
  );
}

export function FormNotice(props: { message?: string | null }) {
  if (!props.message) return null;
  return <p className="rounded-md bg-muted px-3 py-2 text-sm text-muted-foreground">{props.message}</p>;
}
