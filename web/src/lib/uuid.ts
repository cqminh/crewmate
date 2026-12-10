/**
 * UUID v4 cho id do web sinh (idempotency…). `crypto.randomUUID` chỉ có trên https / localhost; mở qua IP trong LAN
 * (http://<IP>:5173) thì không có → tự tạo từ `crypto.getRandomValues` (có ở mọi nơi). Đừng gọi thẳng
 * `crypto.randomUUID()`: trang sẽ sập khi mở qua IP.
 */
export function newUuid(): string {
  if (typeof crypto.randomUUID === "function") return crypto.randomUUID();
  const b = crypto.getRandomValues(new Uint8Array(16));
  b[6] = (b[6]! & 0x0f) | 0x40;
  b[8] = (b[8]! & 0x3f) | 0x80;
  const h = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}
