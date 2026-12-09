//! API `/api/auth/*` + `/api/me`.
//!
//! Nguyên tắc chống dò email: đăng ký / quên mật khẩu / gửi lại mã luôn trả **cùng câu** dù email có tài khoản
//! hay không; nội dung khác nhau chỉ đi qua email. Giới hạn tần suất theo email áp dụng như nhau cho mọi email.

use axum::{
    Json,
    extract::{FromRef, Path, State},
    http::{StatusCode, header},
    response::{AppendHeaders, IntoResponse},
    routing::{delete, get, post},
};
use chrono::{DateTime, Utc};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_kernel::{
    ApiError, ApiResult, SecretString,
    error::ErrorBody,
    http::ClientInfo,
    ids::UserId,
    ratelimit::{self, Limit},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    Access, ApiRouter, CurrentUser, Identity, SystemRole,
    codes::{self, Check, CodePurpose},
    mails, password, session,
};

// Giới hạn tần suất.
const REGISTER_PER_IP: Limit = Limit::new(20, 3600);
const LOGIN_PER_IP: Limit = Limit::new(30, 900);
/// Sai mật khẩu 10 lần / 15 phút với 1 email → tạm khoá đăng nhập email đó tới hết cửa sổ (không khoá vĩnh viễn).
const LOGIN_FAILS_PER_EMAIL: Limit = Limit::new(10, 900);
const CODE_ENTRY_PER_IP: Limit = Limit::new(30, 900);
const CODE_REQUEST_PER_IP: Limit = Limit::new(20, 3600);
const PASSWORD_CHANGE_PER_USER: Limit = Limit::new(10, 900);
const REAUTH_PER_USER: Limit = Limit::new(10, 900);

const CODE_SENT: &str = "Nếu email hợp lệ, mã 6 số đã được gửi tới hộp thư. Mã có hạn 15 phút.";

pub fn routes<S>() -> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Identity: FromRef<S>,
{
    ApiRouter::new()
        .route("/auth/register", Access::Public, post(register))
        .route("/auth/verify", Access::Public, post(verify))
        .route("/auth/login", Access::Public, post(login))
        .route("/auth/logout", Access::Public, post(logout))
        .route("/auth/forgot", Access::Public, post(forgot))
        .route("/auth/reset", Access::Public, post(reset))
        .route("/auth/resend-code", Access::Public, post(resend_code))
        .route("/auth/password", Access::User, post(change_password))
        .route("/auth/reauth", Access::User, post(reauth))
        .route("/auth/sessions", Access::User, get(list_sessions))
        .route("/auth/sessions/{id}", Access::User, delete(revoke_session))
        .route("/me", Access::User, get(me))
}

// ---------- Kiểu dữ liệu ----------

#[derive(Deserialize, ToSchema)]
pub struct RegisterInput {
    pub email: String,
    pub name: String,
    pub password: SecretString,
}

#[derive(Deserialize, ToSchema)]
pub struct VerifyInput {
    pub email: String,
    /// Mã 6 số trong email.
    pub code: SecretString,
}

#[derive(Deserialize, ToSchema)]
pub struct LoginInput {
    pub email: String,
    pub password: SecretString,
}

#[derive(Deserialize, ToSchema)]
pub struct ForgotInput {
    pub email: String,
}

#[derive(Deserialize, ToSchema)]
pub struct ResendCodeInput {
    pub email: String,
    pub purpose: CodePurpose,
}

#[derive(Deserialize, ToSchema)]
pub struct ResetInput {
    pub email: String,
    pub code: SecretString,
    /// Mật khẩu mới.
    pub password: SecretString,
}

#[derive(Deserialize, ToSchema)]
pub struct ChangePasswordInput {
    pub current_password: SecretString,
    pub new_password: SecretString,
}

#[derive(Deserialize, ToSchema)]
pub struct ReauthInput {
    pub password: SecretString,
}

#[derive(Serialize, ToSchema)]
pub struct MessageResponse {
    pub message: String,
}

#[derive(Serialize, ToSchema)]
pub struct UserView {
    pub id: UserId,
    pub email: String,
    pub name: String,
    pub system_role: SystemRole,
    pub email_verified: bool,
}

#[derive(Serialize, ToSchema)]
pub struct MeResponse {
    pub user: UserView,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct SessionView {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub user_agent: Option<String>,
    pub ip: Option<String>,
    /// Phiên đang dùng để gọi API này.
    pub current: bool,
}

// ---------- Kiểm đầu vào ----------

/// Chuẩn hoá email (cắt khoảng trắng, chữ thường) + kiểm dạng cơ bản.
pub fn normalize_email(raw: &str) -> Result<String, ApiError> {
    let email = raw.trim().to_lowercase();
    let ok = email.len() <= 254
        && !email.chars().any(char::is_whitespace)
        && email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && !domain.contains('@')
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        });
    if ok {
        Ok(email)
    } else {
        Err(ApiError::bad_request(
            "invalid_email",
            "Email không hợp lệ.",
        ))
    }
}

fn validate_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    match name.chars().count() {
        0 => Err(ApiError::bad_request("invalid_name", "Vui lòng nhập tên.")),
        1..=100 => Ok(name),
        _ => Err(ApiError::bad_request(
            "invalid_name",
            "Tên tối đa 100 ký tự.",
        )),
    }
}

fn invalid_code() -> ApiError {
    ApiError::bad_request("invalid_code", "Mã không đúng hoặc đã hết hạn.")
}

fn invalid_credentials() -> ApiError {
    ApiError::bad_request("invalid_credentials", "Email hoặc mật khẩu không đúng.")
}

fn account_locked() -> ApiError {
    ApiError::new(
        StatusCode::FORBIDDEN,
        "account_locked",
        "Tài khoản đã bị khoá. Vui lòng liên hệ quản trị viên.",
    )
}

// ---------- Truy vấn dùng chung ----------

#[derive(sqlx::FromRow)]
struct UserRow {
    id: UserId,
    email: String,
    name: String,
    system_role: String,
    status: String,
    email_verified_at: Option<DateTime<Utc>>,
}

impl UserRow {
    fn view(&self) -> UserView {
        UserView {
            id: self.id,
            email: self.email.clone(),
            name: self.name.clone(),
            system_role: SystemRole::from_db(&self.system_role),
            email_verified: self.email_verified_at.is_some(),
        }
    }

    fn locked(&self) -> bool {
        self.status != "active"
    }
}

async fn user_by_email(conn: &mut PgConnection, email: &str) -> sqlx::Result<Option<UserRow>> {
    sqlx::query_as(
        "SELECT id, email, name, system_role, status, email_verified_at FROM users WHERE email = $1 FOR UPDATE",
    )
        .bind(email)
        .fetch_optional(conn)
        .await
}

async fn set_password(conn: &mut PgConnection, user_id: UserId, hash: &str) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO user_identities (id, user_id, provider, subject, password_hash)
         VALUES ($1, $2, 'password', $3, $4)
         ON CONFLICT (provider, subject) DO UPDATE SET password_hash = EXCLUDED.password_hash",
    )
    .bind(Uuid::now_v7())
    .bind(user_id)
    .bind(user_id.to_string())
    .bind(hash)
    .execute(conn)
    .await?;
    Ok(())
}

/// Đăng nhập xong: tạo phiên mới, huỷ phiên cũ của trình duyệt này (nếu có), cập nhật lần đăng nhập.
async fn start_session(
    conn: &mut PgConnection,
    user: &UserRow,
    previous: Option<&CurrentUser>,
    client: &ClientInfo,
) -> sqlx::Result<String> {
    if let Some(prev) = previous {
        session::revoke(&mut *conn, prev.session_id).await?;
    }
    let (_, token) = session::create(&mut *conn, user.id, client).await?;
    sqlx::query("UPDATE users SET last_login_at = now() WHERE id = $1")
        .bind(user.id)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "UPDATE user_identities SET last_used_at = now() WHERE user_id = $1 AND provider = 'password'",
    )
    .bind(user.id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        Event::new(Actor::User(user.id), "auth.login").ip(client.ip_string()),
    )
    .await?;
    Ok(token)
}

fn logged_in(identity: &Identity, token: &str, user: UserView) -> impl IntoResponse + use<> {
    (
        AppendHeaders([(header::SET_COOKIE, identity.cookie().set(token))]),
        Json(MeResponse { user }),
    )
}

fn accepted() -> (StatusCode, Json<MessageResponse>) {
    (
        StatusCode::ACCEPTED,
        Json(MessageResponse {
            message: CODE_SENT.into(),
        }),
    )
}

/// Gửi mã nếu email đủ điều kiện (verify: có tài khoản chưa xác minh; reset: có tài khoản đang hoạt động).
/// Không đủ điều kiện thì im lặng — người gọi trả cùng một câu.
async fn send_code_if_eligible(
    identity: &Identity,
    email: &str,
    purpose: CodePurpose,
) -> ApiResult<()> {
    let mut tx = identity.db().begin().await?;
    let Some(user) = user_by_email(&mut tx, email).await? else {
        return Ok(());
    };
    let eligible = match purpose {
        CodePurpose::Verify => user.email_verified_at.is_none() && !user.locked(),
        CodePurpose::Reset => !user.locked(),
    };
    if !eligible {
        return Ok(());
    }
    let code = codes::issue(
        &mut tx,
        email,
        purpose,
        identity.0.dev_email_code.as_deref(),
    )
    .await?;
    tx.commit().await?;
    let app_url = identity.0.app_url.as_deref();
    let mail = match purpose {
        CodePurpose::Verify => mails::verify_code(email, &user.name, &code, app_url),
        CodePurpose::Reset => mails::reset_code(email, &user.name, &code, app_url),
    };
    identity.0.mailer.send_in_background(mail);
    Ok(())
}

// ---------- Handler ----------

/// Đăng ký: gửi mã 6 số tới email, nhập đúng mới kích hoạt.
#[utoipa::path(post, path = "/api/auth/register", tag = "auth", request_body = RegisterInput,
    responses((status = 202, body = MessageResponse), (status = 400, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn register(
    State(identity): State<Identity>,
    client: ClientInfo,
    Json(input): Json<RegisterInput>,
) -> ApiResult<impl IntoResponse> {
    let email = normalize_email(&input.email)?;
    let name = validate_name(&input.name)?;
    password::validate(
        input.password.expose(),
        &email,
        identity.0.dev_weak_passwords,
    )?;
    let db = identity.db();
    ratelimit::hit(
        db,
        &format!("register:ip:{}", client.ip_string()),
        REGISTER_PER_IP,
    )
    .await?;
    codes::throttle(db, &email, CodePurpose::Verify).await?;

    // Luôn băm mật khẩu (kể cả khi email đã có) để thời gian trả lời như nhau.
    let hash = password::hash(input.password).await?;
    let app_url = identity.0.app_url.as_deref();
    let mut tx = db.begin().await?;
    let mail = match user_by_email(&mut tx, &email).await? {
        // Email đã xác minh: không đổi gì, chỉ báo cho chủ email.
        Some(user) if user.email_verified_at.is_some() => {
            mails::already_registered(&email, &user.name, app_url)
        }
        // Đăng ký dở (chưa xác minh): ghi đè tên + mật khẩu — chỉ chủ email mới nhận được mã để kích hoạt.
        Some(user) => {
            sqlx::query("UPDATE users SET name = $2, updated_at = now() WHERE id = $1")
                .bind(user.id)
                .bind(&name)
                .execute(&mut *tx)
                .await?;
            set_password(&mut tx, user.id, &hash).await?;
            let code = codes::issue(
                &mut tx,
                &email,
                CodePurpose::Verify,
                identity.0.dev_email_code.as_deref(),
            )
            .await?;
            mails::verify_code(&email, &name, &code, app_url)
        }
        None => {
            let id = UserId::new();
            sqlx::query("INSERT INTO users (id, email, name) VALUES ($1, $2, $3)")
                .bind(id)
                .bind(&email)
                .bind(&name)
                .execute(&mut *tx)
                .await?;
            set_password(&mut tx, id, &hash).await?;
            audit::record(
                &mut *tx,
                Event::new(Actor::User(id), "auth.register").ip(client.ip_string()),
            )
            .await?;
            let code = codes::issue(
                &mut tx,
                &email,
                CodePurpose::Verify,
                identity.0.dev_email_code.as_deref(),
            )
            .await?;
            mails::verify_code(&email, &name, &code, app_url)
        }
    };
    tx.commit().await?;
    identity.0.mailer.send_in_background(mail);
    Ok(accepted())
}

/// Nhập mã xác minh email → kích hoạt tài khoản và đăng nhập luôn.
#[utoipa::path(post, path = "/api/auth/verify", tag = "auth", request_body = VerifyInput,
    responses((status = 200, body = MeResponse), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn verify(
    State(identity): State<Identity>,
    client: ClientInfo,
    previous: Option<CurrentUser>,
    Json(input): Json<VerifyInput>,
) -> ApiResult<impl IntoResponse> {
    let email = normalize_email(&input.email)?;
    if !codes::looks_valid(input.code.expose()) {
        return Err(invalid_code());
    }
    let db = identity.db();
    ratelimit::hit(
        db,
        &format!("code-entry:ip:{}", client.ip_string()),
        CODE_ENTRY_PER_IP,
    )
    .await?;

    let mut tx = db.begin().await?;
    if codes::consume(&mut tx, &email, CodePurpose::Verify, input.code.expose()).await? != Check::Ok
    {
        tx.commit().await?; // lưu số lần sai
        return Err(invalid_code());
    }
    let Some(mut user) = user_by_email(&mut tx, &email).await? else {
        tx.commit().await?;
        return Err(invalid_code());
    };
    if user.locked() {
        tx.commit().await?;
        return Err(account_locked());
    }
    if user.email_verified_at.is_none() {
        sqlx::query("UPDATE users SET email_verified_at = now(), updated_at = now() WHERE id = $1")
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
        user.email_verified_at = Some(Utc::now());
        audit::record(
            &mut *tx,
            Event::new(Actor::User(user.id), "auth.email_verified").ip(client.ip_string()),
        )
        .await?;
    }
    let token = start_session(&mut tx, &user, previous.as_ref(), &client).await?;
    tx.commit().await?;
    Ok(logged_in(&identity, &token, user.view()))
}

/// Đăng nhập bằng email + mật khẩu.
#[utoipa::path(post, path = "/api/auth/login", tag = "auth", request_body = LoginInput,
    responses((status = 200, body = MeResponse), (status = 400, body = ErrorBody),
              (status = 403, description = "`email_unverified` (đã gửi mã mới) hoặc `account_locked`", body = ErrorBody),
              (status = 429, body = ErrorBody)))]
pub async fn login(
    State(identity): State<Identity>,
    client: ClientInfo,
    previous: Option<CurrentUser>,
    Json(input): Json<LoginInput>,
) -> ApiResult<impl IntoResponse> {
    let email = normalize_email(&input.email).map_err(|_| invalid_credentials())?;
    let db = identity.db();
    ratelimit::hit(
        db,
        &format!("login:ip:{}", client.ip_string()),
        LOGIN_PER_IP,
    )
    .await?;
    let fail_key = format!("login:fail:{email}");
    ratelimit::check(db, &fail_key, LOGIN_FAILS_PER_EMAIL).await?;

    let row: Option<(UserId, Option<String>)> = sqlx::query_as(
        "SELECT u.id, i.password_hash FROM users u
         LEFT JOIN user_identities i ON i.user_id = u.id AND i.provider = 'password'
         WHERE u.email = $1",
    )
    .bind(&email)
    .fetch_optional(db)
    .await?;
    let user_id = row.as_ref().map(|r| r.0);
    let ok = password::verify(input.password, row.and_then(|r| r.1)).await;
    if !ok {
        // Lần sai này có thể vượt giới hạn: vẫn trả "sai mật khẩu", lần sau mới báo tạm khoá.
        let _ = ratelimit::hit(db, &fail_key, LOGIN_FAILS_PER_EMAIL).await;
        audit::record(
            db,
            Event::new(
                user_id.map_or(Actor::Anonymous, Actor::User),
                "auth.login_failed",
            )
            .ip(client.ip_string()),
        )
        .await?;
        return Err(invalid_credentials());
    }
    ratelimit::reset(db, &fail_key).await?;

    let mut tx = db.begin().await?;
    let user = user_by_email(&mut tx, &email)
        .await?
        .ok_or_else(invalid_credentials)?;
    if user.locked() {
        return Err(account_locked());
    }
    if user.email_verified_at.is_none() {
        tx.commit().await?;
        // Mật khẩu đúng nhưng chưa xác minh: gửi mã mới (nếu chưa gửi quá dày) rồi bảo web chuyển sang nhập mã.
        if codes::throttle(db, &email, CodePurpose::Verify)
            .await
            .is_ok()
        {
            send_code_if_eligible(&identity, &email, CodePurpose::Verify).await?;
        }
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "email_unverified",
            "Email chưa được xác minh. Vui lòng nhập mã 6 số đã gửi tới email.",
        ));
    }
    let token = start_session(&mut tx, &user, previous.as_ref(), &client).await?;
    tx.commit().await?;
    Ok(logged_in(&identity, &token, user.view()))
}

/// Đăng xuất phiên hiện tại.
#[utoipa::path(post, path = "/api/auth/logout", tag = "auth", responses((status = 204)))]
pub async fn logout(
    State(identity): State<Identity>,
    client: ClientInfo,
    current: Option<CurrentUser>,
) -> ApiResult<impl IntoResponse> {
    if let Some(user) = current {
        let db = identity.db();
        session::revoke(db, user.session_id).await?;
        audit::record(
            db,
            Event::new(Actor::User(user.user_id), "auth.logout").ip(client.ip_string()),
        )
        .await?;
    }
    Ok((
        StatusCode::NO_CONTENT,
        AppendHeaders([(header::SET_COOKIE, identity.cookie().clear())]),
    ))
}

/// Quên mật khẩu: gửi mã đặt lại (nếu email có tài khoản). Luôn trả cùng câu.
#[utoipa::path(post, path = "/api/auth/forgot", tag = "auth", request_body = ForgotInput,
    responses((status = 202, body = MessageResponse), (status = 400, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn forgot(
    State(identity): State<Identity>,
    client: ClientInfo,
    Json(input): Json<ForgotInput>,
) -> ApiResult<impl IntoResponse> {
    let email = normalize_email(&input.email)?;
    let db = identity.db();
    ratelimit::hit(
        db,
        &format!("code-request:ip:{}", client.ip_string()),
        CODE_REQUEST_PER_IP,
    )
    .await?;
    codes::throttle(db, &email, CodePurpose::Reset).await?;
    send_code_if_eligible(&identity, &email, CodePurpose::Reset).await?;
    Ok(accepted())
}

/// Gửi lại mã (xác minh email hoặc đặt lại mật khẩu). Cách nhau ≥ 60 giây, tối đa 5 mã / giờ.
#[utoipa::path(post, path = "/api/auth/resend-code", tag = "auth", request_body = ResendCodeInput,
    responses((status = 202, body = MessageResponse), (status = 400, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn resend_code(
    State(identity): State<Identity>,
    client: ClientInfo,
    Json(input): Json<ResendCodeInput>,
) -> ApiResult<impl IntoResponse> {
    let email = normalize_email(&input.email)?;
    let db = identity.db();
    ratelimit::hit(
        db,
        &format!("code-request:ip:{}", client.ip_string()),
        CODE_REQUEST_PER_IP,
    )
    .await?;
    codes::throttle(db, &email, input.purpose).await?;
    send_code_if_eligible(&identity, &email, input.purpose).await?;
    Ok(accepted())
}

/// Đặt lại mật khẩu bằng mã trong email. Xong → huỷ **mọi** phiên cũ, đăng nhập phiên mới, báo qua email.
#[utoipa::path(post, path = "/api/auth/reset", tag = "auth", request_body = ResetInput,
    responses((status = 200, body = MeResponse), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn reset(
    State(identity): State<Identity>,
    client: ClientInfo,
    Json(input): Json<ResetInput>,
) -> ApiResult<impl IntoResponse> {
    let email = normalize_email(&input.email)?;
    if !codes::looks_valid(input.code.expose()) {
        return Err(invalid_code());
    }
    password::validate(
        input.password.expose(),
        &email,
        identity.0.dev_weak_passwords,
    )?;
    let db = identity.db();
    ratelimit::hit(
        db,
        &format!("code-entry:ip:{}", client.ip_string()),
        CODE_ENTRY_PER_IP,
    )
    .await?;
    let hash = password::hash(input.password).await?;

    let mut tx = db.begin().await?;
    if codes::consume(&mut tx, &email, CodePurpose::Reset, input.code.expose()).await? != Check::Ok
    {
        tx.commit().await?;
        return Err(invalid_code());
    }
    let Some(mut user) = user_by_email(&mut tx, &email).await? else {
        tx.commit().await?;
        return Err(invalid_code());
    };
    if user.locked() {
        tx.commit().await?;
        return Err(account_locked());
    }
    set_password(&mut tx, user.id, &hash).await?;
    // Nhận được mã qua email = đã chứng minh sở hữu email.
    sqlx::query(
        "UPDATE users SET email_verified_at = COALESCE(email_verified_at, now()), updated_at = now() WHERE id = $1",
    )
    .bind(user.id)
    .execute(&mut *tx)
    .await?;
    user.email_verified_at.get_or_insert_with(Utc::now);
    let revoked = session::revoke_all(&mut *tx, user.id, None).await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::User(user.id), "auth.password_reset")
            .changes(json!({ "sessions_revoked": revoked }))
            .ip(client.ip_string()),
    )
    .await?;
    let token = start_session(&mut tx, &user, None, &client).await?;
    tx.commit().await?;
    identity
        .0
        .mailer
        .send_in_background(mails::password_changed(
            &email,
            &user.name,
            identity.0.app_url.as_deref(),
        ));
    Ok(logged_in(&identity, &token, user.view()))
}

/// Đổi mật khẩu (cần mật khẩu hiện tại). Xong → đăng xuất mọi phiên khác, báo qua email.
#[utoipa::path(post, path = "/api/auth/password", tag = "auth", request_body = ChangePasswordInput,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 401, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn change_password(
    State(identity): State<Identity>,
    client: ClientInfo,
    user: CurrentUser,
    Json(input): Json<ChangePasswordInput>,
) -> ApiResult<StatusCode> {
    let db = identity.db();
    ratelimit::hit(
        db,
        &format!("password-change:user:{}", user.user_id),
        PASSWORD_CHANGE_PER_USER,
    )
    .await?;
    password::validate(
        input.new_password.expose(),
        &user.email,
        identity.0.dev_weak_passwords,
    )?;
    let current: Option<String> = sqlx::query_scalar(
        "SELECT password_hash FROM user_identities WHERE user_id = $1 AND provider = 'password'",
    )
    .bind(user.user_id)
    .fetch_optional(db)
    .await?
    .flatten();
    if !password::verify(input.current_password, current).await {
        return Err(ApiError::bad_request(
            "wrong_password",
            "Mật khẩu hiện tại không đúng.",
        ));
    }
    let hash = password::hash(input.new_password).await?;

    let mut tx = db.begin().await?;
    set_password(&mut tx, user.user_id, &hash).await?;
    let revoked = session::revoke_all(&mut *tx, user.user_id, Some(user.session_id)).await?;
    sqlx::query("UPDATE sessions SET reauth_at = now() WHERE id = $1")
        .bind(user.session_id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::User(user.user_id), "auth.password_changed")
            .changes(json!({ "sessions_revoked": revoked }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    identity
        .0
        .mailer
        .send_in_background(mails::password_changed(
            &user.email,
            &user.name,
            identity.0.app_url.as_deref(),
        ));
    Ok(StatusCode::NO_CONTENT)
}

/// Xác nhận lại mật khẩu trước việc nhạy cảm (mời / gỡ thành viên…): có hiệu lực 15 phút trong phiên này.
#[utoipa::path(post, path = "/api/auth/reauth", tag = "auth", request_body = ReauthInput,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 401, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn reauth(
    State(identity): State<Identity>,
    client: ClientInfo,
    user: CurrentUser,
    Json(input): Json<ReauthInput>,
) -> ApiResult<StatusCode> {
    let db = identity.db();
    ratelimit::hit(
        db,
        &format!("reauth:user:{}", user.user_id),
        REAUTH_PER_USER,
    )
    .await?;
    let current: Option<String> = sqlx::query_scalar(
        "SELECT password_hash FROM user_identities WHERE user_id = $1 AND provider = 'password'",
    )
    .bind(user.user_id)
    .fetch_optional(db)
    .await?
    .flatten();
    if !password::verify(input.password, current).await {
        audit::record(
            db,
            Event::new(Actor::User(user.user_id), "auth.reauth_failed").ip(client.ip_string()),
        )
        .await?;
        return Err(ApiError::bad_request(
            "wrong_password",
            "Mật khẩu không đúng.",
        ));
    }
    sqlx::query("UPDATE sessions SET reauth_at = now() WHERE id = $1")
        .bind(user.session_id)
        .execute(db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Các phiên đăng nhập đang còn của tôi.
#[utoipa::path(get, path = "/api/auth/sessions", tag = "auth",
    responses((status = 200, body = Vec<SessionView>), (status = 401, body = ErrorBody)))]
pub async fn list_sessions(
    State(identity): State<Identity>,
    user: CurrentUser,
) -> ApiResult<Json<Vec<SessionView>>> {
    let rows: Vec<SessionView> = sqlx::query_as(
        "SELECT id, created_at, last_seen_at, user_agent, ip, id = $3 AS current FROM sessions
         WHERE user_id = $1 AND expires_at > now()
           AND last_seen_at > now() - make_interval(days => $2)
         ORDER BY last_seen_at DESC",
    )
    .bind(user.user_id)
    .bind(session::IDLE_DAYS)
    .bind(user.session_id)
    .fetch_all(identity.db())
    .await?;
    Ok(Json(rows))
}

/// Đăng xuất 1 phiên của tôi (vd máy lạ).
#[utoipa::path(delete, path = "/api/auth/sessions/{id}", tag = "auth",
    params(("id" = Uuid, Path, description = "Id phiên")),
    responses((status = 204), (status = 401, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn revoke_session(
    State(identity): State<Identity>,
    client: ClientInfo,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let db = identity.db();
    let r = sqlx::query("DELETE FROM sessions WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user.user_id)
        .execute(db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    audit::record(
        db,
        Event::new(Actor::User(user.user_id), "auth.session_revoked")
            .target("session", id)
            .ip(client.ip_string()),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Người đang đăng nhập.
#[utoipa::path(get, path = "/api/me", tag = "auth",
    responses((status = 200, body = MeResponse), (status = 401, body = ErrorBody)))]
pub async fn me(
    State(identity): State<Identity>,
    user: CurrentUser,
) -> ApiResult<Json<MeResponse>> {
    let row: UserRow = sqlx::query_as(
        "SELECT id, email, name, system_role, status, email_verified_at FROM users WHERE id = $1",
    )
    .bind(user.user_id)
    .fetch_one(identity.db())
    .await?;
    Ok(Json(MeResponse { user: row.view() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_rules() {
        assert_eq!(normalize_email("  An@Gmail.COM ").unwrap(), "an@gmail.com");
        for bad in [
            "",
            "an",
            "an@",
            "@gmail.com",
            "an@gmail",
            "a n@gmail.com",
            "a@b@c.vn",
            "a@.vn",
            "a@b.",
        ] {
            assert!(normalize_email(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn name_rules() {
        assert_eq!(validate_name("  Nguyễn   Văn  A ").unwrap(), "Nguyễn Văn A");
        assert!(validate_name("   ").is_err());
        assert!(validate_name(&"a".repeat(101)).is_err());
    }
}
