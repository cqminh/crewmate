import { createLink } from "@tanstack/react-router";
import type { VariantProps } from "class-variance-authority";
import type { ComponentPropsWithRef } from "react";
import { buttonVariants } from "@/components/ui/button";
import { cn } from "@/lib/utils";

type AnchorProps = ComponentPropsWithRef<"a"> & VariantProps<typeof buttonVariants>;

function ButtonAnchor({ className, variant, size, ...props }: AnchorProps) {
  return <a data-slot="button" className={cn(buttonVariants({ variant, size }), className)} {...props} />;
}

/** Link của router mang kiểu Button (Base UI không có `asChild`). */
export const ButtonLink = createLink(ButtonAnchor);
