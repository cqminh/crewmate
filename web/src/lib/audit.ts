/** Tên tiếng Việt của các hành động trong nhật ký (`audit_log.action`). */
export const ACTION_LABEL: Record<string, string> = {
  "chain.create": "Tạo chuỗi",
  "chain.update": "Sửa thông tin chuỗi",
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
  "admin.user.lock": "Khoá người dùng",
  "admin.user.unlock": "Mở khoá người dùng",
  "admin.chain.lock": "Khoá chuỗi",
  "admin.chain.unlock": "Mở khoá chuỗi",
  "admin.ai.update": "Sửa AI chung",
  "admin.grant": "Cấp quyền admin (CLI)",
  "admin.revoke": "Thu quyền admin (CLI)",
};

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
  provider: "provider",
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
