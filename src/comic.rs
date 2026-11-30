//! 18comic (禁漫天堂) browse, search, account and permanent page cache.
//!
//! The module talks to the same JSON endpoints used by the 18comic mobile
//! application. Responses are JSON envelopes whose `data` field may be an
//! AES-256-ECB encrypted, base64 encoded JSON string. Page images on the CDN
//! are split into horizontal strips for newer albums; every image is restored
//! before it is written to the permanent on-disk cache.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aes::cipher::{BlockCipherDecrypt, KeyInit};
use aes::{Aes256, Block};
use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD as BASE64, URL_SAFE as BASE64_URL};
use image::codecs::jpeg::JpegEncoder;
use image::{ImageFormat, RgbImage};
use reqwest::blocking::Client as HttpClient;
use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, COOKIE, HeaderMap, HeaderValue, REFERER, USER_AGENT,
};
use reqwest::{StatusCode, Url};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

const APP_VERSION: &str = "2.1.13";
const TOKEN_SECRET: &str = "185Hcomic3PAPP7R";
const SERVER_LIST_SECRET: &str = "diosfjckwpqpdfjkvnqQjsik";
const SERVER_LIST_URLS: [&str; 3] = [
    "https://rup4a04-c02.tos-cn-hongkong.bytepluses.com/newsvr-2025.txt",
    "https://rup4a04-c01.tos-ap-southeast-1.bytepluses.com/newsvr-2025.txt",
    "https://rup4a04-c03.tos-cn-beijing.bytepluses.com.cn/newsvr-2025.txt",
];
const PAGE_SIZE: u32 = 80;
/// Extensions the page cache can contain. `page_path` checks them in order.
const PAGE_EXTENSIONS: [&str; 6] = ["jpg", "gif", "webp", "png", "avif", "jpeg"];
/// Extensions the cover cache can contain.
const COVER_EXTENSIONS: [&str; 5] = ["jpg", "webp", "png", "gif", "avif"];
/// Parallelism used when prefetching a whole chapter.
const CACHE_WORKERS: usize = 4;
/// Albums below this chapter id are served without strip scrambling.
const SCRAMBLE_ID: u64 = 220_980;
const SCRAMBLE_268850: u64 = 268_850;
const SCRAMBLE_421926: u64 = 421_926;
pub const DEFAULT_MIRRORS: [&str; 4] = [
    "18comic.ink",
    "18comic.vip",
    "jmcomic-zzz.one",
    "jmcomic-zzz.org",
];
const USER_AGENT_VALUE: &str = "Mozilla/5.0 (Linux; Android 9; V1938CT Build/PQ3A.190705.11211812; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/91.0.4472.114 Safari/537.36";
const API_TIMEOUT: Duration = Duration::from_secs(35);
/// Per-host budget inside `api_request`; keeps one dead node from eating the
/// whole overall timeout.
const API_HOST_TIMEOUT: Duration = Duration::from_secs(12);
const AUTH_TIMEOUT: Duration = Duration::from_secs(12);
const IMAGE_TIMEOUT: Duration = Duration::from_secs(60);
/// Per-CDN-candidate budget; a dead host is skipped quickly.
const IMAGE_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(15);

/// API nodes published by the app. The first working host is kept in front.
const DEFAULT_API_HOSTS: [&str; 6] = [
    "www.cdnhjk.net",
    "www.cdnutc.cc",
    "www.cdngwc.net",
    "www.cdngwc.club",
    "www.cdngwc.cc",
    "18comic.ink",
];

const IMAGE_HOSTS: [&str; 8] = [
    "cdn-msp.jmapiproxy1.cc",
    "cdn-msp.jmapiproxy2.cc",
    "cdn-msp2.jmapiproxy2.cc",
    "cdn-msp3.jmapiproxy2.cc",
    "cdn-msp.jmapinodeudzn.net",
    "cdn-msp3.jmapinodeudzn.net",
    "cdn-msp.18comic.ink",
    "cdn-msp.18comic.vip",
];

const STATUS_TAGS: [&str; 6] = ["連載中", "连载中", "連載", "连载", "完結", "完结"];

/// A login session. `jwt` and `cookie` are credentials and are never logged.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicSession {
    #[serde(default)]
    pub uid: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub jwt: String,
    #[serde(default)]
    pub cookie: String,
}

impl ComicSession {
    pub fn from_stored(raw: &str) -> Result<Self> {
        let session: Self =
            serde_json::from_str(raw).context("18comic 登录状态格式无效，请重新登录")?;
        ensure!(
            !session.uid.is_empty() && session.uid.len() <= 64,
            "18comic 登录状态缺少用户 ID"
        );
        ensure!(
            !session.jwt.is_empty() || !session.cookie.is_empty(),
            "18comic 登录状态缺少会话令牌"
        );
        Ok(session)
    }

    pub fn to_stored(&self) -> Result<String> {
        serde_json::to_string(self).context("序列化 18comic 登录状态失败")
    }

    fn user(&self) -> ComicUser {
        ComicUser {
            id: self.uid.clone(),
            username: self.username.clone(),
            nickname: if self.nickname.is_empty() {
                self.username.clone()
            } else {
                self.nickname.clone()
            },
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicUser {
    pub id: String,
    pub username: String,
    pub nickname: String,
}

#[derive(Clone, Default)]
pub struct ComicAuthStatus {
    pub connected: bool,
    pub expired: bool,
    pub token_stored: bool,
    pub user: Option<ComicUser>,
    pub error: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub cover_url: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicList {
    pub items: Vec<ComicItem>,
    pub page: u32,
    pub page_size: u32,
    pub has_more: bool,
    pub cached: bool,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicRankingPeriod {
    pub value: u32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub time: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicRankingItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub cover_url: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub likes: u64,
    #[serde(default)]
    pub views: u64,
    #[serde(default)]
    pub comments: u64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicRanking {
    pub kind: String,
    pub tab: String,
    pub period: u32,
    #[serde(default)]
    pub periods: Vec<ComicRankingPeriod>,
    #[serde(default)]
    pub items: Vec<ComicRankingItem>,
    #[serde(default)]
    pub cached: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicChapterItem {
    pub id: String,
    pub title: String,
    pub order: u32,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicAlbum {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub works: Vec<String>,
    #[serde(default)]
    pub actors: Vec<String>,
    #[serde(default)]
    pub cover_url: String,
    #[serde(default)]
    pub chapters: Vec<ComicChapterItem>,
    #[serde(default)]
    pub cached: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicPageState {
    pub index: usize,
    pub cached: bool,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicChapter {
    pub id: String,
    pub page_count: usize,
    pub pages: Vec<ComicPageState>,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicPage {
    pub index: usize,
    pub url: String,
    pub cached: bool,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicCheckin {
    pub message: String,
    pub already: bool,
    pub date: Option<String>,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicCacheReport {
    pub total: usize,
    pub cached: usize,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChapterInfo {
    images: Vec<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredConfig {
    #[serde(default)]
    mirror: String,
    #[serde(default)]
    api_hosts: Vec<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicConfig {
    /// Website/CDN mirror used for covers and relative image paths.
    pub mirror: String,
    /// Preset mirrors offered by the desktop UI.
    pub mirrors: Vec<String>,
    /// User-configured API nodes; empty means automatic discovery/fallbacks.
    pub api_hosts: Vec<String>,
    /// The API nodes currently in use, in attempt order.
    pub effective_api_hosts: Vec<String>,
}

#[derive(Default, Deserialize)]
struct ServerList {
    #[serde(rename = "Server", default)]
    server: Vec<String>,
}

#[derive(Clone)]
pub struct Client {
    http: HttpClient,
    cache_root: PathBuf,
    session: Arc<RwLock<Option<ComicSession>>>,
    api_hosts: Arc<RwLock<Vec<String>>>,
    mirror: Arc<RwLock<String>>,
    custom_api_hosts: Arc<RwLock<Vec<String>>>,
    custom_api: Arc<RwLock<bool>>,
}

#[derive(Clone, Copy)]
enum ApiMethod {
    Get,
    Post,
}

impl Client {
    pub fn new(proxy: Option<&str>, cache_dir: &Path) -> Result<Self> {
        let cache_root = cache_dir.join("comic");
        fs::create_dir_all(cache_root.join("metadata"))
            .context("无法创建 18comic 元数据缓存目录")?;
        fs::create_dir_all(cache_root.join("media")).context("无法创建 18comic 图片缓存目录")?;
        fs::create_dir_all(cache_root.join("covers"))
            .context("无法创建 18comic 封面缓存目录")?;

        let mut builder = HttpClient::builder()
            .user_agent(USER_AGENT_VALUE)
            .connect_timeout(Duration::from_secs(15))
            .timeout(IMAGE_TIMEOUT)
            .redirect(reqwest::redirect::Policy::limited(10));
        if let Some(proxy) = proxy.filter(|value| !value.trim().is_empty()) {
            builder = builder
                .proxy(reqwest::Proxy::all(proxy.trim()).map_err(|_| anyhow!("18comic 代理地址无效"))?);
        } else {
            // 系统代理可能把部分镜像节点转到会返回空章节数据的线路；
            // 节点访问默认走直连，需要代理时使用 --proxy 显式指定。
            builder = builder.no_proxy();
        }

        let stored: StoredConfig = read_json(&cache_root.join("config.json")).unwrap_or_default();
        let mirror = env_mirror()
            .or_else(|| normalize_host(&stored.mirror))
            .unwrap_or_else(|| DEFAULT_MIRRORS[0].to_string());

        let mut custom_hosts = env_api_hosts();
        if custom_hosts.is_empty() {
            let mut stored_hosts = Vec::new();
            for host in &stored.api_hosts {
                if let Some(host) = normalize_host(host) {
                    if !stored_hosts.contains(&host) {
                        stored_hosts.push(host);
                    }
                }
            }
            custom_hosts = stored_hosts;
        }
        let has_custom_hosts = !custom_hosts.is_empty();
        let effective_hosts = if has_custom_hosts {
            custom_hosts.clone()
        } else {
            default_api_hosts()
        };

        let client = Self {
            http: builder.build().context("无法初始化 18comic 网络客户端")?,
            cache_root,
            session: Arc::new(RwLock::new(None)),
            api_hosts: Arc::new(RwLock::new(effective_hosts)),
            mirror: Arc::new(RwLock::new(mirror)),
            custom_api_hosts: Arc::new(RwLock::new(custom_hosts)),
            custom_api: Arc::new(RwLock::new(has_custom_hosts)),
        };
        if !has_custom_hosts {
            Self::discover_hosts_in_background(
                client.http.clone(),
                client.api_hosts.clone(),
                client.custom_api.clone(),
            );
        }
        Ok(client)
    }

    pub fn config(&self) -> ComicConfig {
        let mirror = self.mirror();
        let mut mirrors: Vec<String> = DEFAULT_MIRRORS
            .iter()
            .map(|mirror| mirror.to_string())
            .collect();
        if !mirrors.iter().any(|candidate| candidate == &mirror) {
            mirrors.insert(0, mirror.clone());
        }
        ComicConfig {
            mirror,
            mirrors,
            api_hosts: self
                .custom_api_hosts
                .read()
                .map(|hosts| hosts.clone())
                .unwrap_or_default(),
            effective_api_hosts: self.host_snapshot(),
        }
    }

    pub fn save_config(&self, mirror: &str, api_hosts: &[String]) -> Result<ComicConfig> {
        let mirror = if mirror.trim().is_empty() {
            DEFAULT_MIRRORS[0].to_string()
        } else {
            normalize_host(mirror)
                .with_context(|| format!("18comic 镜像网址无效: {}", mirror.trim()))?
        };

        let mut custom_hosts = Vec::new();
        for raw in api_hosts {
            let raw = raw.trim();
            if raw.is_empty() {
                continue;
            }
            let host = normalize_host(raw)
                .with_context(|| format!("18comic API 节点无效: {raw}"))?;
            if !custom_hosts.contains(&host) {
                custom_hosts.push(host);
            }
        }

        let stored = StoredConfig {
            mirror: mirror.clone(),
            api_hosts: custom_hosts.clone(),
        };
        write_json(&self.cache_root.join("config.json"), &stored)?;

        if let Ok(mut current) = self.mirror.write() {
            *current = mirror;
        }
        let has_custom_hosts = !custom_hosts.is_empty();
        if let Ok(mut current) = self.custom_api_hosts.write() {
            *current = custom_hosts.clone();
        }
        if let Ok(mut custom) = self.custom_api.write() {
            *custom = has_custom_hosts;
        }
        if has_custom_hosts {
            if let Ok(mut hosts) = self.api_hosts.write() {
                *hosts = custom_hosts;
            }
        } else if let Ok(mut hosts) = self.api_hosts.write() {
            *hosts = default_api_hosts();
            drop(hosts);
            Self::discover_hosts_in_background(
                self.http.clone(),
                self.api_hosts.clone(),
                self.custom_api.clone(),
            );
        }

        Ok(self.config())
    }

    fn mirror(&self) -> String {
        self.mirror
            .read()
            .map(|mirror| mirror.clone())
            .unwrap_or_else(|_| DEFAULT_MIRRORS[0].to_string())
    }

    /// The app publishes its current API nodes in an encrypted text file. Discovery
    /// runs in the background so the bundled fallbacks stay usable when it fails.
    fn discover_hosts_in_background(
        http: HttpClient,
        api_hosts: Arc<RwLock<Vec<String>>>,
        custom_api: Arc<RwLock<bool>>,
    ) {
        let _ = thread::Builder::new()
            .name("18comic-host-discovery".into())
            .spawn(move || {
                let mut discovered = Vec::new();
                for url in SERVER_LIST_URLS {
                    let Ok(response) =
                        http.get(url).timeout(Duration::from_secs(8)).send()
                    else {
                        continue;
                    };
                    if !response.status().is_success() {
                        continue;
                    }
                    let Ok(text) = response.text() else {
                        continue;
                    };
                    let text = text.trim_start_matches('\u{feff}').trim();
                    if text.is_empty() {
                        continue;
                    }
                    let Ok(ciphertext) = BASE64
                        .decode(text)
                        .or_else(|_| BASE64_URL.decode(text))
                    else {
                        continue;
                    };
                    let key = md5_hex(SERVER_LIST_SECRET.as_bytes());
                    let Ok(plain) = aes256_ecb_decrypt(key.as_bytes(), &ciphertext)
                    else {
                        continue;
                    };
                    let Ok(plain) = String::from_utf8(plain) else {
                        continue;
                    };
                    let Ok(list) = serde_json::from_str::<ServerList>(&plain) else {
                        continue;
                    };
                    for host in list.server {
                        if let Some(host) = normalize_host(&host) {
                            if !discovered.contains(&host) {
                                discovered.push(host);
                            }
                        }
                    }
                    if !discovered.is_empty() {
                        break;
                    }
                }

                if discovered.is_empty() {
                    return;
                }
                if custom_api.read().map(|custom| *custom).unwrap_or(false) {
                    return;
                }
                if let Ok(mut hosts) = api_hosts.write() {
                    let mut merged = Vec::new();
                    for host in discovered.into_iter().chain(hosts.iter().cloned()) {
                        if !merged.contains(&host) {
                            merged.push(host);
                        }
                    }
                    *hosts = merged;
                }
            });
    }

    pub fn set_session(&self, session: Option<ComicSession>) {
        if let Ok(mut current) = self.session.write() {
            *current = session;
        }
    }

    pub fn clear_session(&self) {
        self.set_session(None);
    }

    pub fn session(&self) -> Option<ComicSession> {
        self.session.read().ok().and_then(|session| session.clone())
    }

    pub fn login(&self, username: &str, password: &str) -> Result<ComicSession> {
        let username = username.trim();
        ensure!(
            !username.is_empty() && username.len() <= 160,
            "请输入有效的 18comic 账号"
        );
        ensure!(
            !password.is_empty() && password.len() <= 1024,
            "请输入有效的 18comic 密码"
        );

        let form = [
            ("username", username.to_string()),
            ("password", password.to_string()),
        ];
        let (timestamp, text, _host) = self.api_request(
            ApiMethod::Post,
            "/login",
            &[],
            Some(&form),
            false,
            TOKEN_SECRET,
            API_TIMEOUT,
        )?;
        let data = self.decode_api_payload(&text, &timestamp)?;
        let object = data
            .as_object()
            .context("18comic 登录响应格式异常，请稍后重试")?;
        let uid = value_text(object.get("uid")).context("18comic 登录响应缺少用户 ID")?;
        let jwt = value_text(object.get("jwttoken"))
            .or_else(|| value_text(object.get("jwt")))
            .or_else(|| value_text(object.get("token")))
            .unwrap_or_default();
        let cookie = value_text(object.get("s"))
            .or_else(|| value_text(object.get("AVS")))
            .or_else(|| value_text(object.get("avs")))
            .unwrap_or_default();
        ensure!(
            !jwt.is_empty() || !cookie.is_empty(),
            "18comic 登录响应缺少会话令牌，请稍后重试"
        );

        let session = ComicSession {
            uid,
            username: username.to_string(),
            nickname: value_text(object.get("username"))
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| username.to_string()),
            jwt,
            cookie,
        };
        self.set_session(Some(session.clone()));
        Ok(session)
    }

    pub fn auth_status(&self) -> ComicAuthStatus {
        let Some(session) = self.session() else {
            return ComicAuthStatus::default();
        };
        if session.jwt.is_empty() && session.cookie.is_empty() {
            return ComicAuthStatus::default();
        }

        match self.daily(&session.uid, AUTH_TIMEOUT) {
            Ok(_) => ComicAuthStatus {
                connected: true,
                expired: false,
                token_stored: true,
                user: Some(session.user()),
                error: None,
            },
            Err(error) if is_auth_error(&error) => {
                self.clear_session();
                ComicAuthStatus {
                    connected: false,
                    expired: true,
                    token_stored: false,
                    user: None,
                    error: Some("18comic 登录已失效，请重新登录".to_string()),
                }
            }
            Err(error) => ComicAuthStatus {
                connected: false,
                expired: false,
                token_stored: true,
                user: None,
                error: Some(error.to_string()),
            },
        }
    }

    pub fn check_in(&self) -> Result<ComicCheckin> {
        let session = self
            .session()
            .context("请先登录 18comic 账号后再签到")?;
        let daily = self.daily(&session.uid, API_TIMEOUT)?;
        let daily_id = value_text(daily.get("daily_id"))
            .or_else(|| value_text(daily.get("id")))
            .context("18comic 签到信息缺少 daily_id")?;

        let form = [
            ("user_id", session.uid.clone()),
            ("daily_id", daily_id),
        ];
        let (timestamp, text, _host) = self.api_request(
            ApiMethod::Post,
            "/daily_chk",
            &[],
            Some(&form),
            true,
            TOKEN_SECRET,
            API_TIMEOUT,
        )?;
        let data = self.decode_api_payload(&text, &timestamp)?;
        let message = value_text(data.get("msg"))
            .or_else(|| value_text(data.get("message")))
            .unwrap_or_else(|| "签到完成".to_string());
        let status_ok = value_text(data.get("status"))
            .is_some_and(|value| value.eq_ignore_ascii_case("ok"));
        let already = ["已经签到", "已签到", "已經簽到", "今天已", "重复签到", "重複簽到"]
            .iter()
            .any(|keyword| message.contains(keyword));
        let success = !already
            && (status_ok
                || message.contains("Jcoin")
                || message.contains("EXP")
                || message.contains("成功"));
        if !already && !success {
            bail!("18comic 签到失败：{message}");
        }

        Ok(ComicCheckin {
            message,
            already,
            date: value_text(data.get("date"))
                .or_else(|| value_text(data.get("sign_date")))
                .or_else(|| value_text(data.get("date_str"))),
        })
    }

    fn daily(&self, user_id: &str, timeout: Duration) -> Result<Value> {
        self.api_json(
            "/daily",
            &[("user_id", user_id.to_string())],
            true,
            timeout,
        )
    }

    /// Weekly (`week`) or monthly (`month`) curated ranking pages.
    ///
    /// The curated "每周必看 / 每月必看" lists only exist as server rendered
    /// HTML on the mirror, so this reads that page instead of the JSON API.
    /// `period` 0 means the current issue.
    pub fn ranking(&self, kind: &str, tab: &str, period: u32, refresh: bool) -> Result<ComicRanking> {
        ensure!(
            matches!(kind, "week" | "month"),
            "不支持的 18comic 榜单: {kind}"
        );
        ensure!(
            matches!(tab, "manga" | "hanman" | "another"),
            "不支持的 18comic 榜单分类: {tab}"
        );
        ensure!(kind == "month" || tab != "hanman", "每周必看没有韩漫分类");
        ensure!(period <= 10_000, "18comic 榜单期数无效");

        let cache_file = self.metadata_path(&format!("ranking-{kind}-{tab}-{period}"));
        let mirror = self.mirror();
        if !refresh {
            if let Some(mut cached) = read_json::<ComicRanking>(&cache_file) {
                if !cached.items.is_empty() {
                    cached.cached = true;
                    for item in &mut cached.items {
                        item.cover_url = cover_url(&item.id, &mirror);
                    }
                    return Ok(cached);
                }
            }
        }

        let html = self.fetch_ranking_html(kind, tab, period)?;
        let mut ranking = parse_ranking(&html, kind, tab, period, &mirror)?;
        ranking.cached = false;
        if !ranking.items.is_empty() {
            write_json(&cache_file, &ranking)?;
        }
        Ok(ranking)
    }

    pub fn search(&self, keyword: &str, page: u32, refresh: bool) -> Result<ComicList> {
        let keyword = keyword.trim();
        ensure!(!keyword.is_empty(), "请输入搜索关键词");
        ensure!(keyword.len() <= 160, "18comic 搜索关键词过长");
        ensure!((1..=2000).contains(&page), "18comic 搜索页码无效");

        // JM123 / 123 opens the album directly, matching the website behavior.
        let id_candidate = keyword
            .strip_prefix("JM")
            .or_else(|| keyword.strip_prefix("jm"))
            .unwrap_or(keyword);
        if !id_candidate.is_empty()
            && id_candidate.len() <= 20
            && id_candidate.chars().all(|character| character.is_ascii_digit())
        {
            if let Ok(album) = self.album(id_candidate, refresh) {
                return Ok(ComicList {
                    items: vec![album.to_item()],
                    page: 1,
                    page_size: PAGE_SIZE,
                    has_more: false,
                    cached: album.cached,
                });
            }
        }

        let query = [
            ("search_query", keyword.to_string()),
            ("o", "mr".to_string()),
            ("search_type", "site".to_string()),
            ("page", page.to_string()),
        ];
        let key = format!("search-{}-{page}", md5_hex(keyword.as_bytes()));
        self.load_list("/search", &query, page, &key, refresh)
    }

    fn load_list(
        &self,
        path: &str,
        query: &[(&str, String)],
        page: u32,
        cache_key: &str,
        refresh: bool,
    ) -> Result<ComicList> {
        let cache_file = self.metadata_path(cache_key);
        let mirror = self.mirror();
        if !refresh {
            if let Some(mut cached) = read_json::<ComicList>(&cache_file) {
                if cached.items.is_empty() {
                    // 服务端偶尔会返回空榜单；不要让它变成永久空缓存。
                    let _ = fs::remove_file(&cache_file);
                } else {
                    for item in &mut cached.items {
                        item.cover_url = cover_url(&item.id, &mirror);
                    }
                    cached.cached = true;
                    return Ok(cached);
                }
            }
        }

        let data = self.api_json(path, query, false, API_TIMEOUT)?;
        let mut list = self.parse_list(&data, page, &mirror)?;
        list.cached = false;
        if !list.items.is_empty() {
            write_json(&cache_file, &list)?;
        }
        Ok(list)
    }

    fn fetch_ranking_html(&self, kind: &str, tab: &str, period: u32) -> Result<String> {
        let path = format!("/{kind}/{period}?type={tab}");
        let mut candidates = vec![self.mirror()];
        for host in self.host_snapshot() {
            if !candidates
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(&host))
            {
                candidates.push(host);
            }
        }
        let mut errors = Vec::new();
        for host in candidates {
            let url = format!("https://{host}{path}");
            let response = self
                .http
                .get(&url)
                .timeout(API_TIMEOUT)
                .headers(self.html_headers())
                .send();
            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    errors.push(format!("{host}: {error}"));
                    continue;
                }
            };
            let status = response.status();
            if !status.is_success() {
                errors.push(format!("{host}: HTTP {status}"));
                continue;
            }
            let html = match response.text() {
                Ok(html) => html,
                Err(error) => {
                    errors.push(format!("{host}: {error}"));
                    continue;
                }
            };
            if html.contains("Just a moment") {
                errors.push(format!("{host}: 被 Cloudflare 拦截"));
                continue;
            }
            if !html.contains("weekly-video-item") && !html.contains("week-time-item") {
                errors.push(format!("{host}: 榜单页面结构异常"));
                continue;
            }
            return Ok(html);
        }
        bail!("读取 18comic 榜单页面失败：{}", errors.join("；"))
    }

    fn html_headers(&self) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(USER_AGENT_VALUE));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static(
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            ),
        );
        if let Ok(referer) = HeaderValue::from_str(&format!("https://{}/", self.mirror())) {
            headers.insert(REFERER, referer);
        }
        headers
    }
    fn parse_list(&self, data: &Value, page: u32, mirror: &str) -> Result<ComicList> {
        let mut items: Vec<ComicItem> = data
            .get("content")
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(|value| parse_list_item(value, mirror))
                    .collect()
            })
            .unwrap_or_default();

        let mut has_more = items.len() >= PAGE_SIZE as usize;
        if let Some(total) = value_text(data.get("total")).and_then(|value| value.parse::<u64>().ok())
        {
            has_more = u64::from(page) * u64::from(PAGE_SIZE) < total;
        }

        if let Some(album_id) = value_text(data.get("redirect_aid")).filter(|value| {
            !value.is_empty() && value != "0" && value.chars().all(|c| c.is_ascii_digit())
        }) {
            let album = self.album(&album_id, false)?;
            items = vec![album.to_item()];
            has_more = false;
        }

        Ok(ComicList {
            items,
            page,
            page_size: PAGE_SIZE,
            has_more,
            cached: false,
        })
    }

    pub fn album(&self, album_id: &str, refresh: bool) -> Result<ComicAlbum> {
        self.album_inner(album_id, refresh, 0)
    }

    fn album_inner(&self, album_id: &str, refresh: bool, depth: usize) -> Result<ComicAlbum> {
        ensure!(valid_id(album_id), "18comic 作品 ID 无效");
        ensure!(depth <= 2, "18comic 作品重定向次数过多");

        let cache_file = self.metadata_path(&format!("album-{album_id}"));
        let mirror = self.mirror();
        if !refresh {
            if let Some(mut cached) = read_json::<ComicAlbum>(&cache_file) {
                cached.cover_url = cover_url(&cached.id, &mirror);
                cached.cached = true;
                return Ok(cached);
            }
        }

        let data = self.api_json(
            "/album",
            &[("id", album_id.to_string())],
            false,
            API_TIMEOUT,
        )?;
        let parsed = parse_album(&data, album_id, &mirror)?;
        if let Some(series_id) = parsed
            .series_id
            .filter(|series_id| series_id != album_id && valid_id(series_id))
        {
            return self.album_inner(&series_id, refresh, depth + 1);
        }

        let mut album = parsed.album;
        album.cached = false;
        write_json(&cache_file, &album)?;
        Ok(album)
    }

    pub fn chapter(&self, chapter_id: &str, refresh: bool) -> Result<ComicChapter> {
        let info = self.chapter_info(chapter_id, refresh)?;
        let pages = (0..info.images.len())
            .map(|index| ComicPageState {
                index,
                cached: self.page_path(chapter_id, index).is_some(),
            })
            .collect();
        Ok(ComicChapter {
            id: chapter_id.to_string(),
            page_count: info.images.len(),
            pages,
        })
    }

    /// Downloads one page, restores the strip order and keeps the result forever.
    pub fn page(&self, chapter_id: &str, index: usize, refresh: bool) -> Result<PathBuf> {
        ensure!(valid_id(chapter_id), "18comic 章节 ID 无效");
        let info = self.chapter_info(chapter_id, refresh)?;
        match self.fetch_page(chapter_id, index, &info.images, refresh) {
            Ok(path) => Ok(path),
            Err(first) => {
                // 章节图片地址带 CDN 签名，可能已过期；刷新一次章节信息再重试。
                let refreshed = self
                    .chapter_info(chapter_id, true)
                    .context("刷新 18comic 章节图片地址失败")?;
                self.fetch_page(chapter_id, index, &refreshed.images, true)
                    .map_err(|second| {
                        anyhow!("{first}；刷新图片地址后重试仍失败: {second}")
                    })
            }
        }
    }

    fn fetch_page(
        &self,
        chapter_id: &str,
        index: usize,
        images: &[String],
        refresh: bool,
    ) -> Result<PathBuf> {
        let image_url = images
            .get(index)
            .with_context(|| format!("18comic 章节页码超出范围: {index}"))?;

        let directory = self.cache_root.join("media").join(chapter_id);
        fs::create_dir_all(&directory).context("无法创建 18comic 章节缓存目录")?;
        if !refresh {
            if let Some(path) = cached_page_path(&directory, index) {
                return Ok(path);
            }
        }

        let bytes = self.download_image(image_url)?;
        let (payload, extension) = self.encode_page(image_url, &bytes)?;
        let output = directory.join(format!("{:05}.{extension}", index + 1));
        write_atomic(&output, &payload)?;
        for candidate in PAGE_EXTENSIONS {
            let path = directory.join(format!("{:05}.{candidate}", index + 1));
            if path != output {
                let _ = fs::remove_file(path);
            }
        }
        Ok(output)
    }

    /// Keeps the original bytes when the page is not strip-scrambled, and only
    /// re-encodes scrambled JPEG/WebP/PNG pages.
    fn encode_page(&self, image_url: &str, bytes: &[u8]) -> Result<(Vec<u8>, &'static str)> {
        if is_gif(bytes) {
            return Ok((bytes.to_vec(), "gif"));
        }
        let rows = image_aid(image_url)
            .map(|aid| scramble_rows(aid, &image_stem(image_url)))
            .unwrap_or(0);
        if rows == 0 {
            if let Some(extension) = source_extension(bytes) {
                return Ok((bytes.to_vec(), extension));
            }
        }
        Ok((descramble_to_jpeg(bytes, rows)?, "jpg"))
    }

    /// Prefetches every page of a chapter with a small worker pool.
    pub fn cache_chapter(&self, chapter_id: &str) -> Result<ComicCacheReport> {
        let mut info = self.chapter_info(chapter_id, false)?;
        let total = info.images.len();
        if total == 0 {
            return Ok(ComicCacheReport {
                total: 0,
                cached: 0,
            });
        }

        let all: Vec<usize> = (0..total).collect();
        let mut failures = self.download_pages(chapter_id, &info.images, &all, false);
        if !failures.is_empty() {
            // 缓存的图片地址可能带过期签名，刷新后重试失败的页。
            info = self
                .chapter_info(chapter_id, true)
                .context("刷新 18comic 章节图片地址失败")?;
            let retry: Vec<usize> = failures.iter().map(|(index, _)| *index).collect();
            failures = self.download_pages(chapter_id, &info.images, &retry, true);
        }
        if let Some((index, error)) = failures.into_iter().next() {
            return Err(error)
                .with_context(|| format!("18comic 缓存章节失败（第 {} 页）", index + 1));
        }
        Ok(ComicCacheReport {
            total,
            cached: total,
        })
    }

    fn download_pages(
        &self,
        chapter_id: &str,
        images: &[String],
        indexes: &[usize],
        refresh: bool,
    ) -> Vec<(usize, anyhow::Error)> {
        let next = AtomicUsize::new(0);
        let failures = Mutex::new(Vec::new());
        thread::scope(|scope| {
            for _ in 0..CACHE_WORKERS.min(indexes.len()) {
                scope.spawn(|| loop {
                    let cursor = next.fetch_add(1, Ordering::Relaxed);
                    let Some(index) = indexes.get(cursor).copied() else {
                        break;
                    };
                    if let Err(error) = self.fetch_page(chapter_id, index, images, refresh) {
                        if let Ok(mut failures) = failures.lock() {
                            failures.push((index, error));
                        }
                    }
                });
            }
        });
        failures.into_inner().unwrap_or_default()
    }

    fn chapter_info(&self, chapter_id: &str, refresh: bool) -> Result<ChapterInfo> {
        ensure!(valid_id(chapter_id), "18comic 章节 ID 无效");
        let cache_file = self.metadata_path(&format!("chapter-{chapter_id}"));
        if !refresh {
            if let Some(cached) = read_json::<ChapterInfo>(&cache_file) {
                return Ok(cached);
            }
        }

        let query = [
            ("id", chapter_id.to_string()),
            ("express", String::new()),
        ];
        let (mut data, mut host) =
            self.api_json_with_host("/comic_read", &query, false, API_TIMEOUT)?;
        let mut images = parse_image_urls(&data, chapter_id, &self.mirror());
        if images.is_empty() {
            // 某些线路（例如被系统代理转发的节点）会返回 200 但空图片列表；
            // 把它降到队尾并换下一个节点重试。
            for _ in 0..self.host_snapshot().len().saturating_sub(1) {
                self.deprioritize_host(&host);
                match self.api_json_with_host("/comic_read", &query, false, API_TIMEOUT) {
                    Ok((next_data, next_host)) => {
                        data = next_data;
                        host = next_host;
                        images = parse_image_urls(&data, chapter_id, &self.mirror());
                        if !images.is_empty() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        ensure!(!images.is_empty(), "18comic 此章节暂无可读取的图片");
        let info = ChapterInfo { images };
        write_json(&cache_file, &info)?;
        Ok(info)
    }

    fn page_path(&self, chapter_id: &str, index: usize) -> Option<PathBuf> {
        cached_page_path(&self.cache_root.join("media").join(chapter_id), index)
    }

    /// Downloads a cover into the permanent cache and returns its path. The
    /// desktop layer serves it through the local media server so the WebView
    /// does not have to carry dozens of base64 data URLs.
    pub fn cover_file(&self, url: &str) -> Result<PathBuf, String> {
        let parsed = Url::parse(url).map_err(|_| "18comic 封面地址无效".to_string())?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("18comic 封面地址必须使用 HTTP 或 HTTPS".to_string());
        }

        let directory = self.cache_root.join("covers");
        fs::create_dir_all(&directory).map_err(|error| format!("无法创建 18comic 封面缓存目录: {error}"))?;
        let hash = md5_hex(url.as_bytes());
        for extension in COVER_EXTENSIONS {
            let path = directory.join(format!("{hash}.{extension}"));
            if path.exists() {
                return Ok(path);
            }
        }

        // Older builds stored covers as `<hash>.img`; migrate the extension so
        // the media server can report the right content type.
        let legacy = directory.join(format!("{hash}.img"));
        if legacy.exists() {
            let bytes = fs::read(&legacy).map_err(|error| format!("读取 18comic 封面缓存失败: {error}"))?;
            if let Some(extension) = source_extension(&bytes) {
                let path = directory.join(format!("{hash}.{extension}"));
                if fs::rename(&legacy, &path).is_ok() {
                    return Ok(path);
                }
            }
            return Ok(legacy);
        }

        let bytes = self
            .download_image(url)
            .map_err(|error| error.to_string())?;
        let extension = source_extension(&bytes).unwrap_or("jpg");
        let path = directory.join(format!("{hash}.{extension}"));
        write_atomic(&path, &bytes).map_err(|error| error.to_string())?;
        Ok(path)
    }

    fn download_image(&self, url: &str) -> Result<Vec<u8>> {
        let parsed = Url::parse(url).context("18comic 图片地址无效")?;
        ensure!(
            matches!(parsed.scheme(), "http" | "https"),
            "18comic 图片地址必须使用 HTTP 或 HTTPS"
        );

        let mut errors = Vec::new();
        let started = Instant::now();
        for candidate in self.image_candidates(url) {
            if started.elapsed() >= IMAGE_TIMEOUT {
                break;
            }
            let response = self
                .http
                .get(&candidate)
                .timeout(IMAGE_TIMEOUT.min(IMAGE_ATTEMPT_TIMEOUT))
                .headers(self.image_headers())
                .send();
            match response {
                Ok(response) => {
                    let status = response.status();
                    if !status.is_success() {
                        errors.push(format!("{candidate}: HTTP {status}"));
                        continue;
                    }
                    let bytes = response
                        .bytes()
                        .context("读取 18comic 图片数据失败")?
                        .to_vec();
                    if bytes.is_empty() {
                        errors.push(format!("{candidate}: 空图片"));
                        continue;
                    }
                    return Ok(bytes);
                }
                Err(error) => errors.push(format!("{candidate}: {error}")),
            }
        }
        bail!("下载 18comic 图片失败：{}", errors.join("；"))
    }

    fn image_headers(&self) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(USER_AGENT_VALUE));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static(
                "image/webp,image/jpeg,image/png,image/gif,image/*;q=0.8,*/*;q=0.5",
            ),
        );
        headers.insert(
            "x-requested-with",
            HeaderValue::from_static("com.JMComic3.app"),
        );
        if let Ok(referer) = HeaderValue::from_str(&format!("https://{}/", self.mirror())) {
            headers.insert(REFERER, referer);
        }
        headers
    }

    fn image_candidates(&self, url: &str) -> Vec<String> {
        let mut candidates = vec![url.to_string()];
        if let Ok(parsed) = Url::parse(url) {
            let path = parsed.path();
            let query = parsed
                .query()
                .map(|query| format!("?{query}"))
                .unwrap_or_default();
            let original_host = parsed.host_str().unwrap_or_default();

            let mut hosts: Vec<String> = IMAGE_HOSTS.iter().map(|host| host.to_string()).collect();
            hosts.push(format!("cdn-msp.{}", self.mirror()));
            for api_host in self.host_snapshot() {
                hosts.push(format!("cdn-msp.{api_host}"));
            }
            for host in hosts {
                if host.eq_ignore_ascii_case(original_host) {
                    continue;
                }
                candidates.push(format!("https://{host}{path}{query}"));
            }
        }

        let mut unique = Vec::new();
        for candidate in candidates {
            if !unique.contains(&candidate) {
                unique.push(candidate);
            }
        }
        unique
    }

    fn api_json(
        &self,
        path: &str,
        query: &[(&str, String)],
        use_auth: bool,
        timeout: Duration,
    ) -> Result<Value> {
        let (timestamp, text, _host) = self.api_request(
            ApiMethod::Get,
            path,
            query,
            None,
            use_auth,
            TOKEN_SECRET,
            timeout,
        )?;
        self.decode_api_payload(&text, &timestamp)
    }

    /// Same as `api_json`, but also reports which host served the response so
    /// the caller can retry another node when the payload is unusable.
    fn api_json_with_host(
        &self,
        path: &str,
        query: &[(&str, String)],
        use_auth: bool,
        timeout: Duration,
    ) -> Result<(Value, String)> {
        let (timestamp, text, host) = self.api_request(
            ApiMethod::Get,
            path,
            query,
            None,
            use_auth,
            TOKEN_SECRET,
            timeout,
        )?;
        Ok((self.decode_api_payload(&text, &timestamp)?, host))
    }

    fn decode_api_payload(&self, text: &str, timestamp: &str) -> Result<Value> {
        let text = text.trim_start_matches('\u{feff}').trim();
        let outer: Value = serde_json::from_str(text)
            .with_context(|| format!("18comic 返回了非 JSON 数据：{}", snippet(text)))?;

        let code = outer
            .get("code")
            .and_then(Value::as_i64)
            .unwrap_or(200);
        if code != 200 {
            let message = value_text(outer.get("errorMsg"))
                .or_else(|| value_text(outer.get("error_msg")))
                .or_else(|| value_text(outer.get("msg")))
                .unwrap_or_else(|| format!("接口错误码 {code}"));
            bail!("18comic 接口错误（code {code}）：{message}");
        }

        let data = outer.get("data").cloned().unwrap_or(Value::Null);
        let Some(encoded) = data.as_str() else {
            return Ok(data);
        };

        let encoded = encoded.trim();
        if encoded.starts_with('{') || encoded.starts_with('[') {
            return Ok(serde_json::from_str(encoded).context("18comic 响应 JSON 格式无效")?);
        }

        let ciphertext = BASE64
            .decode(encoded)
            .or_else(|_| BASE64_URL.decode(encoded))
            .context("18comic 响应不是有效的 Base64 数据")?;
        let key = md5_hex(format!("{timestamp}{TOKEN_SECRET}").as_bytes());
        let plain = aes256_ecb_decrypt(key.as_bytes(), &ciphertext)?;
        let plain = String::from_utf8(plain).context("18comic 响应不是有效的 UTF-8")?;
        serde_json::from_str(&plain)
            .with_context(|| format!("18comic 响应解密后不是 JSON：{}", snippet(&plain)))
    }

    #[allow(clippy::too_many_arguments)]
    fn api_request(
        &self,
        method: ApiMethod,
        path: &str,
        query: &[(&str, String)],
        form: Option<&[(&str, String)]>,
        use_auth: bool,
        secret: &str,
        timeout: Duration,
    ) -> Result<(String, String, String)> {
        let hosts = self.host_snapshot();
        let mut errors = Vec::new();
        let started = Instant::now();

        for host in hosts {
            if started.elapsed() >= timeout {
                break;
            }
            let timestamp = timestamp();
            let url = match self.api_url(&host, path, query) {
                Ok(url) => url,
                Err(error) => {
                    errors.push(format!("{host}: {error}"));
                    continue;
                }
            };
            let headers = self.api_headers(&timestamp, use_auth, secret);
            let mut request = match method {
                ApiMethod::Get => self.http.get(url),
                ApiMethod::Post => self.http.post(url),
            };
            request = request.timeout(timeout.min(API_HOST_TIMEOUT)).headers(headers);
            if let Some(form) = form {
                request = request
                    .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(form_encode(form));
            }

            match request.send() {
                Ok(response) => {
                    let status = response.status();
                    let text = response.text().unwrap_or_default();
                    if status.is_success() {
                        if text.trim().is_empty() {
                            errors.push(format!("{host}: 空响应"));
                            continue;
                        }
                        self.prefer_host(&host);
                        return Ok((timestamp, text, host));
                    }
                    if status.is_server_error()
                        || status == StatusCode::TOO_MANY_REQUESTS
                    {
                        errors.push(format!("{host}: HTTP {status}"));
                        continue;
                    }
                    bail!(
                        "18comic 请求失败（HTTP {status}）：{}",
                        snippet(&text)
                    );
                }
                Err(error) => errors.push(format!("{host}: {error}")),
            }
        }

        bail!(
            "18comic 接口请求失败，已尝试 {} 个域名：{}",
            errors.len(),
            errors.join("；")
        )
    }

    fn api_url(&self, host: &str, path: &str, query: &[(&str, String)]) -> Result<Url> {
        let mut url = Url::parse(&format!("https://{host}{path}"))
            .with_context(|| format!("18comic 接口地址无效: {path}"))?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("lang", "CN");
            for (key, value) in query {
                pairs.append_pair(key, value);
            }
        }
        Ok(url)
    }

    fn api_headers(&self, timestamp: &str, use_auth: bool, secret: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(USER_AGENT_VALUE));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/plain, */*"),
        );
        headers.insert(
            "x-requested-with",
            HeaderValue::from_static("com.JMComic3.app"),
        );
        if let Ok(value) = HeaderValue::from_str(&format!("{timestamp},{APP_VERSION}")) {
            headers.insert("tokenparam", value);
        }
        let token = md5_hex(format!("{timestamp}{secret}").as_bytes());
        if let Ok(value) = HeaderValue::from_str(&token) {
            headers.insert("token", value);
        }

        if use_auth {
            if let Some(session) = self.session() {
                if !session.jwt.is_empty() {
                    if let Ok(value) = HeaderValue::from_str(&format!("Bearer {}", session.jwt)) {
                        headers.insert(AUTHORIZATION, value);
                    }
                }
                if !session.cookie.is_empty() {
                    if let Ok(value) = HeaderValue::from_str(&format!("AVS={}", session.cookie)) {
                        headers.insert(COOKIE, value);
                    }
                }
            }
        }
        headers
    }

    fn host_snapshot(&self) -> Vec<String> {
        self.api_hosts
            .read()
            .map(|hosts| hosts.clone())
            .unwrap_or_else(|_| default_api_hosts())
    }

    fn prefer_host(&self, host: &str) {
        if let Ok(mut hosts) = self.api_hosts.write() {
            if let Some(index) = hosts.iter().position(|candidate| candidate == host) {
                let host = hosts.remove(index);
                hosts.insert(0, host);
            }
        }
    }

    /// Moves a host that returned a 200 response with an unusable payload to
    /// the end of the list so the next request tries another node.
    fn deprioritize_host(&self, host: &str) {
        if let Ok(mut hosts) = self.api_hosts.write() {
            if let Some(index) = hosts.iter().position(|candidate| candidate == host) {
                let host = hosts.remove(index);
                hosts.push(host);
            }
        }
    }

    fn metadata_path(&self, name: &str) -> PathBuf {
        self.cache_root.join("metadata").join(format!("{name}.json"))
    }
}

impl ComicAlbum {
    fn to_item(&self) -> ComicItem {
        ComicItem {
            id: self.id.clone(),
            title: self.title.clone(),
            author: self.author.clone(),
            category: self.tags.first().cloned().unwrap_or_default(),
            cover_url: self.cover_url.clone(),
            tags: self.tags.clone(),
        }
    }
}

fn parse_list_item(value: &Value, mirror: &str) -> Option<ComicItem> {
    let id = value_text(value.get("id"))?;
    if !valid_id(&id) {
        return None;
    }
    let title = decode_entities(
        value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("未命名作品"),
    );
    let author = author_list(value.get("author")).join(" / ");
    let category = value
        .get("category")
        .and_then(|category| category.get("title"))
        .and_then(Value::as_str)
        .or_else(|| {
            value
                .get("category_sub")
                .and_then(|category| category.get("title"))
                .and_then(Value::as_str)
        })
        .unwrap_or_default()
        .to_string();
    let cover = cover_url(&id, mirror);
    let tags = tags_list(value.get("tags"));

    Some(ComicItem {
        id,
        title,
        author,
        category,
        cover_url: cover,
        tags,
    })
}

fn parse_ranking(
    html: &str,
    kind: &str,
    tab: &str,
    period: u32,
    mirror: &str,
) -> Result<ComicRanking> {
    let periods = parse_ranking_periods(html, kind);
    let current = if period == 0 {
        periods.first().map(|entry| entry.value).unwrap_or(0)
    } else {
        period
    };
    let items = parse_ranking_items(html, mirror);
    ensure!(!items.is_empty(), "18comic 榜单页面没有可读取的作品");
    Ok(ComicRanking {
        kind: kind.to_string(),
        tab: tab.to_string(),
        period: current,
        periods,
        items,
        cached: false,
    })
}

fn parse_ranking_periods(html: &str, kind: &str) -> Vec<ComicRankingPeriod> {
    let marker = "class=\"week-time-item\"";
    let target = format!("href=\"/{kind}/");
    let mut periods = Vec::new();
    let mut rest = html;
    while let Some(index) = rest.find(marker) {
        let block = &rest[index + marker.len()..];
        let next = block.find(marker).unwrap_or(block.len());
        let chunk = &block[..next];
        rest = &block[next..];
        let Some(href_at) = chunk.find(&target) else {
            continue;
        };
        let tail = &chunk[href_at + target.len()..];
        let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
        let Ok(value) = digits.parse::<u32>() else {
            continue;
        };
        if periods.iter().any(|entry: &ComicRankingPeriod| entry.value == value) {
            continue;
        }
        let title = extract_between(chunk, "class=\"week-title\">", "</p>")
            .map(|raw| clean_html_text(&raw))
            .unwrap_or_default();
        let time = extract_between(chunk, "class=\"week-time\">", "</p>")
            .map(|raw| clean_html_text(&raw))
            .unwrap_or_default();
        periods.push(ComicRankingPeriod { value, title, time });
        if periods.len() >= 600 {
            break;
        }
    }
    periods
}

fn parse_ranking_items(html: &str, mirror: &str) -> Vec<ComicRankingItem> {
    const MARKER: &str = "list-col weekly-video-item";
    let mut items = Vec::new();
    let mut rest = html;
    while let Some(index) = rest.find(MARKER) {
        let block = &rest[index + MARKER.len()..];
        let next = block.find(MARKER).unwrap_or(block.len());
        let chunk = &block[..next];
        rest = &block[next..];
        if let Some(item) = parse_ranking_item(chunk, mirror) {
            items.push(item);
        }
    }
    items
}

fn parse_ranking_item(chunk: &str, mirror: &str) -> Option<ComicRankingItem> {
    let id = extract_between(chunk, "href=\"/album/", "/")?
        .trim()
        .to_string();
    if !valid_id(&id) {
        return None;
    }
    let title = extract_between(chunk, "class=\"video-title\">", "</p>")
        .map(|raw| clean_html_text(&raw))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| "未命名作品".to_string());
    let author = extract_between(chunk, "作者:", "</p>")
        .and_then(|segment| extract_between(&segment, ">", "</a>"))
        .map(|raw| clean_html_text(&raw))
        .unwrap_or_default();
    let likes = extract_number_after_tag(chunk, &format!("id=\"albim_likes_{id}\""))
        .unwrap_or(0);
    let views = extract_number_in_span(chunk, "fa-eye").unwrap_or(0);
    let comments = extract_number_in_span(chunk, "fa-comment-dots").unwrap_or(0);
    Some(ComicRankingItem {
        cover_url: cover_url(&id, mirror),
        tags: extract_ranking_tags(chunk),
        id,
        title,
        author,
        likes,
        views,
        comments,
    })
}

fn extract_ranking_tags(chunk: &str) -> Vec<String> {
    let Some(start) = chunk.find("title-truncate tags") else {
        return Vec::new();
    };
    let section = &chunk[start..];
    let end = section.find("</div>").unwrap_or(section.len());
    let section = &section[..end];
    let marker = "class=\"label-category\">";
    let mut tags = Vec::new();
    let mut rest = section;
    while let Some(index) = rest.find(marker) {
        let after = &rest[index + marker.len()..];
        let Some(stop) = after.find("</a>") else {
            break;
        };
        let tag = clean_html_text(&after[..stop]);
        if !tag.is_empty() && !tags.contains(&tag) {
            tags.push(tag);
        }
        rest = &after[stop..];
        if tags.len() >= 8 {
            break;
        }
    }
    tags
}

fn extract_between(haystack: &str, start: &str, end: &str) -> Option<String> {
    let index = haystack.find(start)?;
    let rest = &haystack[index + start.len()..];
    let stop = rest.find(end)?;
    Some(rest[..stop].to_string())
}

fn extract_number_after_tag(haystack: &str, marker: &str) -> Option<u64> {
    let index = haystack.find(marker)?;
    let rest = &haystack[index + marker.len()..];
    let gt = rest.find('>')? + 1;
    parse_leading_number(&rest[gt..])
}

fn extract_number_in_span(haystack: &str, marker: &str) -> Option<u64> {
    let index = haystack.find(marker)?;
    let rest = &haystack[index + marker.len()..];
    let span = rest.find("<span")?;
    let after = &rest[span..];
    let gt = after.find('>')? + 1;
    parse_leading_number(&after[gt..])
}

fn parse_leading_number(text: &str) -> Option<u64> {
    let digits: String = text
        .trim_start()
        .chars()
        .take_while(|character| character.is_ascii_digit() || *character == ',')
        .collect();
    let digits = digits.replace(',', "");
    if digits.is_empty() {
        return None;
    }
    digits.parse().ok()
}

fn clean_html_text(raw: &str) -> String {
    let decoded = decode_entities(raw);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}
#[derive(Default)]
struct ParsedAlbum {
    album: ComicAlbum,
    series_id: Option<String>,
}

struct ParsedChapter {
    id: String,
    name: String,
    sort: Option<u64>,
}

fn parse_album(data: &Value, requested_id: &str, mirror: &str) -> Result<ParsedAlbum> {
    let object = data
        .as_object()
        .context("18comic 作品不存在或返回格式异常")?;
    if object.is_empty() {
        bail!("18comic 作品不存在");
    }

    let id = value_text(object.get("id"))
        .filter(|value| valid_id(value))
        .unwrap_or_else(|| requested_id.to_string());
    let title = decode_entities(
        object
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("未命名作品"),
    );
    let author = author_list(object.get("author")).join(" / ");
    let description = object
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let tags: Vec<String> = tags_list(object.get("tags"))
        .into_iter()
        .filter(|tag| !STATUS_TAGS.contains(&tag.as_str()))
        .collect();
    let works = string_array(object.get("works"));
    let actors = string_array(object.get("actors"));
    let cover = cover_url(&id, mirror);
    let series_id = value_text(object.get("series_id"))
        .filter(|value| !value.is_empty() && value != "0");

    let mut chapters: Vec<ParsedChapter> = object
        .get("series")
        .and_then(Value::as_array)
        .map(|series| {
            series
                .iter()
                .filter_map(|chapter| {
                    let chapter_id = value_text(chapter.get("id"))?;
                    if !valid_id(&chapter_id) {
                        return None;
                    }
                    Some(ParsedChapter {
                        id: chapter_id,
                        name: decode_entities(
                            chapter.get("name").and_then(Value::as_str).unwrap_or(""),
                        ),
                        sort: value_text(chapter.get("sort"))
                            .and_then(|value| value.parse::<u64>().ok()),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let chapter_items: Vec<ComicChapterItem> = if chapters.is_empty() {
        vec![ComicChapterItem {
            id: id.clone(),
            title: "单章节".to_string(),
            order: 1,
        }]
    } else {
        let sorted = chapters
            .iter()
            .all(|chapter| chapter.sort.is_some_and(|sort| sort > 0));
        if sorted {
            chapters.sort_by_key(|chapter| chapter.sort.unwrap_or(0));
        } else {
            chapters.reverse();
        }
        chapters
            .into_iter()
            .enumerate()
            .map(|(index, chapter)| {
                let fallback = (index + 1) as u32;
                let order = if sorted {
                    chapter
                        .sort
                        .unwrap_or(u64::from(fallback))
                        .min(u64::from(u32::MAX)) as u32
                } else {
                    fallback
                };
                ComicChapterItem {
                    id: chapter.id,
                    title: chapter_title(&chapter.name, order),
                    order,
                }
            })
            .collect()
    };

    Ok(ParsedAlbum {
        album: ComicAlbum {
            id,
            title,
            author,
            description,
            tags,
            works,
            actors,
            cover_url: cover,
            chapters: chapter_items,
            cached: false,
        },
        series_id,
    })
}

fn parse_image_urls(data: &Value, chapter_id: &str, mirror: &str) -> Vec<String> {
    let values = if let Some(images) = data.get("images").and_then(Value::as_array) {
        images
    } else if let Some(images) = data.as_array() {
        images
    } else {
        return Vec::new();
    };

    let mut urls = Vec::new();
    for value in values {
        let raw = value
            .as_str()
            .map(str::to_string)
            .or_else(|| {
                ["image", "url", "path", "src"]
                    .iter()
                    .find_map(|key| value.get(*key).and_then(Value::as_str))
                    .map(str::to_string)
            });
        let Some(raw) = raw else {
            continue;
        };
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let url = if raw.starts_with("http://")
            || raw.starts_with("https://")
            || raw.starts_with("//")
            || raw.starts_with('/')
            || raw.contains('/')
        {
            normalize_image_url(raw, mirror)
        } else {
            // Some responses list bare file names; rebuild the CDN path.
            format!("https://cdn-msp.{mirror}/media/photos/{chapter_id}/{raw}")
        };
        if (url.starts_with("https://") || url.starts_with("http://"))
            && !urls.contains(&url)
        {
            urls.push(url);
        }
    }
    urls
}

fn chapter_title(name: &str, order: u32) -> String {
    let name = name.trim();
    if name.is_empty() {
        return format!("第{order}话");
    }
    if name.contains('第') && (name.contains('话') || name.contains('話')) {
        return name.to_string();
    }
    format!("第{order}话 {name}")
}

fn cover_url(album_id: &str, mirror: &str) -> String {
    format!("https://cdn-msp.{mirror}/media/albums/{album_id}_3x4.jpg")
}

pub fn is_cover_url(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or_default();
    parsed.path().contains("/media/albums/") && host.starts_with("cdn-msp")
}

fn normalize_image_url(raw: &str, mirror: &str) -> String {
    if raw.starts_with("https://") || raw.starts_with("http://") {
        return raw.to_string();
    }
    if let Some(rest) = raw.strip_prefix("//") {
        return format!("https://{rest}");
    }
    if raw.starts_with('/') {
        return format!("https://cdn-msp.{mirror}{raw}");
    }
    format!("https://cdn-msp.{mirror}/{raw}")
}

fn image_aid(url: &str) -> Option<u64> {
    let parsed = Url::parse(url).ok()?;
    let segments: Vec<&str> = parsed.path_segments()?.collect();
    if let Some(position) = segments.iter().position(|segment| *segment == "photos") {
        if let Some(value) = segments.get(position + 1) {
            if let Ok(aid) = value.parse::<u64>() {
                return Some(aid);
            }
        }
    }
    segments
        .iter()
        .rev()
        .nth(1)
        .and_then(|value| value.parse::<u64>().ok())
}

fn image_stem(url: &str) -> String {
    let Ok(parsed) = Url::parse(url) else {
        return String::new();
    };
    let Some(segments) = parsed.path_segments() else {
        return String::new();
    };
    let Some(last) = segments.last() else {
        return String::new();
    };
    last.split('.').next().unwrap_or(last).to_string()
}

fn scramble_rows(aid: u64, stem: &str) -> usize {
    if aid < SCRAMBLE_ID {
        return 0;
    }
    if aid < SCRAMBLE_268850 {
        return 10;
    }
    let modulus = if aid < SCRAMBLE_421926 { 10 } else { 8 };
    let digest = md5_hex(format!("{aid}{stem}").as_bytes());
    let last = digest.as_bytes().last().copied().unwrap_or(b'0') as usize;
    (last % modulus) * 2 + 2
}

fn descramble_to_jpeg(bytes: &[u8], rows: usize) -> Result<Vec<u8>> {
    let image = image::load_from_memory(bytes).context("18comic 漫画图片解码失败")?;
    let source = image.to_rgb8();
    let output = if rows > 1 {
        reverse_strips(&source, rows)
    } else {
        source
    };

    let mut encoded = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut encoded, 92);
    encoder
        .encode_image(&output)
        .context("18comic 漫画图片编码失败")?;
    Ok(encoded)
}

fn reverse_strips(source: &RgbImage, rows: usize) -> RgbImage {
    let (width, height) = source.dimensions();
    let mut output = RgbImage::new(width, height);
    let over = height as usize % rows;
    let base = height as usize / rows;

    for index in 0..rows {
        let source_y = height as i64 - (base * (index + 1)) as i64 - over as i64;
        let destination_y =
            (base * index + if index == 0 { 0 } else { over }) as i64;
        let strip_height = (base + if index == 0 { over } else { 0 }) as u32;
        if strip_height == 0 || source_y < 0 || destination_y < 0 {
            continue;
        }
        let strip = image::imageops::crop_imm(
            source,
            0,
            source_y as u32,
            width,
            strip_height,
        );
        image::imageops::replace(&mut output, &*strip, 0, destination_y);
    }
    output
}

fn is_gif(bytes: &[u8]) -> bool {
    bytes.starts_with(b"GIF")
}

fn cached_page_path(directory: &Path, index: usize) -> Option<PathBuf> {
    PAGE_EXTENSIONS
        .iter()
        .map(|extension| directory.join(format!("{:05}.{extension}", index + 1)))
        .find(|path| path.exists())
}

fn source_extension(bytes: &[u8]) -> Option<&'static str> {
    match image::guess_format(bytes).ok()? {
        ImageFormat::Jpeg => Some("jpg"),
        ImageFormat::Png => Some("png"),
        ImageFormat::WebP => Some("webp"),
        ImageFormat::Gif => Some("gif"),
        ImageFormat::Avif => Some("avif"),
        _ => None,
    }
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-' || character == '_')
}

fn value_text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(value) => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        Value::Bool(value) => Some(value.to_string()),
        _ => None,
    }
}

fn author_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(value)) => {
            let value = value.trim();
            if value.is_empty() {
                Vec::new()
            } else {
                vec![value.to_string()]
            }
        }
        Some(Value::Array(values)) => values
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn string_array(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(values)) => values
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::String(value)) => {
            let value = value.trim();
            if value.is_empty() {
                Vec::new()
            } else {
                vec![value.to_string()]
            }
        }
        _ => Vec::new(),
    }
}

fn tags_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(value)) => value
            .split(|character: char| character.is_whitespace() || character == ',' || character == '，')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::Array(values)) => values
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn decode_entities(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(position) = rest.find('&') {
        output.push_str(&rest[..position]);
        let tail = &rest[position..];
        let Some(end) = tail.find(';').filter(|end| *end <= 12) else {
            output.push('&');
            rest = &tail[1..];
            continue;
        };
        let entity = &tail[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => entity[1..]
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32),
            _ => None,
        };
        if let Some(character) = decoded {
            output.push(character);
            rest = &tail[end + 1..];
        } else {
            output.push('&');
            rest = &tail[1..];
        }
    }
    output.push_str(rest);
    output
}

fn is_auth_error(error: &anyhow::Error) -> bool {
    let text = error.to_string().to_lowercase();
    text.contains("401")
        || text.contains("403")
        || text.contains("unauthorized")
        || text.contains("未登录")
        || text.contains("未登錄")
        || text.contains("登录")
        || text.contains("登錄")
        || text.contains("login")
        || text.contains("token")
}

fn env_mirror() -> Option<String> {
    std::env::var("MOE_KOO_RS_COMIC_MIRROR")
        .ok()
        .and_then(|value| normalize_host(&value))
}

fn env_api_hosts() -> Vec<String> {
    let mut hosts = Vec::new();
    if let Ok(value) = std::env::var("MOE_KOO_RS_COMIC_API") {
        for part in value.split(',') {
            if let Some(host) = normalize_host(part) {
                if !hosts.contains(&host) {
                    hosts.push(host);
                }
            }
        }
    }
    hosts
}

fn default_api_hosts() -> Vec<String> {
    let mut unique = Vec::new();
    for host in DEFAULT_API_HOSTS {
        let host = host.to_string();
        if !unique.contains(&host) {
            unique.push(host);
        }
    }
    unique
}

fn normalize_host(value: &str) -> Option<String> {
    let value = value.trim().trim_end_matches('/');
    if value.is_empty() {
        return None;
    }
    let host = if value.contains("://") {
        Url::parse(value).ok()?.host_str()?.to_string()
    } else {
        value.split('/').next()?.to_string()
    };
    let host = host.trim();
    if host.is_empty()
        || !host
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '.' | '-'))
    {
        return None;
    }
    Some(host.to_string())
}

fn timestamp() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
        .to_string()
}

fn form_encode(pairs: &[(&str, String)]) -> String {
    pairs
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn percent_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(*byte as char);
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

fn snippet(value: &str) -> String {
    let value = value.trim().replace('\r', " ").replace('\n', " ");
    let mut snippet = value.chars().take(180).collect::<String>();
    if value.chars().count() > 180 {
        snippet.push('…');
    }
    snippet
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec(value).context("序列化 18comic 缓存失败")?;
    write_atomic(path, &bytes)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)
            .with_context(|| format!("创建缓存目录失败: {}", directory.display()))?;
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("bin");
    let temporary = path.with_extension(format!("{extension}.tmp"));
    fs::write(&temporary, bytes)
        .with_context(|| format!("写入缓存文件失败: {}", temporary.display()))?;
    match fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(_) => {
            let _ = fs::remove_file(path);
            fs::rename(&temporary, path)
                .with_context(|| format!("保存缓存文件失败: {}", path.display()))
        }
    }
}

fn aes256_ecb_decrypt(key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    let mut output = aes256_ecb_decrypt_raw(key, data)?;
    let padding = (*output
        .last()
        .context("18comic 加密数据为空")?) as usize;
    ensure!(
        (1..=16).contains(&padding)
            && output.len() >= padding
            && output[output.len() - padding..]
                .iter()
                .all(|byte| *byte as usize == padding),
        "18comic AES 填充无效"
    );
    output.truncate(output.len() - padding);
    Ok(output)
}

fn aes256_ecb_decrypt_raw(key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    ensure!(key.len() == 32, "18comic AES-256 密钥长度无效");
    ensure!(
        !data.is_empty() && data.len() % 16 == 0,
        "18comic AES 密文长度无效"
    );
    let cipher = Aes256::new_from_slice(key)
        .map_err(|_| anyhow!("18comic AES 密钥初始化失败"))?;
    let mut output = data.to_vec();
    for chunk in output.chunks_exact_mut(16) {
        let mut block =
            Block::try_from(&chunk[..]).expect("AES 分组长度固定为 16 字节");
        cipher.decrypt_block(&mut block);
        chunk.copy_from_slice(block.as_slice());
    }
    Ok(output)
}

const MD5_SHIFT: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
    9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
    15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
    0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
    0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
    0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
    0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
    0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
    0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
    0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
    0xeb86d391,
];

fn md5_hex(data: &[u8]) -> String {
    let digest = md5_digest(data);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(32);
    for byte in digest {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

fn md5_digest(data: &[u8]) -> [u8; 16] {
    let mut state = [0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&(data.len() as u64).wrapping_mul(8).to_le_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut words = [0u32; 16];
        for (index, word) in chunk.chunks_exact(4).enumerate() {
            words[index] = u32::from_le_bytes(word.try_into().unwrap());
        }

        let [mut a, mut b, mut c, mut d] = state;
        for index in 0..64 {
            let (function, word_index) = match index {
                0..=15 => ((b & c) | (!b & d), index),
                16..=31 => ((d & b) | (!d & c), (5 * index + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * index + 5) % 16),
                _ => (c ^ (b | !d), (7 * index) % 16),
            };
            let previous = d;
            d = c;
            c = b;
            b = b.wrapping_add(
                a.wrapping_add(function)
                    .wrapping_add(MD5_K[index])
                    .wrapping_add(words[word_index])
                    .rotate_left(MD5_SHIFT[index]),
            );
            a = previous;
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
    }

    let mut digest = [0u8; 16];
    for (index, word) in state.iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    digest
}

#[cfg(test)]
mod tests {
    use aes::cipher::BlockCipherEncrypt;

    use super::*;


    fn hex_bytes(value: &str) -> Vec<u8> {
        value
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| {
                u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap()
            })
            .collect()
    }

    #[test]
    fn md5_matches_known_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(b"The quick brown fox jumps over the lazy dog"),
            "9e107d9d372bb6826bd81d3542a419d6"
        );
    }

    #[test]
    fn aes_256_ecb_matches_nist_vector() {
        let key: Vec<u8> = (0..32).collect();
        let ciphertext = hex_bytes("8ea2b7ca516745bfeafc49904b496089");
        let plaintext = aes256_ecb_decrypt_raw(&key, &ciphertext).unwrap();
        assert_eq!(
            plaintext,
            hex_bytes("00112233445566778899aabbccddeeff")
        );
    }

    #[test]
    fn aes_256_ecb_round_trips_and_removes_pkcs7() {
        let key = [7u8; 32];
        let plaintext = br#"{"hello":"world","uid":"42"}"#;
        let cipher = Aes256::new_from_slice(&key).unwrap();
        let mut padded = plaintext.to_vec();
        let padding = 16 - (padded.len() % 16);
        padded.extend(vec![padding as u8; padding]);
        for chunk in padded.chunks_exact_mut(16) {
            let mut block =
                Block::try_from(&chunk[..]).expect("AES 分组长度固定为 16 字节");
            cipher.encrypt_block(&mut block);
            chunk.copy_from_slice(block.as_slice());
        }

        let decoded = aes256_ecb_decrypt(&key, &padded).unwrap();
        assert_eq!(decoded, plaintext.to_vec());
    }

    #[test]
    fn scramble_thresholds_follow_the_site() {
        assert_eq!(scramble_rows(100, "00001"), 0);
        assert_eq!(scramble_rows(220_979, "00001"), 0);
        assert_eq!(scramble_rows(220_980, "00001"), 10);
        assert_eq!(scramble_rows(268_849, "00001"), 10);
        for aid in [268_850u64, 300_000, 421_925] {
            let rows = scramble_rows(aid, "00017");
            assert!((2..=20).contains(&rows));
            assert_eq!(rows % 2, 0);
        }
        for aid in [421_926u64, 500_000] {
            let rows = scramble_rows(aid, "00017");
            assert!((2..=16).contains(&rows));
            assert_eq!(rows % 2, 0);
        }
    }

    #[test]
    fn source_extension_recognizes_common_formats() {
        assert_eq!(source_extension(b"\xff\xd8\xff\xe0\x00\x10JFIF"), Some("jpg"));
        assert_eq!(source_extension(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"), Some("png"));
        assert_eq!(
            source_extension(b"RIFF\x00\x00\x00\x00WEBPVP8 "),
            Some("webp")
        );
        assert_eq!(source_extension(b"GIF89a"), Some("gif"));
        assert_eq!(source_extension(b"not an image"), None);
    }

    #[test]
    fn cached_page_path_finds_any_supported_extension() {
        let dir = std::env::temp_dir().join(format!(
            "moe-koo-comic-page-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("00001.webp"), b"x").unwrap();
        let path = cached_page_path(&dir, 0).unwrap();
        assert_eq!(path.extension().and_then(|extension| extension.to_str()), Some("webp"));
        assert!(cached_page_path(&dir, 1).is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn image_urls_are_parsed_and_relative_paths_normalized() {
        let data = serde_json::json!({
            "images": [
                "https://cdn-msp.example/media/photos/413446/00001.webp",
                { "image": "https://cdn-msp.example/media/photos/413446/00002.jpg" },
                { "url": "/media/photos/413446/00003.png" },
                "00004.webp",
                { "path": "" }
            ]
        });
        let images = parse_image_urls(&data, "413446", "18comic.ink");
        assert_eq!(images.len(), 4);
        assert_eq!(
            images[2].as_str(),
            "https://cdn-msp.18comic.ink/media/photos/413446/00003.png"
        );
        assert_eq!(
            images[3].as_str(),
            "https://cdn-msp.18comic.ink/media/photos/413446/00004.webp"
        );
    }

    #[test]
    fn image_aid_and_stem_come_from_the_photo_path() {
        let url = "https://cdn-msp.example/media/photos/413446/00047.webp?x=1";
        assert_eq!(image_aid(url), Some(413_446));
        assert_eq!(image_stem(url), "00047");
        assert_eq!(image_aid("https://example.com/cover.jpg"), None);
    }

    #[test]
    fn strips_are_reversed_with_the_remainder_on_the_last_source_strip() {
        let mut source = RgbImage::new(1, 10);
        for y in 0..10u32 {
            source.put_pixel(0, y, image::Rgb([y as u8, 0, 0]));
        }

        let output = reverse_strips(&source, 4);
        let rows: Vec<u8> = (0..10u32).map(|y| output.get_pixel(0, y)[0]).collect();
        assert_eq!(rows, vec![6, 7, 8, 9, 4, 5, 2, 3, 0, 1]);
    }

    #[test]
    fn chapter_titles_keep_existing_numbering() {
        assert_eq!(chapter_title("", 3), "第3话");
        assert_eq!(chapter_title("第3話 标题", 9), "第3話 标题");
        assert_eq!(chapter_title("标题", 3), "第3话 标题");
    }

    #[test]
    fn album_series_are_ordered_and_status_tags_are_filtered() {
        let data = serde_json::json!({
            "id": 413446,
            "name": "作品 &amp; 名称",
            "author": ["作者"],
            "description": "简介",
            "tags": ["全彩", "連載中"],
            "series": [
                { "id": "487044", "name": "第三话", "sort": "3" },
                { "id": "487043", "name": "第二话", "sort": "2" },
                { "id": "487042", "name": "第一话", "sort": "1" }
            ],
            "series_id": "400222"
        });
        let parsed = parse_album(&data, "413446", "18comic.vip").unwrap();
        assert_eq!(parsed.album.title, "作品 & 名称");
        assert_eq!(parsed.album.tags, vec!["全彩".to_string()]);
        assert_eq!(
            parsed.album.cover_url,
            "https://cdn-msp.18comic.vip/media/albums/413446_3x4.jpg"
        );
        assert_eq!(parsed.series_id.as_deref(), Some("400222"));
        let chapters: Vec<_> = parsed
            .album
            .chapters
            .iter()
            .map(|chapter| chapter.id.as_str())
            .collect();
        assert_eq!(chapters, vec!["487042", "487043", "487044"]);
        assert_eq!(parsed.album.chapters[0].title, "第一话");
    }

    #[test]
    fn cover_urls_are_recognized_for_the_local_cover_command() {
        assert!(is_cover_url(
            "https://cdn-msp.18comic.ink/media/albums/413446_3x4.jpg"
        ));
        assert!(is_cover_url(
            "https://cdn-msp.jmcomic-zzz.one/media/albums/413446_3x4.jpg"
        ));
        assert!(!is_cover_url("https://lain.bgm.tv/pic/cover.jpg"));
        assert!(!is_cover_url(
            "https://18comic.ink/media/albums/413446_3x4.jpg"
        ));
        assert!(!is_cover_url(
            "https://evilcomic.example/media/albums/413446_3x4.jpg"
        ));
    }

    #[test]
    fn configured_mirror_drives_cover_and_relative_image_urls() {
        assert_eq!(
            cover_url("413446", "18comic.vip"),
            "https://cdn-msp.18comic.vip/media/albums/413446_3x4.jpg"
        );
        assert_eq!(
            normalize_image_url("/media/photos/413446/00001.webp", "18comic.vip"),
            "https://cdn-msp.18comic.vip/media/photos/413446/00001.webp"
        );
        let item = parse_list_item(
            &serde_json::json!({ "id": "413446", "name": "示例" }),
            "jmcomic-zzz.one",
        )
        .unwrap();
        assert_eq!(
            item.cover_url,
            "https://cdn-msp.jmcomic-zzz.one/media/albums/413446_3x4.jpg"
        );
        assert!(is_cover_url(&item.cover_url));
        assert_eq!(
            normalize_host("https://18comic.vip/album/1"),
            Some("18comic.vip".to_string())
        );
        assert_eq!(
            normalize_host("https://18comic.ink/album/1"),
            Some("18comic.ink".to_string())
        );
    }

    #[test]
    fn mirror_and_api_hosts_are_persisted() {
        if std::env::var_os("MOE_KOO_RS_COMIC_MIRROR").is_some()
            || std::env::var_os("MOE_KOO_RS_COMIC_API").is_some()
        {
            return;
        }
        let directory = std::env::temp_dir().join(format!(
            "moe-koo-comic-config-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&directory);

        let client = Client::new(None, &directory).unwrap();
        let saved = client
            .save_config(
                "https://18comic.vip/album/1",
                &["www.cdnhjk.net".to_string(), "www.cdnhjk.net".to_string()],
            )
            .unwrap();
        assert_eq!(saved.mirror, "18comic.vip");
        assert_eq!(saved.api_hosts, vec!["www.cdnhjk.net".to_string()]);

        let reloaded = Client::new(None, &directory).unwrap().config();
        assert_eq!(reloaded.mirror, "18comic.vip");
        assert_eq!(reloaded.api_hosts, vec!["www.cdnhjk.net".to_string()]);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn form_encoding_escapes_reserved_characters() {
        let encoded = form_encode(&[
            ("username", "a b".to_string()),
            ("password", "p&=".to_string()),
        ]);
        assert_eq!(encoded, "username=a%20b&password=p%26%3D");
    }

    #[test]
    fn stored_sessions_require_a_token() {
        let valid = ComicSession {
            uid: "42".into(),
            username: "user".into(),
            jwt: "token".into(),
            ..ComicSession::default()
        };
        let raw = valid.to_stored().unwrap();
        assert_eq!(ComicSession::from_stored(&raw).unwrap().uid, "42");
        assert!(ComicSession::from_stored(r#"{"uid":"42"}"#).is_err());
    }
}
