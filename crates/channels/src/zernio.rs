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
        let url = format!("{}{path}", self.z.base);
        let mut req = self
            .z
            .http
            .request(method.clone(), &url)
            .bearer_auth(self.key)
            .header("accept", "application/json")
            .query(query);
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

/// 1 đoạn đường dẫn an toàn (id do Zernio cấp, chỉ chữ / số / `-_`).
fn segment(id: &str) -> String {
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
