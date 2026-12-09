//! Kiểm + chuẩn hoá dữ liệu nhập. Lỗi là câu tiếng Việt hiện thẳng cho người dùng.

use crewmate_kernel::{ApiError, ApiResult};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Chữ 1 dòng: bỏ khoảng trắng 2 đầu, giới hạn độ dài, không ký tự điều khiển.
pub fn text(value: &str, label: &str, max: usize, required: bool) -> ApiResult<String> {
    let v = value.trim();
    if required && v.is_empty() {
        return Err(invalid(format!("{label} không được để trống.")));
    }
    if v.chars().count() > max {
        return Err(invalid(format!("{label} tối đa {max} ký tự.")));
    }
    if v.chars().any(char::is_control) {
        return Err(invalid(format!("{label} có ký tự không hợp lệ.")));
    }
    Ok(v.to_owned())
}

/// Số điện thoại (tuỳ chọn): bỏ dấu cách / chấm / gạch, 8–15 chữ số, có thể có `+` đầu.
pub fn phone(value: Option<&str>) -> ApiResult<Option<String>> {
    let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let compact: String = v
        .chars()
        .filter(|c| !matches!(c, ' ' | '.' | '-' | '(' | ')'))
        .collect();
    let digits = compact.strip_prefix('+').unwrap_or(&compact);
    if !(8..=15).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ApiError::bad_request(
            "invalid_phone",
            "Số điện thoại không hợp lệ.",
        ));
    }
    Ok(Some(compact))
}

fn invalid(message: String) -> ApiError {
    ApiError::bad_request("invalid_input", message)
}

pub const WEEKDAYS: [&str; 7] = [
    "Thứ Hai",
    "Thứ Ba",
    "Thứ Tư",
    "Thứ Năm",
    "Thứ Sáu",
    "Thứ Bảy",
    "Chủ nhật",
];

/// Giờ mở cửa 1 ngày (giờ Việt Nam). Chưa hỗ trợ mở qua nửa đêm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DayHours {
    /// Nghỉ cả ngày.
    pub closed: bool,
    /// Giờ mở, dạng `HH:MM`.
    pub open: String,
    /// Giờ đóng, dạng `HH:MM` (`24:00` = tới nửa đêm).
    pub close: String,
}

/// Đúng 7 ngày (thứ Hai → Chủ nhật), giờ hợp lệ, giờ đóng sau giờ mở. Chuẩn hoá về `HH:MM`.
pub fn opening_hours(days: Vec<DayHours>) -> ApiResult<Vec<DayHours>> {
    if days.len() != 7 {
        return Err(invalid("Giờ mở cửa cần đủ 7 ngày trong tuần.".into()));
    }
    days.into_iter()
        .enumerate()
        .map(|(i, d)| {
            let day = WEEKDAYS[i];
            let open = minutes(&d.open, false)
                .ok_or_else(|| invalid(format!("Giờ mở {day} không hợp lệ (dạng 08:00).")))?;
            let close = minutes(&d.close, true)
                .ok_or_else(|| invalid(format!("Giờ đóng {day} không hợp lệ (dạng 21:30).")))?;
            if !d.closed && open >= close {
                return Err(invalid(format!("{day}: giờ đóng cửa phải sau giờ mở cửa.")));
            }
            Ok(DayHours {
                closed: d.closed,
                open: hhmm(open),
                close: hhmm(close),
            })
        })
        .collect()
}

/// Giờ mặc định cho chi nhánh mới: 8:00–21:00 mọi ngày.
pub fn default_hours() -> Vec<DayHours> {
    (0..7)
        .map(|_| DayHours {
            closed: false,
            open: "08:00".into(),
            close: "21:00".into(),
        })
        .collect()
}

fn minutes(s: &str, allow_midnight_end: bool) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    if !(1..=2).contains(&h.len()) || m.len() != 2 {
        return None;
    }
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    if allow_midnight_end && h == 24 && m == 0 {
        return Some(24 * 60);
    }
    (h < 24 && m < 60).then_some(h * 60 + m)
}

fn hhmm(total: u32) -> String {
    format!("{:02}:{:02}", total / 60, total % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(open: &str, close: &str, closed: bool) -> DayHours {
        DayHours {
            closed,
            open: open.into(),
            close: close.into(),
        }
    }

    #[test]
    fn hours() {
        let mut week = vec![day("8:00", "21:30", false); 6];
        week.push(day("00:00", "00:00", true));
        let ok = opening_hours(week).unwrap();
        assert_eq!(ok[0], day("08:00", "21:30", false));

        let mut late = default_hours();
        late[4] = day("18:00", "24:00", false);
        assert!(opening_hours(late).is_ok());

        assert!(opening_hours(default_hours()[..6].to_vec()).is_err());
        let mut bad = default_hours();
        bad[2] = day("21:00", "08:00", false);
        assert!(opening_hours(bad).is_err());
        let mut bad = default_hours();
        bad[0] = day("24:00", "24:00", false);
        assert!(opening_hours(bad).is_err());
        let mut bad = default_hours();
        bad[0] = day("8h", "21:00", false);
        assert!(opening_hours(bad).is_err());
    }

    #[test]
    fn phones() {
        assert_eq!(phone(Some("0901 234.567")).unwrap().unwrap(), "0901234567");
        assert_eq!(
            phone(Some("+84 901-234-567")).unwrap().unwrap(),
            "+84901234567"
        );
        assert_eq!(phone(Some("  ")).unwrap(), None);
        assert!(phone(Some("12345")).is_err());
        assert!(phone(Some("0901abc567")).is_err());
    }

    #[test]
    fn texts() {
        assert_eq!(text("  Tiệm Hoa  ", "Tên", 100, true).unwrap(), "Tiệm Hoa");
        assert!(text("   ", "Tên", 100, true).is_err());
        assert!(text(&"x".repeat(101), "Tên", 100, true).is_err());
        assert!(text("a\nb", "Tên", 100, true).is_err());
        assert_eq!(text("", "Địa chỉ", 300, false).unwrap(), "");
    }
}
