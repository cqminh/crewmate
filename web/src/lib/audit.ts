/** Tên tiếng Việt của các hành động trong nhật ký (`audit_log.action`). */
export const ACTION_LABEL: Record<string, string> = {
  "chain.create": "Tạo doanh nghiệp",
  "chain.update": "Sửa thông tin doanh nghiệp",
  "branch.create": "Thêm chi nhánh",
  "branch.update": "Sửa chi nhánh",
  "branch.close": "Đóng chi nhánh",
  "branch.reopen": "Mở lại chi nhánh",
  "app.install": "Cài / bật app",
  "app.disable": "Tắt app",
  "member.update": "Đổi quyền thành viên",
  "member.remove": "Gỡ thành viên",
  "invitation.create": "Mời nhân viên",
  "invitation.resend": "Gửi lại lời mời",
  "invitation.revoke": "Huỷ lời mời",
  "invitation.accept": "Nhận lời mời",
  "invitation.decline": "Từ chối lời mời",
  "role.create": "Tạo vai mẫu",
  "role.update": "Sửa vai mẫu",
  "role.delete": "Xoá vai mẫu",
  "knowledge.folder.create": "Tạo thư mục tri thức",
  "knowledge.folder.rename": "Đổi tên thư mục tri thức",
  "knowledge.folder.delete": "Xoá thư mục tri thức",
  "knowledge.doc.create": "Thêm tài liệu",
  "knowledge.doc.update": "Sửa tài liệu",
  "knowledge.doc.delete": "Xoá tài liệu",
  "agent.create": "Tạo agent",
  "agent.update": "Sửa agent",
  "agent.access": "Đổi quyền agent",
  "agent.enable": "Bật agent",
  "agent.pause": "Tạm dừng agent",
  "agent.delete": "Xoá agent",
  "agent.limit_reached": "Agent hết hạn mức",
  "chain.ai.provider.create": "Thêm nhà cung cấp AI riêng",
  "chain.ai.provider.update": "Sửa nhà cung cấp AI riêng",
  "chain.ai.provider.move": "Đổi thứ tự nhà cung cấp AI riêng",
  "chain.ai.provider.delete": "Xoá nhà cung cấp AI riêng",
  "chain.ai.key.add": "Thêm key AI riêng",
  "chain.ai.key.update": "Sửa / bật / tắt key AI riêng",
  "chain.ai.key.delete": "Xoá key AI riêng",
  "channel.key.add": "Thêm key Zernio",
  "channel.key.remove": "Gỡ key Zernio",
  "channel.connect": "Kết nối kênh",
  "channel.disconnect": "Ngắt kết nối kênh",
  "inbox.channel_agent": "Đổi agent trả lời của kênh",
  "post.create": "Đăng / hẹn giờ bài viết",
  "post.cancel": "Huỷ bài hẹn giờ",
  "admin.user.lock": "Khoá người dùng",
  "admin.user.unlock": "Mở khoá người dùng",
  "admin.chain.lock": "Khoá doanh nghiệp",
  "admin.chain.unlock": "Mở khoá doanh nghiệp",
  "admin.ai.update": "Sửa AI chung (bản cũ)",
  "admin.ai.settings.update": "Sửa cài đặt chung AI",
  "admin.ai.provider.create": "Thêm nhà cung cấp AI",
  "admin.ai.provider.update": "Sửa nhà cung cấp AI",
  "admin.ai.provider.move": "Đổi thứ tự nhà cung cấp AI",
  "admin.ai.provider.delete": "Xoá nhà cung cấp AI",
  "admin.ai.key.add": "Thêm API key",
  "admin.ai.key.update": "Sửa / bật / tắt API key",
  "admin.ai.key.delete": "Xoá API key",
  "admin.grant": "Cấp quyền admin (CLI)",
  "admin.revoke": "Thu quyền admin (CLI)",
};

/** Mã hành động trong nhật ký admin, kèm giải thích (popup "Mã hành động" ở trang Nhật ký admin). */
export const ADMIN_ACTIONS: { group: string; items: { code: string; hint: string }[] }[] = [
  {
    group: "Người dùng",
    items: [
      { code: "admin.user.lock", hint: "Khoá tài khoản: đăng xuất mọi thiết bị ngay, không đăng nhập được nữa." },
      { code: "admin.user.unlock", hint: "Mở khoá tài khoản đã khoá." },
    ],
  },
  {
    group: "Doanh nghiệp",
    items: [
      {
        code: "admin.chain.lock",
        hint: "Khoá doanh nghiệp: không ai vào được, agent dừng. Chủ doanh nghiệp thấy việc này.",
      },
      { code: "admin.chain.unlock", hint: "Mở khoá doanh nghiệp." },
    ],
  },
  {
    group: "AI của hệ thống",
    items: [
      { code: "admin.ai.settings.update", hint: "Đổi công tắc bật AI, hạn mức lượt gọi / tháng hoặc prompt nền." },
      { code: "admin.ai.provider.create", hint: "Thêm nhà cung cấp AI (Ollama, OpenAI, Claude, Gemini…)." },
      { code: "admin.ai.provider.update", hint: "Đổi tên, địa chỉ API, model hoặc bật / tắt nhà cung cấp." },
      { code: "admin.ai.provider.move", hint: "Đổi thứ tự dùng (nhà cung cấp chính / dự phòng)." },
      { code: "admin.ai.provider.delete", hint: "Xoá nhà cung cấp cùng mọi key của nó." },
      { code: "admin.ai.key.add", hint: "Thêm API key cho 1 nhà cung cấp (nhật ký không ghi key)." },
      { code: "admin.ai.key.update", hint: "Đổi tên, bật hoặc tắt 1 API key." },
      { code: "admin.ai.key.delete", hint: "Xoá 1 API key." },
      { code: "admin.ai.update", hint: "Sửa AI chung theo cách cũ (trước khi có nhiều nhà cung cấp)." },
    ],
  },
  {
    group: "Quyền admin",
    items: [
      { code: "admin.grant", hint: "Cấp quyền admin bằng lệnh trên máy chủ (npm run admin -- grant)." },
      { code: "admin.revoke", hint: "Thu quyền admin bằng lệnh trên máy chủ (npm run admin -- revoke)." },
    ],
  },
];

export function actionLabel(action: string): string {
  return ACTION_LABEL[action] ?? action;
}

const KEY_LABEL: Record<string, string> = {
  name: "tên",
  title: "tiêu đề",
  email: "email",
  app: "app",
  enabled: "bật",
  model: "model",
  base_url: "địa chỉ API",
  monthly_limit: "hạn mức tháng",
  provider: "nhà cung cấp",
  key: "key",
  kind: "loại",
  display_name: "tên",
  autonomy: "tự chủ",
  daily_limit: "hạn mức ngày",
  persona: "nhân cách",
  knowledge_folder_ids: "tri thức",
  schedule: "giờ hoạt động",
  template: "mẫu",
  period: "kỳ",
  limit: "hạn mức",
  keys: "số key",
  position: "thứ tự",
  base_prompt_changed: "đổi prompt nền",
};

function show(v: unknown): string {
  if (v === null || v === undefined) return "—";
  if (typeof v === "boolean") return v ? "có" : "không";
  if (Array.isArray(v)) return v.map(show).join(", ");
  if (typeof v === "object") return JSON.stringify(v);
  return String(v);
}

/** Tóm tắt `changes` thành 1 dòng ngắn: `tên: A · model: x → y`. */
export function changesSummary(changes: unknown): string {
  if (!changes || typeof changes !== "object" || Array.isArray(changes)) return "";
  return Object.entries(changes as Record<string, unknown>)
    .map(([k, v]) => {
      const label = KEY_LABEL[k] ?? k;
      if (v && typeof v === "object" && !Array.isArray(v) && "from" in v && "to" in v) {
        const d = v as { from: unknown; to: unknown };
        return `${label}: ${show(d.from)} → ${show(d.to)}`;
      }
      return `${label}: ${show(v)}`;
    })
    .join(" · ");
}

export function formatDateTime(iso: string): string {
  return new Date(iso).toLocaleString("vi-VN", { dateStyle: "short", timeStyle: "short" });
}

export function formatNumber(n: number): string {
  return n.toLocaleString("vi-VN");
}
