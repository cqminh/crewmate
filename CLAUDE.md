# Crewmate — nền tảng AI vận hành tiệm nhỏ, đa ngách

Tên chốt 09/12/2026. Repo mới, viết lại từ đầu bằng Rust. Thay thế `flowerstore-ai` (Node/TS), dùng nó làm tài liệu tham chiếu.

**Giao tiếp với người dùng bằng tiếng Việt.**

## Tài liệu (đọc khi cần chi tiết)
Thư mục chung `../docs/` (= `d:\minh\code\niche-job\docs\`):
- `01-dinh-huong-nen-tang.md` — 3 tầng core / module / gói ngành, hợp đồng module, stack, nguyên tắc.
- `02-lo-trinh.md` — lộ trình theo tuần (đã chỉnh 09/12: tuần 1 = core + bán hàng).
- `03-hieu-biet-can-mang-sang.md` — **bài học phải giữ** khi viết lại (Meta 24h / 7 ngày, private reply, gom tin, fact guard, Haravan, đơn nháp bỏ dở…).
- `04-cac-ngach.md` — 8 ngách × module, những gì rút ra cho core.
- `05-du-an-hien-co.md` — các project cũ và phần dùng lại được.
- `06-vai-tro-goi-cuoc.md` — 3 vai, chuỗi + chi nhánh, gói cước (hiện miễn phí).
- `07-agent.md` — agent nhỏ theo ngách, hợp đồng agent.
- `08-doi-ngu-hop-thu-noi-bo.md` — đội ngũ người + agent, hộp thư nội bộ, duyệt nháp, leo thang, thông báo.
- `09-core.md` — **đặc tả luồng core đầu tiên** (tài khoản, chuỗi, quyền, mời, danh mục app, agent, tri thức, admin): bảng, API, màn hình, test.
- `2026-10-29-…` → `2026-11-04-…` — tài liệu ngách gốc của sếp (**chỉ tham khảo nghiệp vụ**, dùng thực tế sẽ khác).

Code tham chiếu (chỉ đọc, không sửa):
- `../flowerstore-ai/` — bản Node/TS đã chạy thật với Facebook qua Zernio. `CLAUDE.md` của nó là đặc tả chi tiết nhất về nghiệp vụ bán hoa / Facebook / Haravan; `server/tests/engine.test.ts` là bộ kịch bản để kiểm bản Rust. Lõi agent: `server/src/core/agent/` (`prompt.ts`, `tools.ts`, `run.ts`), engine `server/src/core/engine.ts`.
- `../multi-social/` — mã nguồn của **2S Lab** (https://2slab.io.vn/), bản thử của một đồng đội nắm nghiệp vụ giỏi nhưng không phải dev chuyên. Rust (Axum + sqlx + Postgres, ~48 migration) + web HTML/JS thuần + Tauri. Bảo mật khá tốt (argon2, cookie HttpOnly, HMAC webhook, chống SSRF, truy vấn theo workspace); yếu ở luật nghiệp vụ (không xử lý 24h / HUMAN_AGENT của Facebook) và có phần cào / tự động hoá nick cá nhân. **Nghiệp vụ của đồng đội là nguồn chuẩn** (code và lời đồng đội khác nhau thì tin lời đồng đội); **viết lại theo kiến trúc Crewmate, không chép code**. Danh sách kiểm tra: `../flowerstore-ai/docs/2026-12-07-checklist-kiem-tra-source-2slab.md`.
- `../groups-meta-crawler/` — app cào nhóm Facebook. **Không đưa vào Crewmate.**

Khi tài liệu ở `../docs/` mâu thuẫn với file này thì theo file này. Chỗ thiếu thì bổ sung tối thiểu và ghi 1 dòng vào mục "Quyết định đã chốt".

## Sản phẩm
**SaaS tiệm tự dùng** (không làm dịch vụ làm thay). Chủ tiệm đăng ký → tạo **chuỗi** (1 tiệm = chuỗi có 1 chi nhánh) → **chọn ngách** → hệ thống bật sẵn module + agent + chuỗi tin mẫu của ngách đó. Muốn thêm thì chủ tiệm tự bật trong trang Module, có hướng dẫn. Ngách chưa có → "Khác" (Hộp thư + AI).

8 ngách tham khảo: spa / salon / nail, shop thời trang / mỹ phẩm, nhà hàng / quán cà phê (review Google), thợ sửa chữa tại nhà, gym / yoga, trung tâm tiếng Anh, garage ô tô, tiệm hoa.

## Quyết định đã chốt (08–09/12/2026)
1. **3 tầng**: core (mọi tiệm cần) + **module theo năng lực**, không theo ngành (Catalog + Đơn, Lịch hẹn, Đánh giá, Hội viên + điểm danh, Học phí, SMS / cuộc gọi nhỡ, Kho…) + **gói ngành = cấu hình** (module + agent + chuỗi tin mẫu + từ ngữ). Module mới cắm vào **không được sửa core**; phải sửa core thì abstraction sai, sửa ngay.
2. **Core gồm**: tài khoản, chuỗi + chi nhánh, phân quyền, kênh (connector), Hộp thư khách, khách hàng, AI / agent runtime, **slot** (sức chứa theo thời gian, dùng chung cho khung giao / lịch hẹn / cầu nâng / học thử / đặt bàn), **chuỗi tin tự động** (7/8 ngách cần), báo cáo tuần, nhập Excel, trường tuỳ biến, chuyển người thật + leo thang, Hộp thư nội bộ + thông báo, việc chạy nền, thanh toán (giả lập trước), nhật ký.
3. **3 vai**:
   - **Admin hệ thống**: quản lý người dùng (khoá / mở), AI chung (provider / model / key / prompt nền / hạn mức), ngách → module mặc định, module tính phí, gói cước. **Không xem tin nhắn khách, không xem hộp thư nội bộ.**
   - **Chủ tiệm**: tạo chuỗi + chi nhánh; AI dùng của hệ thống **hoặc** nhập key riêng (BYOK — không trừ hạn mức, vẫn đếm); **tự nhập key kết nối** (mạng xã hội, Haravan, SMS…; mình cung cấp tích hợp). Chỉ chủ tiệm: gói, thanh toán, key, thêm / xoá thành viên, ngắt kết nối.
   - **Nhân viên**: được mời vào chuỗi có sẵn; chủ phân quyền **chi nhánh × menu** (không thấy / xem / sửa).
   1 tài khoản có thể là chủ chuỗi này và nhân viên chuỗi khác — quyền gắn với **thành viên của chuỗi**.
4. **Dữ liệu**: thuộc chuỗi = khách hàng (**chỉ lưu theo chuỗi**, nguồn chủ yếu mạng xã hội, không có hồ sơ dùng chung giữa chuỗi), catalog / bảng giá gốc, key, chuỗi tin mẫu, giọng văn AI. Thuộc chi nhánh = địa chỉ, giờ mở cửa, slot, lịch hẹn, đơn, điểm danh, địa điểm Google Business. Page / OA gắn vào chuỗi, chọn phục vụ chi nhánh nào.
5. **Gói cước + cách tính credit AI: chưa chốt — hiện miễn phí hết.** Nhưng code chuẩn bị sẵn: bật / tắt module qua **1 chỗ kiểm duy nhất**; **đếm mọi thứ** (câu trả lời, lượt gọi LLM, token) theo chuỗi / chi nhánh / agent / tháng; hạn mức đọc từ cấu hình (hiện không giới hạn).
6. **Agent**: Module = dữ liệu + công cụ; **Agent = ai dùng công cụ đó** (prompt + công cụ từ module đã bật + trigger + guard). Cấu hình theo chuỗi: bật / tắt, **phạm vi Page / chi nhánh**, **tự chủ: auto / draft (chờ duyệt) / off**, hạn mức ngày / tháng, giờ hoạt động. Hết hạn mức → dừng + báo, việc vẫn vào hàng chờ cho người. Danh sách: Trò chuyện, Bình luận, Đánh giá, Chăm sóc lại, Kho, Trang / bài viết (sau cùng), trợ lý chủ tiệm (sau).
7. **Đội ngũ = người + agent cùng là `Member`** (kind human / agent): tên, phạm vi, quyền chi nhánh × menu, **người phụ trách (supervisor)**, nhật ký. Agent không làm được gì mà nhân viên cùng quyền không làm được. **Nhân viên có quyền thì quản lý agent** (bật / dừng, phạm vi, tự chủ, hạn mức, duyệt nháp, nhắn chỉ dẫn) nhưng **không vượt phạm vi của chính mình, không vượt trần chủ đặt**, không mở loại việc chủ đã khoá "luôn chờ duyệt", không thêm / xoá agent, không đổi key. Mọi thay đổi cấu hình agent ghi nhật ký + báo chủ (gom). Cấp bậc: chủ → nhân viên quản lý → agent.
8. **Hộp thư nội bộ** (khác Hộp thư khách): mọi thứ là `Thread` có loại — **tin nhắn**, **duyệt nháp**, **việc được giao**, **cảnh báo**, **báo cáo** — có `ref` tới đối tượng gốc (cuộc chat, review, đơn…), người nhận, ưu tiên, hạn. Duyệt nháp: Duyệt / Sửa rồi duyệt / Từ chối + lý do / Chuyển người; hết hạn → `escalate` / `auto_send` (chỉ loại rủi ro thấp) / `drop`; **kiểm lại fact guard + trạng thái cuộc chat trước khi gửi nháp đã duyệt**; đếm tỉ lệ duyệt không sửa → gợi ý tăng tự chủ (chủ bấm mới đổi). Leo thang: người phụ trách → cấp trên → chủ (urgent: song song). Thông báo: chuông + SSE; ngoài app Web Push + email (chờ chốt); cài đặt từng người, giờ yên lặng, gom thông báo.
9. **Giữ từ flowerstore**: giá / khung giờ / phí giao / tồn kho **chỉ từ DB**, LLM gọi công cụ + soạn câu, **tin có giá / tóm tắt / QR do code soạn**, fact guard (sai → viết lại 1 lần → vẫn sai thì không gửi, chuyển người); mọi truy vấn có `chain_id` + test chứng minh chuỗi A không thấy dữ liệu chuỗi B; idempotency cho tạo đơn / gửi tin; chống trùng webhook theo event id; chủ tiệm nhắn tay → bot dừng cuộc chat đó; sản phẩm không xoá, chỉ ẩn.
10. **Không giả lập kênh**: dev tới dùng thật đều chạy thật, test bằng tài khoản thật (thanh toán thì giả lập tới khi có webhook ngân hàng).
11. **Chỉ kênh có API chính thức.** Không lấy tin từ nhóm FB, chat nhóm Messenger, nick cá nhân; không cào nhóm; không tự động hoá Zalo cá nhân.
12. **Kết nối mạng xã hội qua bên thứ 3 có sẵn**, đặt sau trait connector theo năng lực (nhắn tin, bình luận, đánh giá, đăng bài) để đổi bên không sửa core. Zalo OA xuất hiện ở mọi ngách → bên chọn phải hỗ trợ tốt Zalo OA.
13. **CRM**: sản phẩm không bán dưới tên "CRM" (bán theo kết quả), nhưng phần khách hàng nên là 1 CRM nhỏ: gộp khách nhiều kênh (gợi ý khi trùng SĐT, chủ xác nhận), dòng thời gian, tag + giai đoạn khách (mỗi ngách tự đặt tên), phân nhóm theo điều kiện. *(Đề xuất, người dùng chưa trả lời — làm ở mục "trượt" tuần 1.)*
14. **Kết nối mạng xã hội dùng Zernio** (chốt 09/12; key Zernio theo chuỗi như flowerstore), đặt sau trait connector để đổi bên sau không sửa core.
15. **Không chốt danh sách ngách cố định** (09/12): core thiết kế theo năng lực + điểm mở rộng; 8 ngách trong docs chỉ là ngách mẫu để kiểm core, không phải giới hạn.
16. **Mô hình module kiểu Odoo** (09/12): module mở rộng bảng của core (bảng riêng nối 1-1 với bảng core) hoặc có bảng riêng cho nghiệp vụ riêng.
17. **Thứ tự làm** (09/12): core xong trước → ghép module ngách bán hàng → chỉnh chung cho khớp. Chạy được 1 luồng trọn trước, kết nối app ngoài (Facebook / Zernio, Haravan…) tính sau.
18. **Luồng core đầu tiên** (09/12): workspace = chuỗi.
    - **Admin**: danh sách người dùng + danh sách chuỗi (chủ, số chi nhánh, app đã cài, lượng dùng AI); khoá / mở người dùng (huỷ phiên ngay, chuỗi của họ vẫn chạy) và khoá / mở chuỗi; cấp admin chỉ bằng CLI; không xoá người dùng; mọi thao tác ghi nhật ký.
    - **Mời nhân viên**: chỉ chủ chuỗi, qua email (link 1 lần, hạn 7 ngày, gắn email), chọn chi nhánh + quyền menu (có vai mẫu).
    - **Tạo chuỗi**: thông tin chuỗi → chi nhánh đầu → chọn ngách (chưa cấu hình thì chỉ có "Khác") → xem trước app → cài.
    - **Danh mục app** kiểu Odoo Apps: cài tự kéo app phụ thuộc; **gỡ = tắt, giữ dữ liệu**; app lõi không gỡ được; chỉ chủ chuỗi cài / gỡ.
    - **Agent**: mẫu agent do module cung cấp; người dùng cấp quyền theo việc của agent, gắn **tri thức + nhân cách** (tên, giọng văn, câu mẫu — như multi-social); mỗi nguồn việc 1 agent phụ trách.
19. **Từ ngữ trên giao diện** (10/12): "chuỗi" trong code / DB / tài liệu = **"Doanh nghiệp"** trên giao diện, lỗi API, prompt agent; vai chủ = "Chủ" / "chủ doanh nghiệp"; "Chi nhánh" giữ nguyên; không dùng "tiệm" / "cửa hàng" ở chữ chung (chỉ hợp ngách bán hàng). Từ riêng từng ngách (khách → học viên / hội viên…) để gói ngành cấu hình sau.

## Stack
- **Backend**: Rust — `axum`, `tokio`, `sqlx` (Postgres 16+, kiểm SQL lúc biên dịch, offline mode), `utoipa` (OpenAPI). **Cargo workspace, mỗi module 1 crate**, biên dịch chung 1 binary; bật / tắt module theo chuỗi bằng cờ trong DB. Không nạp plugin động.
- **Frontend**: React + Vite + TanStack Router / Query + shadcn/ui; client TS **sinh từ OpenAPI**; build tĩnh do Rust phục vụ → triển khai = 1 binary + Postgres.
- **LLM**: HTTP thuần sau trait `LlmClient` (Ollama Cloud trước như flowerstore, thêm provider sau; BYOK provider nào trước: chưa chốt).
- Thời gian thực: SSE. Lý do chọn Rust: Claude viết phần lớn code, compiler + kiểu chặt bắt lỗi trước khi tới người review (người dùng review bảo mật + nghiệp vụ). Biên dịch chậm trên Windows → chia crate nhỏ.

## Tuần 1 (09/12/2026 →) — reboot, core + ngách bán hàng
Tiệm hoa nói riêng và buôn bán nói chung, lấy nghiệp vụ từ flowerstore-ai + multi-social.

**Bắt buộc (demo cuối tuần):**
1. Khung repo: workspace + Postgres (docker compose) + React / Vite, chạy bằng 1 lệnh.
2. Đăng ký / đăng nhập (mã email như flowerstore), chuỗi + chi nhánh, mời nhân viên, phân quyền chi nhánh × menu (bản đơn giản).
3. Danh sách module + chọn ngách lúc tạo chuỗi (Bán hàng / Tiệm hoa).
4. Kết nối Facebook Page, Hộp thư khách thời gian thực, trả lời tay.
5. Khung agent + **agent Trò chuyện** (port công cụ flowerstore: xem sản phẩm, khung giờ, cập nhật đơn, tóm tắt, tạo đơn, huỷ, chuyển người thật; fact guard; gom tin).
6. Catalog + Đơn + khung giờ giao + thanh toán giả lập + tin báo khách khi đổi trạng thái đơn.
7. Hộp thư nội bộ tối thiểu: việc được giao (chuyển người thật) + cảnh báo + chuông.

**Trượt trước nếu thiếu giờ:** agent Bình luận, đồng bộ Haravan, CRM nhỏ, duyệt nháp đầy đủ.

**Tuần 2:** Slot / Lịch hẹn + Chuỗi tin tự động + gói ngành spa / garage / thợ / trung tâm / gym (phủ 6–7 ngách).

## Còn chờ người dùng chốt
- **Lấy gì từ multi-social** cho "bán hàng nói chung": đề xuất bước đầu đọc kỹ multi-social, liệt kê từng chức năng → mang sang tuần 1 / để sau / bỏ, để người dùng gạch. Trong đó có: Haravan, shop agent + policy prompt, page AI, knowledge (tri thức), image AI, push, inbox analytics, trends / watch đối thủ / TikTok / tin tức website.
- CRM nhỏ (mục 13) có làm không.
- Kênh thông báo ngoài app: đề xuất Web Push + email trước, Zalo / Telegram sau.
- BYOK hỗ trợ provider nào trước.
- Việc phía người dùng (phải chờ bên ngoài): xin quyền **Google Business Profile API**; chọn nhà cung cấp **SMS + VoIP** Việt Nam; tên miền + hosting https; kiểm tra tên miền / thương hiệu "Crewmate".

## Code (dựng khung 09/12/2026)
- Chạy dev: `npm run dev` (Postgres docker cổng **5434**, server **4100**, web **5173**). Kiểm trước khi báo xong: `npm run check`. Đổi API → `npm run gen:api`. Lệnh + cấu trúc: `README.md`.
- Phiên bản thư viện mới hơn hiểu biết sẵn có (sqlx 0.9, utoipa 6, axum 0.8, Vite 8, TanStack Router 1.17x, shadcn CLI mới): khi không chắc API thì đọc mã nguồn trong `~/.cargo/registry/src/` hoặc `web/node_modules/`, đừng đoán.
- Web giữ **TypeScript 5** (openapi-typescript chưa nhận TS 7).
- **Giao diện** (chốt 09/12, theo flowerstore): shadcn style `base-nova` (**Base UI** → prop `render`, không có `asChild`; Link dạng nút = `ButtonLink`), font Inter tự host (`@fontsource-variable/inter`, CSP không cho CDN). **Trước khi tự viết UI, xem shadcn có component chưa** → có thì `npx shadcn@latest add <tên>`; không dùng `<table>` / `<select>` / checkbox / radio / tab thô. Khung chung: `AppShell` (Sidebar: đổi chuỗi, menu theo app, tài khoản), `PageHeader`, `EmptyState` / `LoadingRows`, `SimpleSelect`, `RowMenu` ("…" cuối dòng), `Stepper`, `AuditList`, `ConfirmDialog`. Danh sách = `Table` (bảng) hoặc `Item` (thẻ); chọn 1 trong vài lựa chọn có mô tả = `RadioGroup` dạng thẻ (`FieldLabel` bọc `Field`); bật / tắt = `Switch`; chia mục trong trang = `Tabs variant="line"`; xem chi tiết phụ = `Sheet`; báo đã lưu / lỗi thao tác = `toast` (sonner), lỗi form = `FormError` (Alert); đang chạy = `Spinner` trong nút. Định dạng: `npx prettier --print-width 120 --end-of-line auto --write <file>`.
- **Email: Resend** (chốt 09/12). Dev đặt `DEV_EMAIL_CODE=123456` → mọi mã là 123456, không gửi email (đăng ký email giả được); bỏ dòng đó + điền `RESEND_API_KEY`/`MAIL_FROM` để gửi thật. Dev đặt `DEV_WEAK_PASSWORDS=true` → nhận mọi mật khẩu (ngắn / dễ đoán); production bật 1 trong 2 cờ dev thì server không chạy.
- **SQL**: hiện dùng truy vấn kiểm lúc chạy (`sqlx::query_as` + test trên Postgres thật), chưa dùng macro `query!` kiểm lúc biên dịch (cần cài `sqlx-cli` + `.sqlx` offline; làm khi CI). sqlx 0.9 vẫn chặn SQL ghép chuỗi lúc biên dịch.
- Route `/api` chỉ thêm qua `identity::ApiRouter::route(path, Access, …)` (Public / User / Admin / **Chain**) — không có route quên kiểm đăng nhập; test `every_route_is_guarded` đối chiếu router với OpenAPI (route Chain: chưa đăng nhập → 401, người ngoài chuỗi → 404). Test HTTP ở `crates/server/tests/` (cần Postgres dev đang chạy).
- **API trong chuỗi**: đường dẫn `/chains/{chain_id}/…` bắt buộc `Access::Chain` (và ngược lại, `ApiRouter` assert). Middleware `org::resolve_chain` kiểm thành viên → `ChainCtx` (không phải thành viên → 404, chuỗi khoá → 423). Handler lấy `chain_id` **chỉ** từ `ChainCtx`, kiểm quyền bằng `ctx.require(menu, level, branch?)` / `ctx.require_owner()`. Bảng con dùng khoá ngoại kép `(chain_id, x_id)`.
- **Việc nhạy cảm** (mời / gỡ thành viên; sau: key, token tích hợp…): handler gọi `user.require_recent_auth()` → quá 15' kể từ lần nhập mật khẩu gần nhất thì 403 `reauth_required`; web bọc lời gọi bằng `useWithReauth()` (hỏi mật khẩu qua `POST /api/auth/reauth` rồi gửi lại).
- **Lời mời**: link `/invite/{token}` trả cho chủ chuỗi **1 lần** lúc mời / gửi lại (để gửi thêm qua Zalo khi email chưa tới; lộ link không sao vì phải đăng nhập đúng email mới nhận được). Nhận / từ chối theo id: `POST /api/me/invitations/{id}/accept|decline` (đúng email là đủ, token chỉ để mở trang). Lời mời đã dùng / huỷ / hết hạn → 410.
- Danh sách chuỗi của tôi ở `GET /api/chains` (không nhét vào `/api/me` như `09-core.md`, để `identity` không phụ thuộc `org`).
- **App**: crate `apps` chỉ là hợp đồng (manifest, menu, ngách, trait `App`, `Catalog` kiểm phụ thuộc / vòng / trùng menu lúc khởi động); bảng `chain_apps` + API cài / tắt nằm ở `org` (vì `ChainCtx` cần biết app nào bật). Thêm app = crate khai báo manifest + 1 dòng trong `server::catalog()`. App lõi khai báo ở `org::core_apps` (agents chuyển về crate riêng khi có; `core.knowledge` ở crate `knowledge`), thứ tự đăng ký trong `server::catalog()` = thứ tự menu, **luôn coi là bật** dù chưa có dòng `chain_apps`. "Bật lại" dùng chung `POST …/apps/{id}/install` (không có route `enable` riêng). API của app gọi `ctx.require_app(id)` (app tắt → 404); menu của app tắt không ai thấy, quyền giữ trong DB. Thanh bên: menu app nghiệp vụ trước, app lõi sau. App bán hàng (`commerce`: Sản phẩm, Đơn hàng) + ngách Bán hàng / Tiệm hoa hiện **mới có manifest**, màn hình là trang "đang xây dựng".
- **Tri thức** (crate `knowledge`): tài liệu cắt đoạn ở Rust (`chunk::split`, theo `#` + đoạn văn, ≤ 1.200 ký tự); `search_text` / `tsv` là cột sinh dùng `kn_normalize` (bỏ dấu, gồm đ → d). Tìm = full-text khớp **bất kỳ** từ nào + trigram `<%`, xếp theo `ts_rank + word_similarity`. Agent gọi `crewmate_knowledge::search(db, chain_id, q, Some(thư_mục), 5)`. Tải `.txt` / `.md` đọc ở trình duyệt rồi gửi như chữ (không có route upload). Xoá thư mục còn tài liệu → 409 `folder_not_empty`.
- **AI của hệ thống** (crate `ai`, chốt 09/12): admin thêm nhiều **nhà cung cấp** (`ai_providers`: Ollama / OpenAI / Anthropic-Claude / Gemini / tương thích OpenAI — 3 kiểu client `OllamaClient` / `OpenAiClient` / `AnthropicClient`), mỗi nhà cung cấp **nhiều key** (`ai_provider_keys`, mã hoá bằng `kernel::cipher`, AAD giữ `ai_settings.api_key`; `TOKEN_ENCRYPTION_KEYS` = `id:base64,…`, production bắt buộc, dev thiếu → thêm key báo 503 `encryption_unavailable`). Thứ tự nhà cung cấp (`position`) = chính → dự phòng; trong 1 nhà cung cấp key xoay vòng (lâu chưa dùng nhất trước); `Llm::chat` gặp lỗi tạm / sai key → thử key / nhà cung cấp kế (tối đa 3; chỉ 1 chỗ thì thử lại 1 lần khi lỗi tạm). `ai_settings` còn: công tắc tổng, prompt nền, hạn mức tháng (tính theo **lượt gọi**, mỗi lần gọi HTTP kể cả lỗi = 1 lượt). Lấy LLM **chỉ** qua `Ai::acquire(UsageScope)` → `Ok(Llm)` hoặc `Unavailable`. `Llm::chat` tự cộng `ai_usage` (chuỗi × chi nhánh × agent × tháng) + `ai_provider_usage` (nhà cung cấp × key × tháng, giữ tên khi xoá), `Llm::count_reply` đếm câu trả lời. Claude: API `2026-10-21`, không gửi `temperature`, câu trả lời gốc giữ ở `ChatResponse::raw` → `Message::Assistant.raw` để gửi lại nguyên vẹn. Web: Admin → Quản trị AI (Báo cáo sử dụng / Quản lý API key / Cài đặt chung). Test dùng `FakeLlm` qua `Ai::with_client_factory`. Ollama tự host (không phải ollama.com) không cần key; dev cho phép http, production chỉ https.
- **Admin** (crate `admin`): mọi route `Access::Admin` (người khác → 404); khoá / mở người dùng (huỷ phiên ngay; không khoá chính mình / admin khác) và chuỗi; việc đổi dữ liệu cần `require_recent_auth`; nhật ký `admin.*` (chủ chuỗi thấy việc admin khoá / mở chuỗi mình, không thấy tên admin). Phiên admin: không hoạt động 30' / tối đa 12h. Cấp / thu admin chỉ bằng CLI `npm run admin -- grant|revoke <email>`. **2FA bắt buộc cho admin chưa làm** (việc riêng trước khi chạy thật).
- **Agent** (crate `agents`, app lõi `core.agents`, menu `agents`): agent = thành viên `kind=agent` (phạm vi + quyền + người phụ trách ở `members`…, phần riêng ở `agents`; tri thức gán qua bảng `agent_knowledge`, xoá thư mục tự gỡ). App khai báo mẫu + công cụ qua `App::agent_templates()` / `App::tools()` (`apps::AgentTool`: key `a-z0-9_`, `menu()` + `writes()` → quyền cần; `Catalog` kiểm lúc khởi động). Công cụ dùng được = mẫu ∩ app bật ∩ quyền, kiểm qua `org::Grants` (cùng chỗ kiểm quyền với người; `ChainCtx` deref ra `Grants`, `org::member_grants` cho agent). Tắt app → `App::on_app_disabled` → agent của mẫu đó `paused`. API: tạo / xoá / `PUT …/access` (phạm vi, quyền, người phụ trách, **trần** tự chủ / hạn mức) chỉ chủ chuỗi; `PATCH` cài đặt + bật / dừng + Chạy thử: chủ chuỗi hoặc người phụ trách có Agent `sửa`, không vượt trần (403 `over_cap`). Vòng chạy `run::run` (≤ 6 lượt gọi LLM, bỏ markdown, `handoff` = chuyển người); lượt thật `run::run_live` (chưa có kênh gọi — test gọi trực tiếp) kiểm bật / chuỗi khoá / tự chủ / giờ hoạt động / hạn mức ngày–tháng (đếm `agent_runs` thật có trả lời); chạm hạn mức → nhật ký `agent.limit_reached` (báo người phụ trách khi có Hộp thư nội bộ). Chạy thử: công cụ chạy trong transaction bị huỷ, `ai_usage.is_test = true`, không tính hạn mức. Nguồn việc: `agents::sources::assign` (mỗi nguồn 1 agent, 409 `source_taken`), chưa có API tới khi có kênh. Thành viên agent không sửa / gỡ qua `/members` (409 `agent_member`). Test agent dùng app giả + `catalog_with` / `state_with_catalog`. **Dữ liệu có cấu trúc (chi nhánh, sản phẩm, đơn…) agent đọc qua công cụ từ DB, không qua tri thức**: app lõi `core.branches` (menu `branches`, trang Chi nhánh riêng) có công cụ `branch_info` (chi nhánh đang mở trong phạm vi agent; "đang mở cửa" do code tính theo giờ VN). Web: Agent + Tri thức = 1 mục "Agent" trên thanh bên (2 tab, quyền 2 menu vẫn tách).
- **Hộp thư nội bộ** (crate `threads`, chốt 10/12): luồng `message` (người ↔ người) / `task` (việc được giao) / `alert` (cảnh báo hệ thống); bảng `threads` + `thread_participants` (đọc tới đâu) + `thread_messages` (`text` / `event`). **Chỉ người tham gia thấy luồng, kể cả chủ** (không phải → 404); không phải menu phân quyền, mọi thành viên đều có. Người nhận chỉ là người đang hoạt động (không phải agent). Crate khác tạo luồng qua `crewmate_threads::post` (trong transaction) rồi `Threads::announce` sau commit; người nhận `None` / đã nghỉ → chủ. Agent: lượt thật `handoff` → việc được giao (ref `agent_run`) cho người phụ trách; chạm hạn mức → cảnh báo. Thời gian thực: `kernel::events::Bus` (broadcast trong 1 tiến trình; nhiều bản → LISTEN/NOTIFY) → SSE `GET /chains/{id}/events` (chỉ tín hiệu + id, web tự đọc lại; luồng tự đóng sau 10' để nối lại qua kiểm phiên). Web: mục "Hộp thư nội bộ" trên thanh bên + chuông (số chưa đọc), `useChainEvents`. Còn sau: duyệt nháp (khi có kênh), leo thang, Web Push / email, nhắn chỉ dẫn cho agent.
- `operationId` OpenAPI phải duy nhất (client TS gom kiểu theo id; test `openapi_operation_ids_are_unique`): handler trùng tên với crate khác thì đặt `operation_id = "admin_…"`.
- Chủ chuỗi xem `GET /chains/{id}/audit` (Cài đặt → Nhật ký) và `GET /chains/{id}/usage` (Cài đặt → Mức dùng AI).
- Migration: mỗi crate 1 thư mục `migrations/`, tên file `YYYYMMDDhhmmss_*.sql`, chạy qua `kernel::db::migrate` (chung bảng `_sqlx_migrations`, bỏ qua bản của crate khác). Lỗi API: `kernel::ApiError` → `{error, message}`.

## Bảo mật (yêu cầu cố định của người dùng, 09/12/2026)
Sản phẩm **chạy thật, không phải demo**: phiên đăng nhập + bảo mật phải ở mức hệ thống lớn, chuẩn đối chiếu **OWASP ASVS mức 2**. Người dùng không mạnh backend → Claude chịu trách nhiệm phần này, không làm tắt ở auth, giải thích đánh đổi bằng lời dễ hiểu. Chi tiết + bảng việc "core / trước khi chạy thật": `../docs/09-core.md` mục 3 (3.5b).
- Xác nhận lại mật khẩu trước việc nhạy cảm (> 15'); 2FA (TOTP + mã khôi phục), **bắt buộc với admin**; email báo đăng nhập lạ + mọi thay đổi tài khoản; quyền đọc từ DB mỗi request.
- Trước khi đưa dữ liệu khách thật lên: rà soát bảo mật / pentest độc lập ít nhất 1 lần.
- `users` = người; mỗi cách đăng nhập là 1 dòng `user_identities` (mật khẩu hôm nay, Google/Facebook/Zalo/OIDC sau) qua trait `AuthProvider`. Chỉ nối tài khoản theo email **đã xác minh** ở cả 2 phía.
- Phiên web: token mờ, DB lưu sha256, cookie HttpOnly + SameSite=Lax + Secure khi https; đổi token khi đăng nhập; thu hồi được ngay. Không JWT cho phiên web.
- argon2id; mã email CSPRNG lưu băm; giới hạn tần suất theo IP + email; không lộ email có tồn tại.
- Mọi route khai báo mức bảo vệ (mặc định từ chối); kiểm Origin cho request đổi dữ liệu dùng cookie; không CORS; header bảo mật; giới hạn body; log không chứa bí mật; key ngoài mã hoá AES-256-GCM.
- **"Đăng nhập cho bên thứ ba" = ứng dụng ngoài gọi API bằng token** (chốt 09/12): chủ chuỗi tạo *tích hợp* = thành viên `kind=integration` (thuộc chuỗi, không thuộc người), quyền chi nhánh × menu như nhân viên; token `Bearer cm_live_…` hiện 1 lần, DB lưu băm, có hạn, thu hồi ngay, giới hạn tần suất theo token, không gọi được API tài khoản / admin / việc chỉ chủ chuỗi. Chi tiết: `09-core.md` mục 3.6.

## Quy tắc làm việc
- **Chỉ commit khi người dùng bảo rõ** ("commit đi"). "Test xong rồi commit" là điều kiện, phải đợi lệnh. Sửa xong → chạy kiểm tra → báo kết quả → hỏi có commit không. Push / merge / tạo nhánh cũng vậy.
- Bí mật chỉ ở `.env` (trong `.gitignore`), chỉ commit `.env.example`. Key / token lưu DB thì mã hoá, không bao giờ trả về web.
- Mọi truy vấn dữ liệu chuỗi có `chain_id`; có test cách ly giữa các chuỗi.
- Demo mỗi tuần; 1 người làm, tối đa ~2 tháng (tới khoảng đầu 02/2027). Ưu tiên tốc độ, dùng dịch vụ ngoài thay vì tự làm. Khung tuần chỉ là khung — làm nhanh hơn thì kéo việc lên.
- Web: xác nhận dùng hộp thoại của app (AlertDialog), **không dùng `window.confirm`** (giữ từ flowerstore).
