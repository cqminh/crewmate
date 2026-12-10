# Crewmate

Nền tảng AI vận hành cho tiệm nhỏ, dùng được cho nhiều ngách (bán hàng, tiệm hoa, spa, garage, trung tâm, gym…). Gồm 1 core chung và các app (module) cài theo ngách; đội ngũ của tiệm gồm cả nhân viên người lẫn agent AI.

Định hướng, lộ trình, đặc tả nằm ở `../docs/` (đặc tả core: `../docs/09-core.md`). Quyết định đã chốt xem trong `CLAUDE.md`.

## Cần có
- Rust (stable, edition 2024)
- Node.js ≥ 22
- Docker Desktop (Postgres 17 chạy trong docker, cổng 5434)

## Chạy dev
```
npm run dev
```
Lần đầu tự tạo `.env` từ `.env.example` và cài thư viện web. Lệnh này bật Postgres → chạy server Rust (http://127.0.0.1:4100) + web Vite (http://localhost:5173, gọi `/api` qua proxy). Sửa code Rust thì Ctrl+C rồi chạy lại; web tự nạp lại.

## Email khi dev
`.env` mặc định có `DEV_EMAIL_CODE=123456`: mọi mã xác nhận là **123456**, không gửi email nào → đăng ký bằng email giả được.
Muốn thử gửi thật qua Resend: comment dòng `DEV_EMAIL_CODE`, điền `RESEND_API_KEY` + `MAIL_FROM` (domain đã xác thực trên Resend), chạy lại.
Không có key và không đặt `DEV_EMAIL_CODE` → nội dung email (kèm mã) in ra log server.

## Lệnh khác
| Lệnh | Việc |
|---|---|
| `npm run check` | fmt + clippy + test Rust + kiểm kiểu web — chạy trước khi commit (test cần Postgres dev đang chạy) |
| `npm run gen:api` | Sinh lại client TS (`web/src/api/schema.d.ts`) từ OpenAPI của server — chạy sau khi đổi API |
| `npm run build` | Build web (`web/dist`) + binary release; chạy binary là có cả web lẫn API |
| `npm run db:up` / `db:down` / `db:psql` | Bật / tắt / mở psql Postgres dev |
| `npm run tunnel` | Mở địa chỉ https công khai (cloudflared) vào server dev để Zernio gửi tin về; tự ghi `PUBLIC_BASE_URL` vào `.env` (Ctrl+C trả lại), rồi chạy lại `npm run dev` |
| `npm run admin -- grant <email>` / `revoke <email>` | Cấp / thu quyền admin hệ thống (tài khoản phải đã xác minh email). Không có cách nào khác để thành admin. Production: `crewmate-server admin grant <email>` |

## Khoá mã hoá
Key / token của bên ngoài (key AI, sau này key kết nối…) lưu DB đã mã hoá bằng `TOKEN_ENCRYPTION_KEYS` trong `.env` (`npm run dev` tự sinh khi tạo `.env` lần đầu). Production bắt buộc có, giữ ở nơi an toàn: **mất khoá = mất mọi key đã lưu**. Xoay khoá: thêm khoá mới lên đầu danh sách (`2:…,1:…`), giữ khoá cũ để đọc dữ liệu cũ.

## Cấu trúc
```
crates/
  kernel/    cấu hình, DB + migration, lỗi API, kiểu ID, bí mật, mã ngẫu nhiên, giới hạn tần suất, gửi email (Resend)
  audit/     nhật ký thao tác
  identity/  tài khoản, đăng ký / đăng nhập bằng mã email, phiên, mức bảo vệ route (ApiRouter + Access)
  org/       chuỗi, chi nhánh, thành viên, quyền chi nhánh × menu (ChainCtx), vai mẫu, cài / tắt app, nhật ký chuỗi
  apps/      hợp đồng app (manifest, menu, ngách), danh mục app
  commerce/  app bán hàng (Sản phẩm, Đơn hàng) — hiện mới có manifest
  knowledge/ tri thức: thư mục, tài liệu, tìm kiếm không dấu
  ai/        AI chung (provider / model / key mã hoá / prompt nền / hạn mức), LlmClient, AiProvider::acquire, đếm lượng dùng
  agents/    agent: mẫu, tạo / quản lý theo quyền, vòng chạy LLM + công cụ, Chạy thử, nhật ký agent
  admin/     API quản trị: người dùng, chuỗi, nhật ký admin; lệnh CLI cấp quyền admin
  server/    ghép thành 1 binary: router /api, middleware bảo mật (Origin, header, IP), OpenAPI, phục vụ web/dist
web/         React + Vite + TanStack Router/Query + shadcn/ui
scripts/     dev.mjs (chạy dev bằng 1 lệnh)
compose.yaml Postgres dev
```
Mỗi phần nghiệp vụ (identity, org, apps, ai, knowledge, agents, audit, admin…) là 1 crate riêng trong `crates/`, thêm dần theo `../docs/09-core.md`. Mỗi crate có `migrations/` riêng, đặt tên file theo thời gian (`YYYYMMDDhhmmss_mo_ta.sql`) và đăng ký migrator trong `crates/server/src/lib.rs` (`migrators()`).
