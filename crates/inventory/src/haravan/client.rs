//! Gọi Haravan Omni API (<https://docs.haravan.com/docs/omni-apis/>) bằng access token private app của
//! chủ doanh nghiệp. Chỉ bọc các endpoint mình dùng.
//!
//! Đã thử với shop thật (flowerstore, 07/12/2026): sản phẩm xếp id **giảm dần**, `since_id` không lật
//! trang được → lật bằng `page=`, `limit` ≤ 50, bỏ trùng giữa các trang. Hạn mức gọi theo shop (dùng chung
//! app khác của shop): header `X-Haravan-Api-Call-Limit: 32/80`, rỉ 4 lượt/giây; vượt → 429 + `Retry-After`.

use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

pub const PAGE_SIZE: usize = 50;
/// Bucket đầy quá mức này → tự chậm lại, chừa chỗ cho app khác của shop.
const POLITE_RATIO: f64 = 0.6;
const LEAK_PER_SEC: f64 = 4.0;
/// Chờ 429 tối đa bao nhiêu lần trong 1 lời gọi.
const MAX_RETRIES: u32 = 3;

#[derive(Debug)]
pub enum HaravanError {
    /// Token sai / bị thu hồi / thiếu quyền.
    Auth(StatusCode),
    /// Haravan trả lỗi khác (422: dữ liệu không hợp lệ…).
    Status { status: StatusCode, message: String },
    /// Không gọi được (mạng, hết giờ, không phải JSON).
    Network(String),
}

impl std::fmt::Display for HaravanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auth(s) => write!(f, "Haravan từ chối token ({s})"),
            Self::Status { status, message } => write!(f, "Haravan trả {status}: {message}"),
            Self::Network(m) => write!(f, "không gọi được Haravan: {m}"),
        }
    }
}

impl HaravanError {
    pub fn is_auth(&self) -> bool {
        matches!(self, Self::Auth(_))
    }

    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::Status { status, .. } if *status == StatusCode::NOT_FOUND)
    }
}

pub type Result<T> = std::result::Result<T, HaravanError>;

/// Client dùng chung (giữ kết nối), địa chỉ đổi được để test.
#[derive(Clone)]
pub struct Haravan {
    http: reqwest::Client,
    base: String,
}

impl Haravan {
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

    pub fn with_token<'a>(&'a self, token: &'a str) -> HaravanApi<'a> {
        HaravanApi { h: self, token }
    }
}

pub struct HaravanApi<'a> {
    h: &'a Haravan,
    token: &'a str,
}

/// Id số của Haravan (chấp nhận số hoặc chuỗi số).
pub fn id_of(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        .filter(|n| *n > 0)
}

pub fn text(v: &Value) -> String {
    v.as_str().map(str::trim).unwrap_or_default().to_owned()
}

/// Số lượng (Haravan có thể trả số thực / chuỗi) → số nguyên.
pub fn qty(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_f64().map(|f| f.round() as i64))
        .or_else(|| {
            v.as_str()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .map(|f| f.round() as i64)
        })
}

/// Lời nhắn lỗi của Haravan: `{"errors": "…"}` hoặc `{"errors": {"field": ["…"]}}`.
fn error_message(body: &Value) -> String {
    match &body["errors"] {
        Value::String(s) => s.clone(),
        Value::Null => body.to_string().chars().take(300).collect(),
        other => other.to_string().chars().take(300).collect(),
    }
}

impl HaravanApi<'_> {
    async fn call(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<Value> {
        let url = format!("{}/com/{path}", self.h.base);
        for attempt in 0.. {
            let mut req = self
                .h
                .http
                .request(method.clone(), &url)
                .bearer_auth(self.token)
                .header("Accept", "application/json")
                .query(query);
            if let Some(b) = body {
                req = req.json(b);
            }
            let res = req
                .send()
                .await
                .map_err(|e| HaravanError::Network(e.without_url().to_string()))?;
            let status = res.status();
            let retry_after = res
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<f64>().ok());
            let usage = res
                .headers()
                .get("x-haravan-api-call-limit")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| {
                    let (used, max) = v.split_once('/')?;
                    Some((
                        used.trim().parse::<f64>().ok()?,
                        max.trim().parse::<f64>().ok()?,
                    ))
                });
            if status == StatusCode::TOO_MANY_REQUESTS && attempt < MAX_RETRIES {
                let wait = retry_after.unwrap_or(2.0).clamp(0.5, 20.0);
                tokio::time::sleep(Duration::from_secs_f64(wait)).await;
                continue;
            }
            if status.is_server_error() && attempt < 1 && method == Method::GET {
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
            let bytes = res
                .bytes()
                .await
                .map_err(|e| HaravanError::Network(e.without_url().to_string()))?;
            let json: Value = if bytes.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&bytes).map_err(|_| {
                    HaravanError::Network(format!("trả về không phải JSON ({status})"))
                })?
            };
            if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                return Err(HaravanError::Auth(status));
            }
            if !status.is_success() {
                return Err(HaravanError::Status {
                    status,
                    message: error_message(&json),
                });
            }
            // Lịch sự: bucket đầy quá 60% → chờ cho rỉ bớt.
            if let Some((used, max)) = usage
                && max > 0.0
                && used / max > POLITE_RATIO
            {
                let wait = (used - max * POLITE_RATIO) / LEAK_PER_SEC;
                tokio::time::sleep(Duration::from_secs_f64(wait.min(10.0))).await;
            }
            return Ok(json);
        }
        unreachable!()
    }

    async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value> {
        self.call(Method::GET, path, query, None).await
    }

    /// Thông tin shop (`com.read_shop`).
    pub async fn shop(&self) -> Result<Value> {
        Ok(self.get("shop.json", &[]).await?["shop"].take())
    }

    /// Kho / địa điểm của shop (`com.read_shop`).
    pub async fn locations(&self) -> Result<Vec<Value>> {
        Ok(
            match self.get("locations.json", &[]).await?["locations"].take() {
                Value::Array(a) => a,
                _ => Vec::new(),
            },
        )
    }

    /// 1 trang sản phẩm (từ 1), `limit` ≤ 50 (`com.read_products`).
    pub async fn products(&self, page: usize, limit: usize) -> Result<Vec<Value>> {
        let v = self
            .get(
                "products.json",
                &[
                    ("page", page.to_string()),
                    ("limit", limit.min(PAGE_SIZE).to_string()),
                    (
                        "fields",
                        "id,title,body_plain,body_html,product_type,published_at,variants".into(),
                    ),
                ],
            )
            .await?;
        match &v["products"] {
            Value::Array(a) => Ok(a.clone()),
            _ => Err(HaravanError::Network("thiếu danh sách sản phẩm".into())),
        }
    }

    /// 1 sản phẩm; Haravan xác nhận đã xoá → `None`.
    pub async fn product(&self, id: i64) -> Result<Option<Value>> {
        match self.get(&format!("products/{id}.json"), &[]).await {
            Ok(mut v) => {
                let p = v["product"].take();
                Ok(if p.is_object() && id_of(&p["id"]).is_some() {
                    Some(p)
                } else {
                    None
                })
            }
            Err(e) if e.is_not_found() => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Tồn kho theo địa điểm (`com.read_inventories`): ≤ 50 địa điểm, lọc thêm ≤ 50 phiên bản nếu có.
    /// Lật trang bằng `since_id` (tài liệu Haravan), `limit` ≤ 250.
    pub async fn inventory_locations(
        &self,
        location_ids: &[i64],
        variant_ids: &[i64],
    ) -> Result<Vec<Value>> {
        let locs = location_ids
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let vars = variant_ids
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let mut out = Vec::new();
        let mut since = 0i64;
        loop {
            let mut q = vec![
                ("location_ids", locs.clone()),
                ("limit", "250".to_owned()),
                ("order", "id".to_owned()),
                ("direction", "asc".to_owned()),
            ];
            if !vars.is_empty() {
                q.push(("variant_ids", vars.clone()));
            }
            if since > 0 {
                q.push(("since_id", since.to_string()));
            }
            let v = self.get("inventory_locations.json", &q).await?;
            let rows = match &v["inventory_locations"] {
                Value::Array(a) => a.clone(),
                _ => return Err(HaravanError::Network("thiếu tồn kho theo địa điểm".into())),
            };
            let last = rows.iter().filter_map(|r| id_of(&r["id"])).max();
            let full = rows.len() >= 250;
            out.extend(rows);
            match last {
                Some(l) if full && l > since => since = l,
                _ => break,
            }
            if out.len() > 500_000 {
                return Err(HaravanError::Network("quá nhiều dòng tồn kho".into()));
            }
        }
        Ok(out)
    }

    /// Điều chỉnh tồn (`com.write_inventories`): `type = adjust` = cộng `quantity` (≠ 0) vào tồn hiện có.
    pub async fn adjust(
        &self,
        location_id: i64,
        reason: &str,
        note: &str,
        product_id: i64,
        variant_id: i64,
        delta: i64,
    ) -> Result<Value> {
        let body = json!({ "inventory": {
            "location_id": location_id,
            "type": "adjust",
            "reason": reason,
            "note": note,
            "line_items": [{ "product_id": product_id, "product_variant_id": variant_id, "quantity": delta }],
        }});
        self.call(
            Method::POST,
            "inventories/adjustorset.json",
            &[],
            Some(&body),
        )
        .await
    }
}
