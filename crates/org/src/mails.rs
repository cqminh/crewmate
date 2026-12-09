//! Email của phần chuỗi / thành viên (chữ thuần, tiếng Việt).

use crewmate_kernel::mail::Mail;

fn footer(app_url: Option<&str>) -> String {
    let link = app_url.map(|u| format!("\n{u}")).unwrap_or_default();
    format!("\n\n— Crewmate{link}")
}

/// Link mời đầy đủ (dev chưa đặt `PUBLIC_BASE_URL` thì chỉ có đường dẫn).
pub fn invite_link(app_url: Option<&str>, token: &str) -> String {
    format!("{}/invite/{token}", app_url.unwrap_or_default())
}

pub fn invitation(to: &str, inviter: &str, chain: &str, link: &str, app_url: Option<&str>) -> Mail {
    Mail {
        to: to.into(),
        subject: format!("{inviter} mời bạn vào {chain} trên Crewmate"),
        text: format!(
            "Chào bạn,\n\n{inviter} mời bạn cùng làm việc ở \"{chain}\" trên Crewmate.\n\n\
             Mở link sau để nhận lời mời (hạn 7 ngày, chỉ dùng được 1 lần):\n{link}\n\n\
             Bạn cần đăng nhập hoặc đăng ký bằng đúng email này ({to}). \
             Nếu không biết người mời, hãy bỏ qua email này.{}",
            footer(app_url)
        ),
    }
}

pub fn invitation_accepted(
    to: &str,
    owner: &str,
    member: &str,
    chain: &str,
    app_url: Option<&str>,
) -> Mail {
    Mail {
        to: to.into(),
        subject: format!("{member} đã vào {chain}"),
        text: format!(
            "Chào {owner},\n\n{member} đã nhận lời mời và trở thành thành viên của \"{chain}\". \
             Bạn có thể đổi quyền hoặc gỡ thành viên trong mục Đội ngũ.{}",
            footer(app_url)
        ),
    }
}
