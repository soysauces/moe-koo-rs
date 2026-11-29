use anyhow::{Context, Result};
use keyring::{Entry, Error};

const SERVICE: &str = "dev.moe-koo.rs";
const LEGACY_SERVICE: &str = "dev.bangumi.rs";
const ACCOUNT: &str = "bangumi-access-token";
const ASMR_ACCOUNT: &str = "asmr-access-token";
const COMIC_SESSION_ACCOUNT: &str = "comic-session";

fn read_token(service: &str, account: &str) -> Result<Option<String>> {
    let entry = Entry::new(service, account).context("无法打开系统凭据管理器")?;
    match entry.get_password() {
        Ok(token) => Ok(normalize_token(&token)?),
        Err(Error::NoEntry) => Ok(None),
        Err(error) => Err(anyhow::Error::new(error).context("无法读取登录令牌")),
    }
}

fn read_secret(service: &str, account: &str) -> Result<Option<String>> {
    let entry = Entry::new(service, account).context("无法打开系统凭据管理器")?;
    match entry.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(Error::NoEntry) => Ok(None),
        Err(error) => Err(anyhow::Error::new(error).context("无法读取已保存的登录信息")),
    }
}

pub fn load_token() -> Result<Option<String>> {
    if let Some(token) = read_token(SERVICE, ACCOUNT)? {
        return Ok(Some(token));
    }
    read_token(LEGACY_SERVICE, ACCOUNT)
}

pub fn load_asmr_token() -> Result<Option<String>> {
    read_token(SERVICE, ASMR_ACCOUNT)
}

pub fn save_asmr_token(token: &str) -> Result<()> {
    let token = normalize_token(token)?.context("ASMR 登录令牌无效")?;
    Entry::new(SERVICE, ASMR_ACCOUNT)
        .context("无法打开系统凭据管理器")?
        .set_password(&token)
        .context("无法保存 ASMR 登录令牌")
}

pub fn clear_asmr_token() -> Result<()> {
    let entry = Entry::new(SERVICE, ASMR_ACCOUNT).context("无法打开系统凭据管理器")?;
    match entry.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(error) => Err(anyhow::Error::new(error).context("无法删除 ASMR 登录令牌")),
    }
}

/// The 18comic session is a compact JSON document kept in the OS credential store.
pub fn load_comic_session() -> Result<Option<String>> {
    read_secret(SERVICE, COMIC_SESSION_ACCOUNT)
}

pub fn save_comic_session(value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 8192 {
        anyhow::bail!("18comic 登录状态格式无效");
    }
    Entry::new(SERVICE, COMIC_SESSION_ACCOUNT)
        .context("无法打开系统凭据管理器")?
        .set_password(value)
        .context("无法保存 18comic 登录状态")
}

pub fn clear_comic_session() -> Result<()> {
    let entry = Entry::new(SERVICE, COMIC_SESSION_ACCOUNT).context("无法打开系统凭据管理器")?;
    match entry.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(error) => Err(anyhow::Error::new(error).context("无法删除 18comic 登录状态")),
    }
}

pub fn save_token(token: &str) -> Result<()> {
    let token = normalize_token(token)?.context("请输入 Bangumi 个人访问令牌")?;
    Entry::new(SERVICE, ACCOUNT)
        .context("无法打开系统凭据管理器")?
        .set_password(&token)
        .context("无法保存 Bangumi 登录令牌")
}

pub fn clear_token() -> Result<()> {
    for service in [SERVICE, LEGACY_SERVICE] {
        let entry = Entry::new(service, ACCOUNT).context("无法打开系统凭据管理器")?;
        match entry.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => {}
            Err(error) => Err(anyhow::Error::new(error).context("无法删除 Bangumi 登录令牌"))?,
        }
    }
    Ok(())
}

pub fn normalize_token(raw: &str) -> Result<Option<String>> {
    let token = raw.trim();
    if token.is_empty() {
        return Ok(None);
    }
    if token.len() < 16 || token.len() > 1024 || token.chars().any(char::is_whitespace) {
        anyhow::bail!("登录令牌格式不正确，请粘贴完整的访问令牌");
    }
    Ok(Some(token.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_is_trimmed_without_changing_contents() {
        assert_eq!(
            normalize_token("  abcdef1234567890  ").unwrap(),
            Some("abcdef1234567890".to_string())
        );
    }

    #[test]
    fn empty_token_is_treated_as_missing() {
        assert_eq!(normalize_token(" \n\t ").unwrap(), None);
    }

    #[test]
    fn malformed_tokens_are_rejected() {
        assert!(normalize_token("short").is_err());
        assert!(normalize_token("abcdefghijklmnop qrstuv").is_err());
    }
}
