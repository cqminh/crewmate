//! Nội dung email tài khoản (chữ thuần, tiếng Việt).

use crewmate_kernel::mail::Mail;

fn footer(app_url: Option<&str>) -> String {
    let link = app_url.map(|u| format!("\n{u}")).unwrap_or_default();
    format!("\n\n— Crewmate{link}")
}

pub fn verify_code(to: &str, name: &str, code: &str, app_url: Option<&str>) -> Mail {
    Mail {
        to: to.into(),
        subject: format!("{code} là mã xác nhận Crewmate của bạn"),
        text: format!(
            "Chào {name},\n\nMã xác nhận email của bạn: {code}\n\nMã có hạn 15 phút. \
             Nếu bạn không đăng ký Crewmate, hãy bỏ qua email này.{}",
            footer(app_url)
        ),
    }
}

pub fn reset_code(to: &str, name: &str, code: &str, app_url: Option<&str>) -> Mail {
    Mail {
        to: to.into(),
        subject: format!("{code} là mã đặt lại mật khẩu Crewmate"),
        text: format!(
            "Chào {name},\n\nMã đặt lại mật khẩu của bạn: {code}\n\nMã có hạn 15 phút. \
             Nếu bạn không yêu cầu, hãy bỏ qua email này — mật khẩu của bạn không đổi.{}",
            footer(app_url)
        ),
    }
}

pub fn already_registered(to: &str, name: &str, app_url: Option<&str>) -> Mail {
    Mail {
        to: to.into(),
        subject: "Email này đã có tài khoản Crewmate".into(),
        text: format!(
            "Chào {name},\n\nVừa có người dùng email này để đăng ký Crewmate, nhưng email đã có tài khoản. \
             Nếu là bạn, hãy đăng nhập, hoặc dùng \"Quên mật khẩu\" nếu không nhớ mật khẩu. \
             Nếu không phải bạn, bạn không cần làm gì.{}",
            footer(app_url)
        ),
    }
}

pub fn password_changed(to: &str, name: &str, app_url: Option<&str>) -> Mail {
    Mail {
        to: to.into(),
        subject: "Mật khẩu Crewmate của bạn vừa được đổi".into(),
        text: format!(
            "Chào {name},\n\nMật khẩu tài khoản Crewmate của bạn vừa được đổi và các phiên đăng nhập khác đã bị đăng xuất. \
             Nếu không phải bạn làm, hãy đặt lại mật khẩu ngay bằng \"Quên mật khẩu\".{}",
            footer(app_url)
        ),
    }
}
