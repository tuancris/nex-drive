use crate::Tg;
use anyhow::{Result, anyhow, bail};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use grammers_client::SignInError;
use grammers_client::client::PasswordToken;
use grammers_mtsender::InvocationError;
use grammers_session::updates::UpdatesLike;
use grammers_tl_types::{self as tl, enums, functions as f, types};
use nex_core::lang::t;
use std::time::Duration;
use tokio::sync::mpsc::{Receiver, UnboundedReceiver};
use tokio::time::Instant;

#[derive(Debug, Clone)]
pub struct Account {
    pub id: i64,
    pub name: String,
    pub phone: String,
}
#[derive(Debug, Clone)]
pub enum LoginIn {
    Qr,
    Phone(String),
    Code(String),
    Password(String),
}
#[derive(Debug, Clone)]
pub enum LoginOut {
    Qr(String),
    /// `app`: the code went to the user's Telegram app rather than by SMS or call.
    NeedCode { app: bool },
    NeedPassword(String),
    Error(String),
}

enum Step {
    Idle,
    Qr(Instant),
    Code { phone: String, hash: String, app: bool },
    Password(PasswordToken),
}

fn say(e: &InvocationError) -> String {
    let InvocationError::Rpc(r) = e else {
        return format!("{} ({e})", t("Không kết nối được Telegram", "Cannot reach Telegram"));
    };
    if r.is("PHONE_NUMBER_INVALID") {
        t("Số điện thoại không đúng", "Invalid phone number").into()
    } else if r.is("PHONE_CODE_EXPIRED") {
        t("Mã đã hết hạn", "The code has expired").into()
    } else if r.is("PHONE_CODE_*") {
        t("Mã không đúng", "Wrong code").into()
    } else if r.is("API_ID_INVALID") {
        t("api_id hoặc api_hash không đúng", "Invalid api_id or api_hash").into()
    } else if r.code == 420 {
        format!("{} {}s", t("Thử quá nhiều lần, hãy chờ", "Too many attempts, wait"), r.value.unwrap_or(0))
    } else {
        r.to_string()
    }
}

impl Tg {
    /// `None` if not signed in.
    pub async fn me(&self) -> Result<Option<Account>, InvocationError> {
        match self.call(&f::users::GetUsers { id: vec![enums::InputUser::UserSelf] }).await {
            Ok(v) => Ok(v.into_iter().find_map(|u| match u {
                enums::User::User(u) => Some(Account {
                    id: u.id,
                    name: [u.first_name, u.last_name].into_iter().flatten().collect::<Vec<_>>().join(" "),
                    phone: u.phone.unwrap_or_default(),
                }),
                _ => None,
            })),
            Err(InvocationError::Rpc(e)) if e.code == 401 => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Repeats the call on the right DC if Telegram says the account lives elsewhere.
    async fn migrating<R: tl::RemoteCall>(&self, req: &R) -> Result<R::Return, InvocationError> {
        match self.call(req).await {
            Err(InvocationError::Rpc(e)) if e.code == 303 && e.value.is_some() => {
                self.switch_home(e.value.unwrap() as i32).await;
                self.call(req).await
            }
            r => r,
        }
    }

    async fn ask_password(&self, out: &impl Fn(LoginOut)) -> Result<Step, InvocationError> {
        let enums::account::Password::Password(p) = self.call(&f::account::GetPassword {}).await?;
        if p.current_algo.is_none() || p.srp_b.is_none() || p.srp_id.is_none() {
            return Err(InvocationError::Dropped("no password algorithm"));
        }
        let tk = PasswordToken::new(p);
        out(LoginOut::NeedPassword(tk.hint().unwrap_or("").into()));
        Ok(Step::Password(tk))
    }

    /// `None`: sign-in is complete.
    async fn qr(&self, out: &impl Fn(LoginOut)) -> Result<Option<Step>, InvocationError> {
        let req = f::auth::ExportLoginToken { api_id: self.api_id, api_hash: self.api_hash.clone(), except_ids: vec![] };
        let mut r = self.call(&req).await;
        for _ in 0..3 {
            match r {
                Ok(enums::auth::LoginToken::Token(k)) => {
                    out(LoginOut::Qr(format!("tg://login?token={}", B64.encode(&k.token))));
                    // `expires` uses server time and the PC clock may be off, so refresh on a fixed interval only.
                    return Ok(Some(Step::Qr(Instant::now() + Duration::from_secs(25))));
                }
                Ok(enums::auth::LoginToken::MigrateTo(m)) => {
                    self.switch_home(m.dc_id).await;
                    r = self.call(&f::auth::ImportLoginToken { token: m.token }).await;
                }
                Ok(enums::auth::LoginToken::Success(_)) => return Ok(None),
                Err(e) if e.is("SESSION_PASSWORD_NEEDED") => return self.ask_password(out).await.map(Some),
                Err(e) => return Err(e),
            }
        }
        Err(InvocationError::InvalidDc)
    }

    async fn send_code(&self, phone: &str) -> Result<Step> {
        let settings = types::CodeSettings {
            allow_flashcall: false,
            current_number: false,
            allow_app_hash: false,
            allow_missed_call: false,
            allow_firebase: false,
            unknown_number: false,
            logout_tokens: None,
            token: None,
            app_sandbox: None,
        };
        let r = self
            .migrating(&f::auth::SendCode {
                phone_number: phone.into(),
                api_id: self.api_id,
                api_hash: self.api_hash.clone(),
                settings: settings.into(),
            })
            .await
            .map_err(|e| anyhow!(say(&e)))?;
        match r {
            enums::auth::SentCode::Code(c) => Ok(Step::Code {
                phone: phone.into(),
                hash: c.phone_code_hash,
                app: matches!(c.r#type, enums::auth::SentCodeType::App(_)),
            }),
            _ => bail!("{}", t("Telegram không cho đăng nhập bằng mã, hãy quét QR", "Telegram refused code login, use the QR code")),
        }
    }
}

fn is_login_token(u: &UpdatesLike) -> bool {
    let UpdatesLike::Updates(u) = u else { return false };
    let hit = |u: &enums::Update| matches!(u, enums::Update::LoginToken);
    match u {
        enums::Updates::UpdateShort(s) => hit(&s.update),
        enums::Updates::Updates(s) => s.updates.iter().any(hit),
        enums::Updates::Combined(s) => s.updates.iter().any(hit),
        _ => false,
    }
}

/// Runs until sign-in completes. Starts with a QR code or by waiting for a phone number; the user can switch at any time.
pub async fn run_login(
    tg: &Tg,
    updates: &mut Receiver<UpdatesLike>,
    input: &mut UnboundedReceiver<LoginIn>,
    qr: bool,
    out: impl Fn(LoginOut),
) -> Result<Account> {
    let fail = |e: InvocationError| out(LoginOut::Error(say(&e)));
    let mut step = if qr { Step::Qr(Instant::now()) } else { Step::Idle };
    loop {
        let refresh = async {
            match &step {
                Step::Qr(at) => tokio::time::sleep_until(*at).await,
                _ => std::future::pending().await,
            }
        };
        let done = tokio::select! {
            _ = refresh => match tg.qr(&out).await {
                Ok(Some(s)) => { step = s; false }
                Ok(None) => true,
                Err(e) => { fail(e); step = Step::Qr(Instant::now() + Duration::from_secs(8)); false }
            },
            u = updates.recv() => {
                match u {
                    Some(u) if is_login_token(&u) && matches!(step, Step::Qr(_)) => step = Step::Qr(Instant::now()),
                    Some(_) => {}
                    None => tokio::time::sleep(Duration::from_secs(1)).await,
                }
                false
            },
            i = input.recv() => match i.ok_or_else(|| anyhow!("closed"))? {
                LoginIn::Qr => { step = Step::Qr(Instant::now()); false }
                LoginIn::Phone(p) => {
                    step = Step::Idle;
                    let p: String = p.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect();
                    match tg.send_code(&p).await {
                        Ok(s) => {
                            out(LoginOut::NeedCode { app: matches!(s, Step::Code { app: true, .. }) });
                            step = s;
                        }
                        Err(e) => out(LoginOut::Error(e.to_string())),
                    }
                    false
                }
                LoginIn::Code(c) => {
                    let Step::Code { phone, hash, .. } = &step else { continue };
                    let r = tg.call(&f::auth::SignIn {
                        phone_number: phone.clone(),
                        phone_code_hash: hash.clone(),
                        phone_code: Some(c.trim().into()),
                        email_verification: None,
                    }).await;
                    match r {
                        Ok(enums::auth::Authorization::Authorization(_)) => true,
                        Ok(_) => {
                            out(LoginOut::Error(t("Số này chưa có tài khoản Telegram", "No Telegram account for this number").into()));
                            false
                        }
                        Err(e) if e.is("SESSION_PASSWORD_NEEDED") => {
                            match tg.ask_password(&out).await { Ok(s) => step = s, Err(e) => fail(e) }
                            false
                        }
                        Err(e) => { fail(e); false }
                    }
                }
                LoginIn::Password(p) => {
                    let Step::Password(tk) = std::mem::replace(&mut step, Step::Idle) else { continue };
                    match tg.client().check_password(tk, p.as_bytes()).await {
                        Ok(_) => true,
                        Err(e) => {
                            // Every attempt needs fresh SRP parameters.
                            match tg.ask_password(&out).await { Ok(s) => step = s, Err(e) => fail(e) }
                            out(LoginOut::Error(match e {
                                SignInError::InvalidPassword(_) => t("Mật khẩu không đúng", "Wrong password").into(),
                                SignInError::Other(e) => say(&e),
                                e => e.to_string(),
                            }));
                            false
                        }
                    }
                }
            },
        };
        if done {
            return tg.me().await?.ok_or_else(|| anyhow!("{}", t("Đăng nhập không thành công", "Sign-in failed")));
        }
    }
}
