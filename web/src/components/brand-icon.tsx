import { Store } from "lucide-react";
import {
  siFacebook,
  siInstagram,
  siTelegram,
  siThreads,
  siTiktok,
  siWhatsapp,
  siYoutube,
  siZalo,
  type SimpleIcon,
} from "simple-icons";
import { cn } from "@/lib/utils";

/** Logo nền tảng (simple-icons, CC0) trên nền màu thương hiệu. Chỉ dùng để chỉ nền tảng, không sửa hình logo. */
const ICONS: Record<string, SimpleIcon> = {
  facebook: siFacebook,
  instagram: siInstagram,
  tiktok: siTiktok,
  threads: siThreads,
  youtube: siYoutube,
  whatsapp: siWhatsapp,
  telegram: siTelegram,
  zalo: siZalo,
};

/** Nền tảng không có trong simple-icons → biểu tượng chung + màu riêng. */
const FALLBACK: Record<string, string> = { googlebusiness: "#4285F4" };

export function BrandIcon({ platform, className }: { platform: string; className?: string }) {
  const icon = ICONS[platform];
  const box = cn("flex size-10 shrink-0 items-center justify-center rounded-xl text-white", className);
  if (!icon) {
    return (
      <span className={box} style={{ backgroundColor: FALLBACK[platform] ?? "var(--muted-foreground)" }} aria-hidden>
        <Store className="size-5" />
      </span>
    );
  }
  return (
    <span className={box} style={{ backgroundColor: `#${icon.hex}` }} aria-hidden>
      <svg role="img" viewBox="0 0 24 24" className="size-5 fill-current">
        <path d={icon.path} />
      </svg>
    </span>
  );
}
