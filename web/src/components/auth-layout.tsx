import type { ReactNode } from "react";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { CircleAlert, Info, Store } from "lucide-react";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Field as UiField, FieldDescription, FieldLabel } from "@/components/ui/field";

/** Khung chung cho các màn ngoài (đăng nhập, đăng ký…). */
export function AuthLayout(props: { title: string; description?: ReactNode; children: ReactNode; footer?: ReactNode }) {
  return (
    <main className="grid min-h-svh place-items-center bg-muted/40 p-6">
      <div className="w-full max-w-sm space-y-4">
        <div className="flex items-center justify-center gap-2 text-lg font-semibold tracking-tight">
          <span className="flex size-8 items-center justify-center rounded-lg bg-primary text-primary-foreground">
            <Store className="size-4" />
          </span>
          Crewmate
        </div>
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
    <UiField>
      <FieldLabel htmlFor={props.id}>{props.label}</FieldLabel>
      {props.children}
      {props.hint && <FieldDescription>{props.hint}</FieldDescription>}
    </UiField>
  );
}

export function FormError(props: { message?: string | null }) {
  if (!props.message) return null;
  return (
    <Alert variant="destructive">
      <CircleAlert />
      <AlertDescription>{props.message}</AlertDescription>
    </Alert>
  );
}

export function FormNotice(props: { message?: string | null }) {
  if (!props.message) return null;
  return (
    <Alert>
      <Info />
      <AlertDescription>{props.message}</AlertDescription>
    </Alert>
  );
}
