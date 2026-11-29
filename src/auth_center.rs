use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use serde::Serialize;

use crate::asmr;
use crate::auth;
use crate::bangumi::{BangumiUser, Client};
use crate::comic;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthUser {
    pub id: String,
    pub username: String,
    pub nickname: String,
    pub avatar: String,
}

impl From<&BangumiUser> for AuthUser {
    fn from(user: &BangumiUser) -> Self {
        Self {
            id: user.id.to_string(),
            username: user.username.clone(),
            nickname: user.nickname.clone(),
            avatar: user.avatar.clone(),
        }
    }
}

impl From<&asmr::AsmrUser> for AuthUser {
    fn from(user: &asmr::AsmrUser) -> Self {
        Self {
            id: user.id.clone(),
            username: user.name.clone(),
            nickname: user.name.clone(),
            avatar: String::new(),
        }
    }
}

impl From<&comic::ComicUser> for AuthUser {
    fn from(user: &comic::ComicUser) -> Self {
        Self {
            id: user.id.clone(),
            username: user.username.clone(),
            nickname: user.nickname.clone(),
            avatar: String::new(),
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleAuthStatus {
    pub provider: String,
    pub state: &'static str,
    pub token_stored: bool,
    pub user: Option<AuthUser>,
    pub error: Option<String>,
    pub checked_at: Option<i64>,
}

impl ModuleAuthStatus {
    pub fn connected(provider: &str, user: AuthUser, checked_at: Option<i64>) -> Self {
        Self {
            provider: provider.to_string(),
            state: "connected",
            token_stored: true,
            user: Some(user),
            error: None,
            checked_at,
        }
    }

    pub fn signed_out(provider: &str) -> Self {
        Self {
            provider: provider.to_string(),
            state: "signed_out",
            token_stored: false,
            user: None,
            error: None,
            checked_at: None,
        }
    }

    pub fn unavailable(
        provider: &str,
        state: &'static str,
        token_stored: bool,
        error: String,
        checked_at: Option<i64>,
    ) -> Self {
        Self {
            provider: provider.to_string(),
            state,
            token_stored,
            user: None,
            error: Some(error),
            checked_at,
        }
    }
}

trait AuthProvider: Send + Sync {
    fn id(&self) -> &str;
    fn status(&self) -> ModuleAuthStatus;
    fn logout(&self) -> Result<()>;
}

struct BangumiAuth {
    client: Arc<Client>,
}

impl AuthProvider for BangumiAuth {
    fn id(&self) -> &str {
        "bangumi"
    }

    fn status(&self) -> ModuleAuthStatus {
        if !self.client.has_access_token() {
            match auth::load_token() {
                Ok(Some(token)) => self.client.set_access_token(Some(token)),
                Ok(None) => {
                    let error = self.client.auth_error();
                    let state = if error.is_some() {
                        "expired"
                    } else {
                        "signed_out"
                    };
                    return ModuleAuthStatus::unavailable(
                        self.id(),
                        state,
                        false,
                        error.unwrap_or_default(),
                        self.client.auth_checked_at(),
                    );
                }
                Err(error) => {
                    return ModuleAuthStatus::unavailable(
                        self.id(),
                        "error",
                        false,
                        error.to_string(),
                        self.client.auth_checked_at(),
                    );
                }
            }
        }
        match self.client.me() {
            Ok(user) => ModuleAuthStatus::connected(
                self.id(),
                AuthUser::from(&user),
                self.client.auth_checked_at(),
            ),
            Err(error) => {
                let invalidated =
                    !self.client.has_access_token() && self.client.auth_error().is_some();
                let (state, token_stored, message) = if invalidated {
                    match auth::clear_token() {
                        Ok(()) => ("expired", false, error.to_string()),
                        Err(clear_error) => ("error", true, format!("{error}；{clear_error}")),
                    }
                } else {
                    ("error", true, error.to_string())
                };
                ModuleAuthStatus::unavailable(
                    self.id(),
                    state,
                    token_stored,
                    message,
                    self.client.auth_checked_at(),
                )
            }
        }
    }

    fn logout(&self) -> Result<()> {
        auth::clear_token()?;
        self.client.set_access_token(None);
        Ok(())
    }
}

struct AsmrAuth {
    client: Arc<asmr::Client>,
}

impl AuthProvider for AsmrAuth {
    fn id(&self) -> &str {
        "asmr"
    }

    fn status(&self) -> ModuleAuthStatus {
        let stored = self.client.has_access_token();
        match self.client.auth_status() {
            Ok(auth) if auth.logged_in => {
                ModuleAuthStatus::connected(self.id(), AuthUser::from(&auth.user), now_secs())
            }
            Ok(_) if stored => {
                let _ = auth::clear_asmr_token();
                self.client.clear_token();
                ModuleAuthStatus::unavailable(
                    self.id(),
                    "expired",
                    false,
                    "ASMR 登录已失效，请重新登录".to_string(),
                    now_secs(),
                )
            }
            Ok(_) => ModuleAuthStatus::signed_out(self.id()),
            Err(error) => ModuleAuthStatus::unavailable(
                self.id(),
                "error",
                stored,
                error.to_string(),
                now_secs(),
            ),
        }
    }

    fn logout(&self) -> Result<()> {
        auth::clear_asmr_token()?;
        self.client.clear_token();
        Ok(())
    }
}

struct ComicAuth {
    client: Arc<comic::Client>,
}

impl AuthProvider for ComicAuth {
    fn id(&self) -> &str {
        "comic"
    }

    fn status(&self) -> ModuleAuthStatus {
        let status = self.client.auth_status();
        if status.connected {
            if let Some(user) = status.user.as_ref() {
                return ModuleAuthStatus::connected(self.id(), AuthUser::from(user), now_secs());
            }
        }
        if status.expired {
            let _ = auth::clear_comic_session();
            return ModuleAuthStatus::unavailable(
                self.id(),
                "expired",
                false,
                status
                    .error
                    .unwrap_or_else(|| "18comic 登录已失效，请重新登录".to_string()),
                now_secs(),
            );
        }
        if let Some(error) = status.error {
            return ModuleAuthStatus::unavailable(
                self.id(),
                "error",
                status.token_stored,
                error,
                now_secs(),
            );
        }
        ModuleAuthStatus::signed_out(self.id())
    }

    fn logout(&self) -> Result<()> {
        let cleared = auth::clear_comic_session();
        self.client.clear_session();
        cleared
    }
}

pub struct AuthCenter {
    providers: Vec<Box<dyn AuthProvider>>,
    startup_errors: Vec<(&'static str, String)>,
}

impl AuthCenter {
    pub fn new(
        bangumi: Arc<Client>,
        asmr: Arc<asmr::Client>,
        comic: Arc<comic::Client>,
        bangumi_error: Option<String>,
        asmr_error: Option<String>,
        comic_error: Option<String>,
    ) -> Self {
        let startup_errors = [
            ("bangumi", bangumi_error),
            ("asmr", asmr_error),
            ("comic", comic_error),
        ]
        .into_iter()
        .filter_map(|(provider, error)| error.map(|error| (provider, error)))
        .collect();
        Self {
            providers: vec![
                Box::new(BangumiAuth { client: bangumi }),
                Box::new(AsmrAuth { client: asmr }),
                Box::new(ComicAuth { client: comic }),
            ],
            startup_errors,
        }
    }

    #[cfg(test)]
    fn with_providers(providers: Vec<Box<dyn AuthProvider>>) -> Self {
        Self {
            providers,
            startup_errors: Vec::new(),
        }
    }

    pub fn overview(&self) -> Vec<ModuleAuthStatus> {
        self.providers
            .iter()
            .map(|provider| provider.status())
            .collect()
    }

    pub fn status(&self, provider: &str) -> Result<ModuleAuthStatus> {
        self.providers
            .iter()
            .find(|candidate| candidate.id() == provider)
            .map(|candidate| candidate.status())
            .ok_or_else(|| anyhow::anyhow!("不支持的认证模块: {provider}"))
    }

    pub fn logout(&self, provider: &str) -> Result<ModuleAuthStatus> {
        let candidate = self
            .providers
            .iter()
            .find(|candidate| candidate.id() == provider)
            .ok_or_else(|| anyhow::anyhow!("不支持的认证模块: {provider}"))?;
        candidate.logout()?;
        Ok(ModuleAuthStatus::signed_out(provider))
    }

    pub fn startup_error(&self, provider: &str) -> Option<String> {
        self.startup_errors
            .iter()
            .find(|(id, _)| *id == provider)
            .map(|(_, error)| error.clone())
    }
}

fn now_secs() -> Option<i64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    struct FakeProvider {
        id: &'static str,
        logouts: Arc<Mutex<Vec<&'static str>>>,
    }

    impl AuthProvider for FakeProvider {
        fn id(&self) -> &str {
            self.id
        }

        fn status(&self) -> ModuleAuthStatus {
            ModuleAuthStatus::signed_out(self.id)
        }

        fn logout(&self) -> Result<()> {
            self.logouts.lock().unwrap().push(self.id);
            Ok(())
        }
    }

    #[test]
    fn logout_only_reaches_the_selected_provider() {
        let logouts = Arc::new(Mutex::new(Vec::new()));
        let center = AuthCenter::with_providers(vec![
            Box::new(FakeProvider {
                id: "bangumi",
                logouts: logouts.clone(),
            }),
            Box::new(FakeProvider {
                id: "asmr",
                logouts: logouts.clone(),
            }),
        ]);

        let status = center.logout("asmr").unwrap();

        assert_eq!(status.provider, "asmr");
        assert_eq!(*logouts.lock().unwrap(), vec!["asmr"]);
        assert!(center.logout("unknown").is_err());
        assert_eq!(*logouts.lock().unwrap(), vec!["asmr"]);
    }

    #[test]
    fn signed_out_status_has_no_identity_or_token() {
        let status = ModuleAuthStatus::signed_out("asmr");
        assert_eq!(status.provider, "asmr");
        assert_eq!(status.state, "signed_out");
        assert!(!status.token_stored);
        assert!(status.user.is_none());
        assert!(status.error.is_none());
    }

    #[test]
    fn failed_validation_can_retain_token_without_exposing_it() {
        let status = ModuleAuthStatus::unavailable(
            "bangumi",
            "error",
            true,
            "network unavailable".into(),
            Some(123),
        );
        assert_eq!(status.state, "error");
        assert!(status.token_stored);
        assert_eq!(status.checked_at, Some(123));
        let json = serde_json::to_value(status).unwrap();
        assert!(json.get("token").is_none());
        assert_eq!(json["provider"], "bangumi");
    }
}
