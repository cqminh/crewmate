//! Gọi API Zernio (<https://docs.zernio.com>) bằng 1 key. Chỉ bọc các endpoint mình dùng.
//! Tài liệu chưa mô tả đủ một số trường (account, payload webhook) → đọc mềm bằng `serde_json::Value`.

use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

/// Sự kiện đăng ký nhận qua webhook (đã chạy thật ở flowerstore).
pub const EVENTS: [&str; 5] = [
    "message.received",
    "message.sent",
    "reaction.received",
    "comment.received",
    "account.disconnected",
];

#[derive(Debug)]
pub enum ZernioError {
    /// Zernio trả mã lỗi.
    Status {
        status: StatusCode,
        body: Value,
        message: String,
    },
    /// Không gọi được (mạng, hết giờ, trả về không phải JSON).
    Network(String),
}

impl ZernioError {
    pub fn status(&self) -> Option<StatusCode> {
        match self {
            Self::Status { status, .. } => Some(*status),
            Self::Network(_) => None,
        }
    }

    /// Key bị Zernio từ chối (bị xoá / đổi, thiếu quyền).
    pub fn is_auth(&self) -> bool {
        matches!(
            self.status(),
            Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
        )
    }

    /// Hết kết nối miễn phí của tài khoản Zernio (402 / `free_tier_exceeded`).
    pub fn is_free_tier(&self) -> bool {
        match self {
            Self::Status { status, body, .. } => {
                *status == StatusCode::PAYMENT_REQUIRED
                    || body["code"] == "PAYMENT_REQUIRED"
                    || body["reason"] == "free_tier_exceeded"
            }
            Self::Network(_) => false,
        }
    }

    pub fn is_not_found(&self) -> bool {
        self.status() == Some(StatusCode::NOT_FOUND)
    }
}

impl std::fmt::Display for ZernioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Status { message, .. } => f.write_str(message),
            Self::Network(m) => write!(f, "không gọi được Zernio: {m}"),
        }
    }
}

type Result<T> = std::result::Result<T, ZernioError>;

/// Client dùng chung (giữ kết nối), địa chỉ Zernio đổi được để test.
#[derive(Clone)]
pub struct Zernio {
    http: reqwest::Client,
    base: String,
}

impl Zernio {
    pub fn new(base: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("tạo HTTP client"),
            base: base.into().trim_end_matches('/').to_owned(),
        }
    }

    pub fn with_key<'a>(&'a self, key: &'a str) -> ZernioApi<'a> {
        ZernioApi { z: self, key }
    }
}

pub struct ZernioApi<'a> {
    z: &'a Zernio,
    key: &'a str,
}

/// Lấy chuỗi từ JSON (chấp nhận số).
pub fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// `_id` hoặc `id`.
pub fn id_of(v: &Value) -> Option<String> {
    text(&v["_id"]).or_else(|| text(&v["id"]))
}

impl ZernioApi<'_> {
    async fn call(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
    ) -> Result<Value> {
        self.call_idem(method, path, query, body, None).await
    }

    /// Như `call`, kèm `Idempotency-Key` (gửi lại cùng khoá trong 24 giờ → Zernio không làm lại).
    async fn call_idem(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
        idempotency_key: Option<&str>,
    ) -> Result<Value> {
        let url = format!("{}{path}", self.z.base);
        let mut req = self
            .z
            .http
            .request(method.clone(), &url)
            .bearer_auth(self.key)
            .header("accept", "application/json")
            .query(query);
        if let Some(k) = idempotency_key {
            req = req.header("idempotency-key", k);
        }
        if let Some(b) = body {
            req = req.json(&b);
        }
        let res = req
            .send()
            .await
            .map_err(|e| ZernioError::Network(e.without_url().to_string()))?;
        let status = res.status();
        let raw = res
            .text()
            .await
            .map_err(|e| ZernioError::Network(e.without_url().to_string()))?;
        let data: Value = if raw.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&raw).unwrap_or(Value::String(raw))
        };
        if status.is_success() {
            return Ok(data);
        }
        let detail = text(&data["message"])
            .or_else(|| text(&data["error"]))
            .unwrap_or_else(|| status.canonical_reason().unwrap_or("lỗi").to_owned());
        Err(ZernioError::Status {
            status,
            message: format!("Zernio {method} {path} → {}: {detail}", status.as_u16()),
            body: data,
        })
    }

    // ---------- webhook ----------

    pub async fn list_webhooks(&self) -> Result<Vec<Value>> {
        let r = self
            .call(Method::GET, "/webhooks/settings", &[], None)
            .await?;
        Ok(r["webhooks"].as_array().cloned().unwrap_or_default())
    }

    pub async fn create_webhook(&self, name: &str, url: &str, secret: &str) -> Result<String> {
        let r = self
            .call(
                Method::POST,
                "/webhooks/settings",
                &[],
                Some(json!({ "name": name, "url": url, "secret": secret, "events": EVENTS, "isActive": true })),
            )
            .await?;
        id_of(&r["webhook"])
            .or_else(|| id_of(&r["data"]))
            .ok_or_else(|| ZernioError::Network("Zernio không trả id webhook".into()))
    }

    pub async fn update_webhook(
        &self,
        webhook_id: &str,
        name: &str,
        url: &str,
        secret: &str,
    ) -> Result<()> {
        self.call(
            Method::PUT,
            "/webhooks/settings",
            &[],
            Some(
                json!({ "webhookId": webhook_id, "name": name, "url": url, "secret": secret,
                         "events": EVENTS, "isActive": true }),
            ),
        )
        .await
        .map(|_| ())
    }

    /// Đã xoá (404 / 400) → coi như xong.
    pub async fn delete_webhook(&self, webhook_id: &str) -> Result<()> {
        match self
            .call(
                Method::DELETE,
                "/webhooks/settings",
                &[("webhookId", webhook_id)],
                None,
            )
            .await
        {
            Err(e)
                if matches!(
                    e.status(),
                    Some(StatusCode::NOT_FOUND | StatusCode::BAD_REQUEST)
                ) =>
            {
                Ok(())
            }
            r => r.map(|_| ()),
        }
    }

    // ---------- profile (1 doanh nghiệp = 1 profile trong workspace của key) ----------

    pub async fn find_profile(&self, external_id: &str) -> Result<Option<String>> {
        let r = self
            .call(
                Method::GET,
                "/profiles",
                &[("externalId", external_id)],
                None,
            )
            .await?;
        Ok(r["profiles"].as_array().and_then(|list| {
            list.iter()
                .find(|p| p["externalId"] == external_id)
                .and_then(id_of)
        }))
    }

    /// Profile dùng được trong workspace (bỏ profile vượt hạn mức gói), profile mặc định trước.
    pub async fn usable_profile(&self) -> Result<Option<String>> {
        let r = self.call(Method::GET, "/profiles", &[], None).await?;
        let mut list: Vec<&Value> = r["profiles"]
            .as_array()
            .map(|l| l.iter().filter(|p| p["isOverLimit"] != true).collect())
            .unwrap_or_default();
        list.sort_by_key(|p| p["isDefault"] != true);
        Ok(list.into_iter().find_map(id_of))
    }

    pub async fn create_profile(&self, name: &str, external_id: &str) -> Result<String> {
        match self
            .call(
                Method::POST,
                "/profiles",
                &[],
                Some(json!({ "name": name, "externalId": external_id })),
            )
            .await
        {
            Ok(r) => id_of(&r["profile"])
                .ok_or_else(|| ZernioError::Network("Zernio không trả id profile".into())),
            // Trùng tên → dùng lại profile đã có.
            Err(ZernioError::Status { status, body, .. })
                if status == StatusCode::CONFLICT
                    && text(&body["details"]["existingProfileId"]).is_some() =>
            {
                Ok(text(&body["details"]["existingProfileId"]).unwrap_or_default())
            }
            Err(e) => Err(e),
        }
    }

    // ---------- kết nối ----------

    /// Link cấp quyền: Zernio tự hiện bước chọn trang (nếu nền tảng cần) rồi quay về `redirect_url`.
    pub async fn connect_url(
        &self,
        platform: &str,
        profile_id: &str,
        redirect_url: &str,
        scopes: Option<&str>,
    ) -> Result<String> {
        let mut query = vec![("profileId", profile_id), ("redirect_url", redirect_url)];
        if let Some(s) = scopes {
            query.push(("scopes", s));
        }
        let r = self
            .call(Method::GET, &format!("/connect/{platform}"), &query, None)
            .await?;
        text(&r["authUrl"]).ok_or_else(|| ZernioError::Network("Zernio không trả authUrl".into()))
    }

    pub async fn get_account(&self, account_id: &str) -> Result<Option<Value>> {
        match self
            .call(
                Method::GET,
                &format!("/accounts/{}", segment(account_id)),
                &[],
                None,
            )
            .await
        {
            Ok(r) => Ok(Some(r["account"].clone()).filter(|a| a.is_object())),
            Err(e) if e.is_not_found() => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// `profile_id = None`: mọi tài khoản trong workspace của key.
    pub async fn list_accounts(&self, profile_id: Option<&str>) -> Result<Vec<Value>> {
        let query: Vec<(&str, &str)> = profile_id.map(|p| ("profileId", p)).into_iter().collect();
        let r = self.call(Method::GET, "/accounts", &query, None).await?;
        Ok(r["accounts"]
            .as_array()
            .or_else(|| r["data"].as_array())
            .cloned()
            .unwrap_or_default())
    }

    /// Ngắt kết nối bên Zernio. Đã ngắt (404) → coi như xong.
    pub async fn disconnect_account(&self, account_id: &str) -> Result<()> {
        match self
            .call(
                Method::DELETE,
                &format!("/accounts/{}", segment(account_id)),
                &[],
                None,
            )
            .await
        {
            Err(e) if e.is_not_found() => Ok(()),
            r => r.map(|_| ()),
        }
    }
}

impl ZernioApi<'_> {
    // ---------- hộp thư ----------

    /// Gửi tin trong 1 cuộc trò chuyện. `human_agent`: ngoài 24 giờ (≤ 7 ngày) từ tin cuối của khách, chỉ tin
    /// người thật gõ (Facebook thẻ HUMAN_AGENT). Trả id tin (nếu Zernio trả).
    pub async fn send_message(
        &self,
        conversation_id: &str,
        account_id: &str,
        message: &str,
        human_agent: bool,
        idempotency_key: &str,
    ) -> Result<Option<String>> {
        let mut body = json!({ "accountId": account_id, "message": message });
        if human_agent {
            body["messagingType"] = json!("MESSAGE_TAG");
            body["messageTag"] = json!("HUMAN_AGENT");
        }
        let r = self
            .call_idem(
                Method::POST,
                &format!("/inbox/conversations/{}/messages", enc(conversation_id)),
                &[],
                Some(body),
                Some(idempotency_key),
            )
            .await?;
        Ok(text(&r["data"]["messageId"]).or_else(|| text(&r["messageId"])))
    }

    // ---------- lịch sử (đọc tin / bình luận có từ trước khi nối) ----------

    /// Danh sách cuộc trò chuyện của 1 tài khoản (`data[]`, `pagination.nextCursor`), mới cập nhật trước.
    pub async fn inbox_conversations(
        &self,
        account_id: &str,
        cursor: Option<&str>,
    ) -> Result<Value> {
        let mut q = vec![
            ("accountId", account_id),
            ("limit", "100"),
            ("sortOrder", "desc"),
        ];
        if let Some(c) = cursor {
            q.push(("cursor", c));
        }
        self.call(Method::GET, "/inbox/conversations", &q, None)
            .await
    }

    /// 100 tin gần nhất của 1 cuộc trò chuyện (`messages[]`; `id` = id tin trên nền tảng).
    pub async fn conversation_messages(
        &self,
        conversation_id: &str,
        account_id: &str,
    ) -> Result<Value> {
        self.call(
            Method::GET,
            &format!("/inbox/conversations/{}/messages", enc(conversation_id)),
            &[
                ("accountId", account_id),
                ("limit", "100"),
                ("sortOrder", "desc"),
            ],
            None,
        )
        .await
    }

    /// Bài có bình luận của 1 tài khoản, đăng sau `since` (`data[]`, `pagination.nextCursor`).
    pub async fn commented_posts(
        &self,
        account_id: &str,
        since: &str,
        cursor: Option<&str>,
    ) -> Result<Value> {
        let mut q = vec![
            ("accountId", account_id),
            ("since", since),
            ("minComments", "1"),
            ("view", "summary"),
            ("limit", "50"),
        ];
        if let Some(c) = cursor {
            q.push(("cursor", c));
        }
        self.call(Method::GET, "/inbox/comments", &q, None).await
    }

    /// Bình luận của 1 bài (`comments[]` kèm `replies[]`).
    pub async fn post_comments(&self, post_id: &str, account_id: &str) -> Result<Value> {
        self.call(
            Method::GET,
            &format!("/inbox/comments/{}", enc(post_id)),
            &[("accountId", account_id), ("limit", "100")],
            None,
        )
        .await
    }

    /// Trả lời công khai dưới 1 bình luận.
    pub async fn reply_comment(
        &self,
        post_id: &str,
        comment_id: &str,
        account_id: &str,
        message: &str,
        idempotency_key: &str,
    ) -> Result<Option<String>> {
        let r = self
            .call_idem(
                Method::POST,
                &format!("/inbox/comments/{}", enc(post_id)),
                &[],
                Some(
                    json!({ "accountId": account_id, "message": message, "commentId": comment_id }),
                ),
                Some(idempotency_key),
            )
            .await?;
        Ok(text(&r["data"]["commentId"]).or_else(|| text(&r["commentId"])))
    }

    /// Nhắn riêng cho người bình luận (Meta: 1 tin / bình luận, trong 7 ngày). Lỗi vẫn có thể mất lượt →
    /// không tự thử lại.
    pub async fn private_reply(
        &self,
        post_id: &str,
        comment_id: &str,
        account_id: &str,
        message: &str,
    ) -> Result<Option<String>> {
        let r = self
            .call(
                Method::POST,
                &format!(
                    "/inbox/comments/{}/{}/private-reply",
                    enc(post_id),
                    enc(comment_id)
                ),
                &[],
                Some(json!({ "accountId": account_id, "message": message })),
            )
            .await?;
        Ok(text(&r["messageId"]).or_else(|| text(&r["data"]["messageId"])))
    }

    // ---------- đăng bài ----------

    /// Xin link tải tệp lên kho của Zernio: `(uploadUrl, publicUrl)`.
    pub async fn presign(
        &self,
        filename: &str,
        content_type: &str,
        size: usize,
    ) -> Result<(String, String)> {
        let r = self
            .call(
                Method::POST,
                "/media/presign",
                &[],
                Some(json!({ "filename": filename, "contentType": content_type, "size": size })),
            )
            .await?;
        match (text(&r["uploadUrl"]), text(&r["publicUrl"])) {
            (Some(u), Some(p)) => Ok((u, p)),
            _ => Err(ZernioError::Network("Zernio không trả link tải lên".into())),
        }
    }

    /// Tải tệp lên link đã xin (link có chữ ký, không gửi key).
    pub async fn upload(&self, upload_url: &str, content_type: &str, bytes: Vec<u8>) -> Result<()> {
        if !upload_url.starts_with("https://") {
            return Err(ZernioError::Network("link tải lên không phải https".into()));
        }
        let res = self
            .z
            .http
            .put(upload_url)
            .header("content-type", content_type)
            .body(bytes)
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .map_err(|e| ZernioError::Network(e.without_url().to_string()))?;
        if res.status().is_success() {
            Ok(())
        } else {
            Err(ZernioError::Network(format!(
                "tải tệp lên lỗi {}",
                res.status().as_u16()
            )))
        }
    }

    /// Tạo bài (đăng ngay / hẹn giờ). Trả nguyên phản hồi (`post`, `platformResults`…).
    pub async fn create_post(&self, body: Value, idempotency_key: &str) -> Result<Value> {
        self.call_idem(
            Method::POST,
            "/posts",
            &[],
            Some(body),
            Some(idempotency_key),
        )
        .await
    }

    pub async fn get_post(&self, post_id: &str) -> Result<Option<Value>> {
        match self
            .call(Method::GET, &format!("/posts/{}", enc(post_id)), &[], None)
            .await
        {
            Ok(r) => Ok(Some(if r["post"].is_object() {
                r["post"].clone()
            } else {
                r
            })),
            Err(e) if e.is_not_found() => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Bài trên 1 trang, mới nhất trước — gồm cả bài đăng thẳng trên mạng xã hội (không qua Zernio), kèm số liệu
    /// tương tác. Trả nguyên phản hồi (`posts[]`, `pagination`).
    pub async fn page_posts(
        &self,
        account_id: &str,
        platform: &str,
        page: u32,
        limit: u32,
    ) -> Result<Value> {
        let (page, limit) = (page.to_string(), limit.to_string());
        self.call(
            Method::GET,
            "/analytics",
            &[
                ("accountId", account_id),
                ("platform", platform),
                ("page", &page),
                ("limit", &limit),
                ("sortBy", "date"),
                ("order", "desc"),
            ],
            None,
        )
        .await
    }

    /// Huỷ / xoá bài trên Zernio. Đã xoá (404) → coi như xong.
    pub async fn delete_post(&self, post_id: &str) -> Result<()> {
        match self
            .call(
                Method::DELETE,
                &format!("/posts/{}", enc(post_id)),
                &[],
                None,
            )
            .await
        {
            Err(e) if e.is_not_found() => Ok(()),
            r => r.map(|_| ()),
        }
    }
}

/// Mã hoá 1 đoạn đường dẫn (id mờ do Zernio / nền tảng cấp có thể chứa ký tự đặc biệt): mọi ký tự ngoài
/// chữ / số / `-_~` thành `%XX`, nên không thoát được khỏi đoạn (`/`, `..`, `?`).
pub fn enc(id: &str) -> String {
    // URL chuẩn WHATWG coi `%2E%2E` là `..`: đoạn chỉ gồm dấu chấm thì thay hẳn.
    if id.bytes().all(|b| b == b'.') {
        return "_".into();
    }
    let mut out = String::with_capacity(id.len());
    for b in id.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 1 đoạn đường dẫn an toàn (id do Zernio cấp, chỉ chữ / số / `-_`).
pub fn segment(id: &str) -> String {
    id.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect()
}

/// Thông tin hiển thị của 1 tài khoản Zernio.
pub struct AccountInfo {
    pub platform: Option<String>,
    pub profile_id: Option<String>,
    pub platform_ref: Option<String>,
    pub name: Option<String>,
    pub username: Option<String>,
    pub avatar_url: Option<String>,
    pub active: bool,
}

impl AccountInfo {
    pub fn from(v: &Value) -> Self {
        let profile_id = text(&v["profileId"]).or_else(|| id_of(&v["profileId"]));
        let meta = if v["metadata"].is_object() {
            &v["metadata"]
        } else {
            &v["platformData"]
        };
        Self {
            platform: text(&v["platform"]),
            profile_id,
            platform_ref: text(&v["pageId"])
                .or_else(|| text(&meta["pageId"]))
                .or_else(|| text(&v["selectedPageId"]))
                .or_else(|| text(&meta["selectedPageId"]))
                .or_else(|| text(&v["platformUserId"])),
            name: text(&v["displayName"])
                .or_else(|| text(&v["name"]))
                .or_else(|| text(&v["username"])),
            username: text(&v["username"]),
            avatar_url: text(&v["profilePicture"]).filter(|u| u.starts_with("https://")),
            active: v["isActive"] != false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_info_reads_loose_fields() {
        let a = AccountInfo::from(&json!({
            "_id": "acc1", "platform": "facebook", "profileId": { "_id": "p1" },
            "displayName": "Tiệm Hoa", "metadata": { "pageId": 12345 },
            "profilePicture": "http://khong-an-toan"
        }));
        assert_eq!(a.profile_id.as_deref(), Some("p1"));
        assert_eq!(a.platform_ref.as_deref(), Some("12345"));
        assert_eq!(a.name.as_deref(), Some("Tiệm Hoa"));
        assert!(a.avatar_url.is_none());
        assert!(a.active);
    }

    #[test]
    fn segment_strips_path_tricks() {
        assert_eq!(segment("../admin?x=1"), "adminx1");
        assert_eq!(enc("../a b?x=1"), "%2E%2E%2Fa%20b%3Fx%3D1");
        assert_eq!(enc("t_123-ab"), "t_123-ab");
    }

    #[test]
    fn free_tier_detected() {
        let e = ZernioError::Status {
            status: StatusCode::BAD_REQUEST,
            body: json!({ "reason": "free_tier_exceeded" }),
            message: String::new(),
        };
        assert!(e.is_free_tier());
    }
}
