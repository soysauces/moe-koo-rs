use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use reqwest::blocking::{Client as HttpClient, RequestBuilder, Response};
use reqwest::header::CONTENT_TYPE;
use reqwest::{Method, StatusCode, Url};
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};

const API: &str = "https://api.asmr-200.com";
const TRUSTED_HOSTS: [&str; 4] = [
    "api.asmr-200.com",
    "api.asmr-100.com",
    "api.asmr-300.com",
    "api.asmr.one",
];
const API_TIMEOUT: Duration = Duration::from_secs(45);
const MEDIA_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
const MAX_TREE_DEPTH: usize = 64;
const MAX_TREE_NODES: usize = 20_000;
const AUDIO_EXTENSIONS: [&str; 6] = ["mp3", "wav", "ogg", "flac", "m4a", "aac"];
const SUBTITLE_EXTENSIONS: [&str; 5] = ["vtt", "srt", "lrc", "ass", "ssa"];
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// An independent ASMR session. Cloning shares the token, not Bangumi credentials.
///
/// `cache_dir` is the application's cache/database directory. Media is stored in
/// `asmr/media` and `asmr/subtitles` beneath it. Tokens live only in memory; the
/// caller may load one from its credential store with [`Client::load_token`].
#[derive(Clone)]
pub struct Client {
    http: HttpClient,
    cache_root: PathBuf,
    access_token: Arc<RwLock<Option<String>>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrQuery {
    #[serde(default = "one")]
    pub page: u32,
    #[serde(default = "default_order")]
    pub order: String,
    #[serde(default = "default_sort")]
    pub sort: String,
    #[serde(default = "default_page_size")]
    pub page_size: u32,
    #[serde(default)]
    pub subtitle: u8,
    /// `None` or an empty keyword uses public browse; otherwise uses search.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyword: Option<String>,
}

impl AsmrQuery {
    pub fn search(keyword: impl Into<String>) -> Self {
        Self {
            keyword: Some(keyword.into()),
            ..Self::default()
        }
    }
}

fn one() -> u32 {
    1
}
fn default_order() -> String {
    "create_date".into()
}
fn default_sort() -> String {
    "desc".into()
}
fn default_page_size() -> u32 {
    20
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrPage {
    #[serde(default)]
    pub works: Vec<AsmrWork>,
    #[serde(default)]
    pub pagination: AsmrPagination,
}

impl AsmrPage {
    pub fn total(&self) -> u64 {
        self.pagination.total_count
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrPagination {
    #[serde(default = "one", alias = "current_page")]
    pub current_page: u32,
    #[serde(default = "default_page_size", alias = "page_size")]
    pub page_size: u32,
    #[serde(default, alias = "total")]
    pub total_count: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrWork {
    #[serde(default, deserialize_with = "deserialize_id")]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub name: String,
    #[serde(
        default,
        alias = "circle_id",
        deserialize_with = "deserialize_optional_id"
    )]
    pub circle_id: Option<String>,
    #[serde(default)]
    pub nsfw: bool,
    #[serde(default, alias = "release")]
    pub release: Option<String>,
    #[serde(default, alias = "create_date")]
    pub create_date: Option<String>,
    #[serde(default, alias = "dl_count")]
    pub dl_count: u64,
    #[serde(default)]
    pub price: Option<u64>,
    #[serde(default, alias = "review_count")]
    pub review_count: u64,
    #[serde(default, alias = "rate_count")]
    pub rate_count: u64,
    #[serde(default, alias = "rate_average_2dp")]
    pub rate_average_2dp: f64,
    #[serde(
        default,
        alias = "rate_count_detail",
        deserialize_with = "deserialize_vec"
    )]
    pub rate_count_detail: Vec<serde_json::Value>,
    #[serde(default)]
    pub rank: Option<serde_json::Value>,
    #[serde(default, alias = "has_subtitle")]
    pub has_subtitle: bool,
    #[serde(default, deserialize_with = "deserialize_vec")]
    pub vas: Vec<AsmrNamed>,
    #[serde(default, deserialize_with = "deserialize_vec")]
    pub tags: Vec<AsmrTag>,
    #[serde(default, alias = "original_workno")]
    pub original_workno: Option<String>,
    #[serde(
        default,
        alias = "source_id",
        deserialize_with = "deserialize_optional_id"
    )]
    pub source_id: Option<String>,
    #[serde(default, alias = "source_type")]
    pub source_type: Option<String>,
    #[serde(default)]
    pub duration: Option<u64>,
    #[serde(default)]
    pub circle: Option<AsmrCircle>,
    #[serde(default)]
    pub sam_cover_url: Option<String>,
    #[serde(default)]
    pub thumbnail_cover_url: Option<String>,
    #[serde(default)]
    pub main_cover_url: Option<String>,
    /// Unknown fields are retained without requiring their schemas to stay stable.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrNamed {
    #[serde(default, deserialize_with = "deserialize_id")]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrTag {
    #[serde(default, deserialize_with = "deserialize_id")]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrCircle {
    #[serde(default, deserialize_with = "deserialize_id")]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

/// A flattened audio or text node. `path` always includes every folder title.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrTrack {
    pub path: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub media_stream_url: Option<String>,
    #[serde(default)]
    pub media_download_url: Option<String>,
    /// Full relative path of the paired subtitle; ambiguous basename matches are rejected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle_path: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrDetail {
    pub work: AsmrWork,
    /// Only supported audio nodes, in API tree order.
    #[serde(default)]
    pub tracks: Vec<AsmrTrack>,
    /// Every flattened audio/text node, used by the file browser.
    #[serde(default)]
    pub files: Vec<AsmrTrack>,
    /// Every folder path from the API tree, including folders without audio or subtitles.
    #[serde(default)]
    pub folders: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrPlayback {
    pub path: PathBuf,
    pub track: AsmrTrack,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrSubtitle {
    pub path: PathBuf,
    pub track: AsmrTrack,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrUser {
    #[serde(default, deserialize_with = "deserialize_id")]
    pub id: String,
    #[serde(default, alias = "username")]
    pub name: String,
    #[serde(default, alias = "loggedIn")]
    pub logged_in: bool,
}

/// Deliberately not `Debug`: `token` is a credential. Unknown profile fields are ignored.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrAuth {
    #[serde(skip)]
    pub token: Option<String>,
    pub user: AsmrUser,
    pub authenticated: bool,
    pub logged_in: bool,
    pub auth_enabled: bool,
    pub registration_enabled: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SearchRequest<'a> {
    keyword: &'a str,
    order: &'a str,
    sort: &'a str,
    page: u32,
    page_size: u32,
    subtitle: u8,
    include_translation_works: bool,
    with_playlist_status: Vec<serde_json::Value>,
}

// No Debug implementation: this contains a password.
#[derive(Serialize)]
struct LoginRequest {
    name: String,
    password: String,
}

#[derive(Deserialize)]
struct LoginResponse {
    #[serde(default)]
    token: String,
    #[serde(default)]
    user: AsmrUser,
}

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthResponse {
    #[serde(default)]
    user: AsmrUser,
    #[serde(default, alias = "auth")]
    auth_enabled: bool,
    #[serde(default, alias = "reg")]
    registration_enabled: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrackNode {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    hash: String,
    #[serde(default, deserialize_with = "deserialize_vec")]
    children: Vec<TrackNode>,
    #[serde(default)]
    media_stream_url: Option<String>,
    #[serde(default)]
    media_download_url: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    size: Option<u64>,
    #[serde(flatten)]
    extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedDetail {
    detail: AsmrDetail,
    files: Vec<AsmrTrack>,
}

impl Client {
    pub fn new(proxy: Option<&str>, cache_dir: &Path) -> Result<Self> {
        let cache_root = cache_dir.join("asmr");
        std::fs::create_dir_all(cache_root.join("media")).context("无法创建 ASMR 音频缓存目录")?;
        std::fs::create_dir_all(cache_root.join("subtitles"))
            .context("无法创建 ASMR 字幕缓存目录")?;
        std::fs::create_dir_all(cache_root.join("metadata"))
            .context("无法创建 ASMR 元数据缓存目录")?;

        let mut builder = HttpClient::builder()
            .user_agent(concat!(
                "moe-koo-rs/",
                env!("CARGO_PKG_VERSION"),
                " (local ASMR client)"
            ))
            .connect_timeout(Duration::from_secs(15))
            .timeout(MEDIA_TIMEOUT)
            // Do not allow redirects to turn an API request into a CDN request.
            .redirect(reqwest::redirect::Policy::none());
        if let Some(proxy) = proxy.filter(|value| !value.trim().is_empty()) {
            builder = builder.proxy(
                reqwest::Proxy::all(proxy.trim()).map_err(|_| anyhow!("ASMR 代理地址无效"))?,
            );
        }
        Ok(Self {
            http: builder.build().context("无法初始化 ASMR 网络客户端")?,
            cache_root,
            access_token: Arc::new(RwLock::new(None)),
        })
    }

    /// Loads a token obtained by the caller (for example from a system keyring).
    pub fn load_token(&self, token: Option<&str>) -> Result<()> {
        self.set_access_token(token.map(str::to_owned))
    }

    #[cfg(test)]
    pub fn set_token(&self, token: &str) -> Result<()> {
        self.set_access_token(Some(token.to_owned()))
    }

    pub fn set_access_token(&self, token: Option<String>) -> Result<()> {
        let token = token
            .map(|value| normalize_token(&value))
            .transpose()?
            .flatten();
        *self
            .access_token
            .write()
            .map_err(|_| anyhow!("ASMR 令牌锁不可用"))? = token;
        Ok(())
    }

    pub fn clear_token(&self) {
        if let Ok(mut token) = self.access_token.write() {
            *token = None;
        }
    }

    pub fn has_access_token(&self) -> bool {
        self.access_token
            .read()
            .ok()
            .and_then(|token| token.clone())
            .is_some()
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_root
    }

    pub fn login(&self, name: &str, password: &str) -> Result<AsmrAuth> {
        let name = name.trim();
        if name.is_empty() || password.is_empty() {
            bail!("ASMR 用户名和密码不能为空");
        }
        let response: LoginResponse = self.api_json(
            Method::POST,
            &format!("{API}/api/auth/me"),
            Some(&LoginRequest {
                name: name.to_owned(),
                password: password.to_owned(),
            }),
            false,
        )?;
        let token =
            normalize_token(&response.token)?.ok_or_else(|| anyhow!("ASMR 登录响应缺少令牌"))?;
        self.set_access_token(Some(token.clone()))?;
        let mut user = response.user;
        user.logged_in = true;
        Ok(AsmrAuth {
            token: Some(token),
            user,
            authenticated: true,
            logged_in: true,
            auth_enabled: true,
            registration_enabled: false,
        })
    }

    pub fn auth_status(&self) -> Result<AsmrAuth> {
        let response: AuthResponse = self.api_json(
            Method::GET,
            &format!("{API}/api/auth/me"),
            None::<&()>,
            true,
        )?;
        let logged_in = response.user.logged_in;
        Ok(AsmrAuth {
            token: None,
            user: response.user,
            authenticated: logged_in,
            logged_in,
            auth_enabled: response.auth_enabled,
            registration_enabled: response.registration_enabled,
        })
    }

    pub fn browse_with_refresh(&self, query: &AsmrQuery, refresh: bool) -> Result<AsmrPage> {
        let mut query = query.clone();
        query.page = query.page.max(1);
        query.page_size = query.page_size.clamp(1, 100);
        query.order = query.order.trim().to_owned();
        query.sort = query.sort.trim().to_owned();
        query.keyword = query
            .keyword
            .as_deref()
            .map(str::trim)
            .filter(|keyword| !keyword.is_empty())
            .map(str::to_owned);
        if query.order.is_empty() || query.sort.is_empty() {
            bail!("ASMR 排序字段不能为空");
        }
        let cached = self.read_browse(&query).ok().flatten();
        if !refresh && let Some(page) = cached.as_ref() {
            return Ok(page.clone());
        }
        match self.fetch_browse(&query) {
            Ok(page) => {
                let _ = self.write_browse(&query, &page);
                Ok(page)
            }
            Err(error) => cached.map(Ok).unwrap_or(Err(error)),
        }
    }

    fn fetch_browse(&self, query: &AsmrQuery) -> Result<AsmrPage> {
        let page = query.page.max(1);
        let page_size = query.page_size.clamp(1, 100);
        let order = query.order.trim();
        let sort = query.sort.trim();
        if order.is_empty() || sort.is_empty() {
            bail!("ASMR 排序字段不能为空");
        }
        match query
            .keyword
            .as_deref()
            .map(str::trim)
            .filter(|key| !key.is_empty())
        {
            Some(keyword) => {
                let request = SearchRequest {
                    keyword,
                    order,
                    sort,
                    page,
                    page_size,
                    subtitle: u8::from(query.subtitle != 0),
                    include_translation_works: true,
                    with_playlist_status: Vec::new(),
                };
                self.api_json(
                    Method::POST,
                    &format!("{API}/api/search/"),
                    Some(&request),
                    true,
                )
            }
            None => {
                let mut url = Url::parse_with_params(
                    &format!("{API}/api/works"),
                    &[
                        ("page", page.to_string()),
                        ("order", order.to_owned()),
                        ("sort", sort.to_owned()),
                        ("pageSize", page_size.to_string()),
                        ("subtitle", u8::from(query.subtitle != 0).to_string()),
                    ],
                )
                .map_err(|_| anyhow!("无法构造 ASMR 浏览请求"))?;
                // `Url::query_pairs_mut` avoids logging or interpolating user input.
                url.set_fragment(None);
                self.api_json(Method::GET, url.as_str(), None::<&()>, true)
            }
        }
    }

    /// Serves a previously cached detail without requiring network access.
    pub fn detail(&self, work_id: &str) -> Result<AsmrDetail> {
        validate_work_id(work_id)?;
        if let Ok(Some(cached)) = self.read_detail(work_id) {
            let mut detail = cached.detail;
            if detail.files.is_empty() {
                // Older caches stored only paired tracks; rebuild the file tree
                // so the browser keeps working without a network refresh.
                let folders = folder_paths_from_files(&cached.files);
                detail = pair_subtitles(detail.work.clone(), &cached.files, &folders);
            }
            return Ok(detail);
        }
        self.refresh_detail(work_id)
    }

    /// Refreshes work metadata and its complete track tree from the API.
    pub fn refresh_detail(&self, work_id: &str) -> Result<AsmrDetail> {
        validate_work_id(work_id)?;
        let work: AsmrWork = self.api_json(
            Method::GET,
            &format!("{API}/api/work/{work_id}"),
            None::<&()>,
            true,
        )?;
        let nodes: Vec<TrackNode> = self.api_json(
            Method::GET,
            &format!("{API}/api/tracks/{work_id}?v=2"),
            None::<&()>,
            true,
        )?;
        let files = flatten_nodes(&nodes)?;
        let folders = folder_paths(&nodes)?;
        let detail = pair_subtitles(work, &files, &folders);
        let cached = CachedDetail {
            detail: detail.clone(),
            files,
        };
        // A read-only cache must not prevent online playback.
        let _ = self.write_detail(work_id, &cached);
        Ok(detail)
    }

    /// Downloads (or reuses) an audio track and returns its local cache path.
    pub fn play(&self, track_path: &str, work_id: &str) -> Result<AsmrPlayback> {
        let detail = self.detail(work_id)?;
        let track = detail
            .tracks
            .iter()
            .find(|track| track.path == track_path)
            .cloned()
            .ok_or_else(|| anyhow!("ASMR 音频轨道不存在"))?;
        self.download_file(work_id, &track, TrackKind::Audio, false)
            .map(|path| AsmrPlayback {
                path,
                track: track.clone(),
            })
    }

    pub fn subtitle_with_refresh(
        &self,
        track_path: &str,
        work_id: &str,
        refresh: bool,
    ) -> Result<AsmrSubtitle> {
        validate_work_id(work_id)?;
        let cached = match self.read_detail(work_id) {
            Ok(Some(cached)) if !refresh => cached,
            _ => {
                self.refresh_detail(work_id)?;
                self.read_detail(work_id)?
                    .ok_or_else(|| anyhow!("ASMR 字幕元数据不可用"))?
            }
        };
        let detail = pair_subtitles(cached.detail.work.clone(), &cached.files, &cached.detail.folders);
        let path = detail
            .tracks
            .iter()
            .find(|track| track.path == track_path)
            .and_then(|track| track.subtitle_path.clone())
            .unwrap_or_else(|| track_path.to_owned());
        let track = cached
            .files
            .iter()
            .find(|track| track.path == path && track.kind == "text")
            .cloned()
            .ok_or_else(|| anyhow!("ASMR 字幕不存在或尚未配对"))?;
        self.download_file(work_id, &track, TrackKind::Subtitle, refresh)
            .map(|path| AsmrSubtitle {
                path,
                track: track.clone(),
            })
    }

    fn download_file(
        &self,
        work_id: &str,
        track: &AsmrTrack,
        kind: TrackKind,
        refresh: bool,
    ) -> Result<PathBuf> {
        let (directory, expected_kind, allowed) = match kind {
            TrackKind::Audio => ("media", "audio", &AUDIO_EXTENSIONS[..]),
            TrackKind::Subtitle => ("subtitles", "text", &SUBTITLE_EXTENSIONS[..]),
        };
        if track.kind != expected_kind {
            bail!("ASMR 轨道类型不匹配");
        }
        let extension = allowed_extension(&track.path)
            .filter(|extension| allowed.contains(&extension.as_str()))
            .ok_or_else(|| anyhow!("ASMR 不支持该文件格式"))?;
        let key = opaque_key(&(
            work_id,
            track.hash.as_str(),
            track.path.as_str(),
            expected_kind,
        ));
        let destination = self
            .cache_root
            .join(directory)
            .join(format!("{key}.{extension}"));
        if !refresh
            && file_size(&destination)?
                .is_some_and(|size| size > 0 && track.size.is_none_or(|expected| size == expected))
        {
            return Ok(destination);
        }

        let raw_url = track
            .media_download_url
            .as_deref()
            .or(track.media_stream_url.as_deref())
            .ok_or_else(|| anyhow!("ASMR 媒体地址不可用"))?;
        let url = normalize_media_url(raw_url)?;
        let response = self
            .authorize(self.http.get(url).timeout(MEDIA_TIMEOUT))
            .send()
            .map_err(|_| anyhow!("ASMR 媒体下载失败"))?;
        let response = checked_response(response)?;
        if response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .split(';')
                    .next()
                    .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("text/html"))
            })
        {
            bail!("ASMR 媒体服务返回了网页而不是媒体文件");
        }
        let downloaded_size = atomic_write_response(&destination, response)?;
        if downloaded_size == 0 {
            let _ = std::fs::remove_file(&destination);
            bail!("ASMR 媒体文件为空");
        }
        if track
            .size
            .is_some_and(|expected| expected != downloaded_size)
        {
            let _ = std::fs::remove_file(&destination);
            bail!("ASMR 媒体文件大小与元数据不一致");
        }
        Ok(destination)
    }

    fn browse_cache_path(&self, query: &AsmrQuery) -> PathBuf {
        self.cache_root
            .join("metadata")
            .join(format!("browse-{}.json", opaque_key(&("v1", query))))
    }

    fn read_browse(&self, query: &AsmrQuery) -> Result<Option<AsmrPage>> {
        let path = self.browse_cache_path(query);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("无法读取 ASMR 浏览缓存: {}", path.display()));
            }
        };
        match serde_json::from_slice(&bytes) {
            Ok(page) => Ok(Some(page)),
            Err(_) => {
                let _ = std::fs::remove_file(&path);
                Ok(None)
            }
        }
    }

    fn write_browse(&self, query: &AsmrQuery, page: &AsmrPage) -> Result<()> {
        atomic_write(&self.browse_cache_path(query), &serde_json::to_vec(page)?)
    }

    fn read_detail(&self, work_id: &str) -> Result<Option<CachedDetail>> {
        let path = self.detail_cache_path(work_id);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("无法读取 ASMR 元数据缓存: {}", path.display()));
            }
        };
        match serde_json::from_slice(&bytes) {
            Ok(cached) => Ok(Some(cached)),
            Err(_) => {
                let _ = std::fs::remove_file(&path);
                Ok(None)
            }
        }
    }

    fn write_detail(&self, work_id: &str, cached: &CachedDetail) -> Result<()> {
        let path = self.detail_cache_path(work_id);
        let bytes = serde_json::to_vec(cached)?;
        atomic_write(&path, &bytes)
    }

    fn detail_cache_path(&self, work_id: &str) -> PathBuf {
        self.cache_root
            .join("metadata")
            .join(format!("work-{}.json", opaque_key(work_id)))
    }

    fn api_json<T: DeserializeOwned>(
        &self,
        method: Method,
        url: &str,
        body: Option<&impl Serialize>,
        authorize: bool,
    ) -> Result<T> {
        let url = Url::parse(url).map_err(|_| anyhow!("ASMR 接口地址无效"))?;
        if url.host_str() != Some(TRUSTED_HOSTS[0]) || url.scheme() != "https" {
            bail!("ASMR 接口地址不受信任");
        }
        let mut request = self.http.request(method, url).timeout(API_TIMEOUT);
        if authorize {
            request = self.authorize(request);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().map_err(|_| anyhow!("ASMR 网络请求失败"))?;
        let response = checked_response(response)?;
        let bytes = response
            .bytes()
            .map_err(|_| anyhow!("读取 ASMR 响应失败"))?;
        serde_json::from_slice(&bytes).map_err(|error| anyhow!("解析 ASMR 响应失败: {error}"))
    }

    fn authorize(&self, request: RequestBuilder) -> RequestBuilder {
        let url = request
            .try_clone()
            .and_then(|request| request.build().ok())
            .map(|request| request.url().clone());
        let Some(url) = url else {
            return request;
        };
        if !is_trusted_auth_url(&url) {
            return request;
        }
        match self
            .access_token
            .read()
            .ok()
            .and_then(|token| token.clone())
        {
            Some(token) => request.bearer_auth(token),
            None => request,
        }
    }
}

#[derive(Clone, Copy)]
enum TrackKind {
    Audio,
    Subtitle,
}

fn normalize_token(raw: &str) -> Result<Option<String>> {
    let token = raw.trim();
    if token.is_empty() {
        return Ok(None);
    }
    if !(8..=4096).contains(&token.len()) || !token.bytes().all(|c| (0x21..=0x7e).contains(&c)) {
        bail!("ASMR 令牌格式不正确");
    }
    Ok(Some(token.to_owned()))
}

fn is_trusted_auth_url(url: &Url) -> bool {
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    TRUSTED_HOSTS
        .iter()
        .any(|trusted| host == *trusted || host.ends_with(&format!(".{trusted}")))
}

fn normalize_media_url(raw: &str) -> Result<Url> {
    let raw = raw.trim();
    if raw.is_empty() || raw.chars().any(char::is_control) {
        bail!("ASMR 媒体地址无效");
    }
    let url = match Url::parse(raw) {
        Ok(url) => url,
        Err(_) => Url::parse(API)
            .map_err(|_| anyhow!("ASMR 媒体地址无效"))?
            .join(raw)
            .map_err(|_| anyhow!("ASMR 媒体地址无效"))?,
    };
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        bail!("ASMR 媒体地址无效");
    }
    Ok(url)
}

fn checked_response(response: Response) -> Result<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let reason = match status {
        StatusCode::UNAUTHORIZED => "令牌无效、已过期或未授权",
        StatusCode::FORBIDDEN => "没有访问权限",
        StatusCode::NOT_FOUND => "资源不存在",
        StatusCode::TOO_MANY_REQUESTS => "请求过于频繁，请稍后重试",
        _ => "服务暂时不可用",
    };
    // Neither the URL nor response body is included in errors/logs.
    Err(anyhow!("ASMR 请求失败（HTTP {status}）：{reason}"))
}

fn validate_work_id(work_id: &str) -> Result<()> {
    if work_id.is_empty()
        || work_id.len() > 128
        || !work_id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        bail!("ASMR 作品 ID 无效");
    }
    Ok(())
}

fn flatten_nodes(nodes: &[TrackNode]) -> Result<Vec<AsmrTrack>> {
    let mut files = Vec::new();
    let mut visited = 0_usize;
    for node in nodes {
        flatten_node(node, &[], &mut files, 0, &mut visited)?;
    }
    Ok(files)
}

fn folder_paths(nodes: &[TrackNode]) -> Result<Vec<String>> {
    let mut folders = Vec::new();
    collect_folders(nodes, &[], &mut folders, 0)?;
    Ok(folders)
}

fn folder_paths_from_files(files: &[AsmrTrack]) -> Vec<String> {
    let mut folders = Vec::new();
    for file in files {
        let segments: Vec<&str> = file.path.split('/').collect();
        let mut path = String::new();
        for segment in segments.iter().take(segments.len().saturating_sub(1)) {
            if segment.is_empty() {
                continue;
            }
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(segment);
            if !folders.contains(&path) {
                folders.push(path.clone());
            }
        }
    }
    folders
}
fn collect_folders(
    nodes: &[TrackNode],
    parents: &[String],
    folders: &mut Vec<String>,
    depth: usize,
) -> Result<()> {
    if depth > MAX_TREE_DEPTH {
        bail!("ASMR 轨道树过大或存在循环嵌套");
    }
    for node in nodes {
        if !node.kind.trim().eq_ignore_ascii_case("folder") {
            continue;
        }
        let title = safe_path_segment(&node.title)?;
        let mut path = parents.to_vec();
        path.push(title);
        folders.push(path.join("/"));
        collect_folders(&node.children, &path, folders, depth + 1)?;
    }
    Ok(())
}
fn flatten_node(
    node: &TrackNode,
    parents: &[String],
    files: &mut Vec<AsmrTrack>,
    depth: usize,
    visited: &mut usize,
) -> Result<()> {
    if depth > MAX_TREE_DEPTH || *visited >= MAX_TREE_NODES {
        bail!("ASMR 轨道树过大或存在循环嵌套");
    }
    *visited += 1;
    let kind = node.kind.trim().to_ascii_lowercase();
    if kind == "folder" {
        let title = safe_path_segment(&node.title)?;
        let mut path = parents.to_vec();
        path.push(title);
        for child in &node.children {
            flatten_node(child, &path, files, depth + 1, visited)?;
        }
        return Ok(());
    }
    if !matches!(kind.as_str(), "audio" | "text") {
        return Ok(());
    }
    let allowed: &[&str] = if kind == "audio" {
        &AUDIO_EXTENSIONS
    } else {
        &SUBTITLE_EXTENSIONS
    };
    let mut title = safe_path_segment(&node.title)?;
    let mut extension = allowed_extension(&title);
    if extension.is_none() {
        extension = node
            .media_download_url
            .as_deref()
            .or(node.media_stream_url.as_deref())
            .and_then(|url| normalize_media_url(url).ok())
            .and_then(|url| url.path_segments()?.next_back().map(ToOwned::to_owned))
            .and_then(|name| allowed_extension(&name));
    }
    let Some(extension) = extension.filter(|value| allowed.contains(&value.as_str())) else {
        return Ok(());
    };
    if !title
        .to_ascii_lowercase()
        .ends_with(&format!(".{extension}"))
    {
        title.push('.');
        title.push_str(&extension);
    }
    let mut segments = parents.to_vec();
    segments.push(title);
    files.push(AsmrTrack {
        path: segments.join("/"),
        title: node.title.trim().to_owned(),
        kind,
        hash: node.hash.trim().to_owned(),
        duration: node.duration,
        size: node.size,
        media_stream_url: node
            .media_stream_url
            .as_deref()
            .map(normalize_media_url)
            .transpose()?
            .map(|url| url.to_string()),
        media_download_url: node
            .media_download_url
            .as_deref()
            .map(normalize_media_url)
            .transpose()?
            .map(|url| url.to_string()),
        subtitle_path: None,
        extra: node.extra.clone(),
    });
    Ok(())
}

fn pair_subtitles(work: AsmrWork, files: &[AsmrTrack], folders: &[String]) -> AsmrDetail {
    let mut tracks: Vec<AsmrTrack> = files
        .iter()
        .filter(|file| file.kind == "audio")
        .cloned()
        .collect();
    let subtitles: Vec<&AsmrTrack> = files.iter().filter(|file| file.kind == "text").collect();
    for audio in &mut tracks {
        let Some(stem) = relative_stem(&audio.path) else {
            continue;
        };
        let exact: Vec<&AsmrTrack> = subtitles
            .iter()
            .copied()
            .filter(|subtitle| relative_stem(&subtitle.path).as_deref() == Some(stem.as_str()))
            .collect();
        let selected = pick_subtitle(exact).or_else(|| {
            // A translated subtitle may live in another folder. Only a unique
            // basename match is safe; ambiguous matches are never guessed.
            let name = audio.path.rsplit('/').next().unwrap_or_default();
            let audio_stem = file_stem(name)?;
            let matches: Vec<&AsmrTrack> = subtitles
                .iter()
                .copied()
                .filter(|subtitle| {
                    subtitle
                        .path
                        .rsplit('/')
                        .next()
                        .and_then(file_stem)
                        .as_deref()
                        == Some(audio_stem.as_str())
                })
                .collect();
            (matches.len() == 1).then(|| matches[0])
        });
        if let Some(subtitle) = selected {
            audio.subtitle_path = Some(subtitle.path.clone());
        }
    }
    AsmrDetail { work, tracks, files: files.to_vec(), folders: folders.to_vec() }
}

fn pick_subtitle(mut subtitles: Vec<&AsmrTrack>) -> Option<&AsmrTrack> {
    subtitles.sort_by_key(|subtitle| {
        let extension = allowed_extension(&subtitle.path).unwrap_or_default();
        let priority = SUBTITLE_EXTENSIONS
            .iter()
            .position(|candidate| *candidate == extension)
            .unwrap_or(SUBTITLE_EXTENSIONS.len());
        (priority, subtitle.path.as_str())
    });
    subtitles.into_iter().next()
}

fn relative_stem(path: &str) -> Option<String> {
    let (parent, name) = path.rsplit_once('/')?;
    Some(format!("{parent}/{}", file_stem(name)?))
}

fn file_stem(name: &str) -> Option<String> {
    let (stem, extension) = name.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    if !SUBTITLE_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
        && !AUDIO_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
    {
        return None;
    }
    let mut stem = stem.to_lowercase();
    if let Some((base, extension)) = stem.rsplit_once('.')
        && !base.is_empty()
        && AUDIO_EXTENSIONS.contains(&extension)
    {
        stem = base.to_owned();
    }
    Some(stem)
}

pub(crate) fn allowed_extension(path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next()?;
    let (stem, extension) = name.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    let extension = extension.to_ascii_lowercase();
    (AUDIO_EXTENSIONS.contains(&extension.as_str())
        || SUBTITLE_EXTENSIONS.contains(&extension.as_str()))
    .then_some(extension)
}

fn safe_path_segment(raw: &str) -> Result<String> {
    let segment = raw.trim();
    if segment.is_empty()
        || matches!(segment, "." | "..")
        || segment
            .chars()
            .any(|c| c == '/' || c == '\\' || c == '\0' || c.is_control())
        || segment.contains(':')
        || segment.ends_with(['.', ' '])
        || Path::new(segment).is_absolute()
        || Path::new(segment).components().count() != 1
        || matches!(
            Path::new(segment).components().next(),
            Some(Component::Prefix(_))
        )
        || is_windows_reserved_name(segment.split('.').next().unwrap_or_default())
    {
        bail!("ASMR 轨道名称包含不安全路径");
    }
    Ok(segment.to_owned())
}

fn is_windows_reserved_name(name: &str) -> bool {
    matches!(
        name.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn opaque_key(value: &(impl Hash + ?Sized)) -> String {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn file_size(path: &Path) -> Result<Option<u64>> {
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(Some(metadata.len())),
        Ok(_) => Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("无法检查 ASMR 缓存文件"),
    }
}

fn temp_path(destination: &Path) -> PathBuf {
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("asmr-download");
    destination.with_file_name(format!(".{name}.{}.{counter}.tmp", std::process::id()))
}

fn atomic_write(destination: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).context("无法创建 ASMR 缓存目录")?;
    }
    let temporary = temp_path(destination);
    let result = (|| -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .context("无法创建 ASMR 临时文件")?;
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        replace_file(&temporary, destination)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

fn atomic_write_response(destination: &Path, mut response: Response) -> Result<u64> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).context("无法创建 ASMR 缓存目录")?;
    }
    let temporary = temp_path(destination);
    let result = (|| -> Result<u64> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .context("无法创建 ASMR 临时文件")?;
        let size = std::io::copy(&mut response, &mut file)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        replace_file(&temporary, destination)?;
        Ok(size)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

#[cfg(windows)]
fn replace_file(source: &Path, destination: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    let source = wide(source);
    let destination = wide(destination);
    // MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH
    let moved = unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), 0x1 | 0x8) };
    if moved == 0 {
        Err(std::io::Error::last_os_error()).context("无法替换 ASMR 缓存文件")
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace_file(source: &Path, destination: &Path) -> Result<()> {
    std::fs::rename(source, destination).context("无法替换 ASMR 缓存文件")
}

fn deserialize_id<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Id {
        Number(u64),
        Text(String),
    }
    Ok(match Option::<Id>::deserialize(deserializer)? {
        Some(Id::Number(number)) => number.to_string(),
        Some(Id::Text(text)) => text,
        None => String::new(),
    })
}

fn deserialize_optional_id<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    deserialize_id(deserializer).map(|id| (!id.is_empty()).then_some(id))
}

fn deserialize_vec<'de, D, T>(deserializer: D) -> std::result::Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::AUTHORIZATION;
    use serde_json::json;

    fn node(kind: &str, title: &str, hash: &str) -> TrackNode {
        TrackNode {
            kind: kind.into(),
            title: title.into(),
            hash: hash.into(),
            ..TrackNode::default()
        }
    }

    fn client() -> Client {
        let directory = std::env::temp_dir().join(format!(
            "moe-koo-asmr-client-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let client = Client::new(Some("http://127.0.0.1:9"), &directory).unwrap();
        let _ = std::fs::remove_dir_all(directory);
        client
    }

    #[test]
    fn bearer_is_only_attached_to_trusted_https_hosts() {
        let client = client();
        client.set_token("test-token-123").unwrap();
        for url in [
            "https://api.asmr-200.com/api/work/1",
            "https://API.ASMR-100.com/api/work/1",
            "https://api.asmr-300.com./api/work/1",
            "https://mirror.api.asmr.one/api/work/1",
        ] {
            let request = client.authorize(client.http.get(url)).build().unwrap();
            assert_eq!(
                request.headers().get(AUTHORIZATION).unwrap(),
                "Bearer test-token-123",
                "{url}"
            );
        }
        for url in [
            "https://api.asmr-200.com.evil.example/api/work/1",
            "https://evilapi.asmr-200.com/api/work/1",
            "https://api.asmr-100.com.evil.example/api/work/1",
            "https://api.asmr.one.evil.example/api/work/1",
            "https://raw.kiko-play-niptan.one/media/stream/a.wav",
            "http://api.asmr-200.com/api/work/1",
        ] {
            let request = client.authorize(client.http.get(url)).build().unwrap();
            assert!(!request.headers().contains_key(AUTHORIZATION), "{url}");
        }
        assert!(!is_trusted_auth_url(
            &Url::parse("https://user:password@api.asmr-200.com/api/work/1").unwrap()
        ));
        assert!(normalize_media_url("https://user:password@cdn.example/track.mp3").is_err());
    }

    #[test]
    fn token_lifecycle_is_independent_and_validated() {
        let client = client();
        assert!(!client.has_access_token());
        client.load_token(Some("  test-token-123  ")).unwrap();
        assert!(client.has_access_token());
        client.clear_token();
        assert!(!client.has_access_token());
        assert!(client.set_token("short").is_err());
        assert!(client.set_token("contains whitespace").is_err());
        client.load_token(None).unwrap();
        assert!(!client.has_access_token());
    }

    #[test]
    fn flatten_preserves_folders_and_pairs_only_correct_subtitles() {
        let nodes = vec![TrackNode {
            kind: "folder".into(),
            title: "Disc 1".into(),
            children: vec![
                node("audio", "01 - Intro.mp3", "work/1"),
                TrackNode {
                    kind: "folder".into(),
                    title: "字幕".into(),
                    children: vec![node("text", "01 - Intro.srt", "work/2")],
                    ..TrackNode::default()
                },
                node("audio", "02 - Same.mp3", "work/3"),
                node("audio", "03 - Duplicate.wav", "work/4"),
                node("text", "03 - Duplicate.vtt", "work/5"),
                TrackNode {
                    kind: "folder".into(),
                    title: "Other".into(),
                    children: vec![node("text", "03 - Duplicate.ass", "work/6")],
                    ..TrackNode::default()
                },
            ],
            ..TrackNode::default()
        }];
        let files = flatten_nodes(&nodes).unwrap();
        assert_eq!(files[0].path, "Disc 1/01 - Intro.mp3");
        assert_eq!(files[1].path, "Disc 1/字幕/01 - Intro.srt");
        let detail = pair_subtitles(AsmrWork::default(), &files, &[]);
        assert_eq!(detail.tracks.len(), 3);
        assert_eq!(
            detail.tracks[0].subtitle_path.as_deref(),
            Some("Disc 1/字幕/01 - Intro.srt")
        );
        assert_eq!(detail.tracks[1].subtitle_path, None);
        // Exact folder match wins even when another folder has the same basename.
        assert_eq!(
            detail.tracks[2].subtitle_path.as_deref(),
            Some("Disc 1/03 - Duplicate.vtt")
        );
    }

    #[test]
    fn cross_folder_pairing_requires_a_unique_basename() {
        let files: Vec<AsmrTrack> = vec![
            AsmrTrack {
                path: "A/01.mp3".into(),
                kind: "audio".into(),
                ..AsmrTrack::default()
            },
            AsmrTrack {
                path: "B/01.srt".into(),
                kind: "text".into(),
                ..AsmrTrack::default()
            },
            AsmrTrack {
                path: "C/01.vtt".into(),
                kind: "text".into(),
                ..AsmrTrack::default()
            },
        ];
        let detail = pair_subtitles(AsmrWork::default(), &files, &[]);
        assert_eq!(detail.tracks[0].subtitle_path, None);
    }

    #[test]
    fn subtitle_names_can_include_the_audio_extension() {
        let files = vec![
            AsmrTrack {
                path: "WAV/無SE/Track01.wav".into(),
                kind: "audio".into(),
                ..AsmrTrack::default()
            },
            AsmrTrack {
                path: "WAV/無SE/Track01.wav.vtt".into(),
                kind: "text".into(),
                ..AsmrTrack::default()
            },
        ];
        let detail = pair_subtitles(AsmrWork::default(), &files, &[]);
        assert_eq!(
            detail.tracks[0].subtitle_path.as_deref(),
            Some("WAV/無SE/Track01.wav.vtt")
        );
    }

    #[test]
    fn only_allowed_audio_and_subtitle_extensions_are_flattened() {
        for extension in AUDIO_EXTENSIONS {
            assert_eq!(
                allowed_extension(&format!("Track.{extension}")),
                Some(extension.into())
            );
            assert_eq!(
                allowed_extension(&format!("TRACK.{}", extension.to_uppercase())),
                Some(extension.into())
            );
        }
        for extension in SUBTITLE_EXTENSIONS {
            assert_eq!(
                allowed_extension(&format!("Track.{extension}")),
                Some(extension.into())
            );
        }
        for path in ["Track.pdf", "Track.png", "Track", "Track.mp3.exe", ".mp3"] {
            assert_eq!(allowed_extension(path), None, "{path}");
        }
        let files = flatten_nodes(&[
            node("audio", "ok.mp3", "1"),
            node("audio", "image.png", "2"),
            node("text", "subtitle.vtt", "3"),
            node("text", "notes.pdf", "4"),
            node("image", "image.jpg", "5"),
        ])
        .unwrap();
        assert_eq!(files.len(), 2);
    }

    #[test]
    fn url_without_extension_can_use_media_extension() {
        let mut audio = node("audio", "Track", "1");
        audio.media_download_url = Some("/media/download/Track.FLAC?signature=x".into());
        let files = flatten_nodes(&[audio]).unwrap();
        assert_eq!(files[0].path, "Track.flac");
        assert_eq!(
            files[0].media_download_url.as_deref(),
            Some("https://api.asmr-200.com/media/download/Track.FLAC?signature=x")
        );
    }

    #[test]
    fn unsafe_track_paths_are_rejected() {
        for title in [
            "../escape.mp3",
            "..\\escape.mp3",
            "/absolute.mp3",
            "C:\\escape.mp3",
            "NUL.mp3",
            "folder/track.mp3",
            "track\u{0000}.mp3",
            "trailing.mp3.",
        ] {
            assert!(
                flatten_nodes(&[node("audio", title, "1")]).is_err(),
                "{title}"
            );
        }
        assert!(validate_work_id("1/../../secret").is_err());
        assert!(validate_work_id("work?x=1").is_err());
        assert!(validate_work_id("RJ01234567").is_ok());
    }

    #[test]
    fn cache_keys_are_opaque_and_extensions_are_allowlisted() {
        let first = opaque_key(&("42", "secret/hash", "秘密/軌道.mp3", "audio"));
        let second = opaque_key(&("42", "secret/hash", "秘密/軌道.mp3", "audio"));
        assert_eq!(first, second);
        assert!(first.bytes().all(|c| c.is_ascii_hexdigit()));
        assert!(!first.contains("secret"));
        assert!(!first.contains('密'));
        assert!(!first.contains('/'));
    }

    #[test]
    fn atomic_writes_replace_existing_files_without_temp_leaks() {
        let directory =
            std::env::temp_dir().join(format!("moe-koo-asmr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("media.bin");
        atomic_write(&path, b"first").unwrap();
        atomic_write(&path, b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn public_response_defaults_and_unknown_fields_are_tolerated() {
        let page: AsmrPage = serde_json::from_value(json!({
            "works": [{"id": 42, "title": "Example", "vas": null, "tags": null,
                       "futureField": {"anything": true}}],
            "pagination": {"currentPage": 1, "pageSize": 20, "totalCount": 1}
        }))
        .unwrap();
        assert_eq!(page.works[0].id, "42");
        assert!(page.works[0].vas.is_empty());
        assert!(page.works[0].tags.is_empty());
        assert!(page.works[0].extra.contains_key("futureField"));
        assert_eq!(page.total(), 1);

        let empty: AsmrPage = serde_json::from_str("{}").unwrap();
        assert!(empty.works.is_empty());
        let nodes: Vec<TrackNode> = serde_json::from_value(json!([
            {"type": "folder", "title": "A", "children": null, "future": 1},
            {"type": "audio", "title": "01.mp3", "hash": "x/y", "size": null,
             "duration": 339.284, "mediaStreamUrl": "https://cdn.example/01.mp3"}
        ]))
        .unwrap();
        let files = flatten_nodes(&nodes).unwrap();
        assert_eq!(files[0].duration, Some(339.284));
    }

    #[test]
    fn live_snake_case_work_details_match_cached_camel_case() {
        let live: AsmrWork = serde_json::from_value(json!({
            "id": 1683351,
            "title": "Example",
            "circle_id": 1005704,
            "release": "2026-10-02",
            "create_date": "2026-11-01",
            "dl_count": 53,
            "review_count": 2,
            "rate_count": 3,
            "rate_average_2dp": 4.5,
            "rate_count_detail": null,
            "rank": {"rank": 1},
            "has_subtitle": true,
            "original_workno": "RJ01671143",
            "source_id": "RJ01683351",
            "source_type": "DLSITE",
            "circle": {"id": 1005704, "name": "Circle"}
        }))
        .unwrap();
        assert_eq!(live.circle_id.as_deref(), Some("1005704"));
        assert_eq!(live.create_date.as_deref(), Some("2026-11-01"));
        assert_eq!(live.dl_count, 53);
        assert_eq!(live.rate_average_2dp, 4.5);
        assert!(live.has_subtitle);
        assert!(live.rate_count_detail.is_empty());
        assert_eq!(live.rank, Some(json!({"rank": 1})));
        let cached = serde_json::to_value(&live).unwrap();
        assert_eq!(cached["hasSubtitle"], true);
        assert_eq!(cached["circleId"], "1005704");
        assert_eq!(serde_json::from_value::<AsmrWork>(cached).unwrap(), live);
    }

    #[test]
    fn auth_anonymous_and_login_shapes_are_supported() {
        let response: AuthResponse = serde_json::from_value(json!({
            "user": {"loggedIn": false}, "auth": true, "reg": true
        }))
        .unwrap();
        assert!(!response.user.logged_in);
        assert!(response.auth_enabled);
        assert!(response.registration_enabled);

        let response: LoginResponse = serde_json::from_value(json!({
            "token": "test-token-123", "user": {"id": 7, "name": "example", "loggedIn": true},
            "ignored": "value"
        }))
        .unwrap();
        assert_eq!(response.token, "test-token-123");
        assert_eq!(response.user.id, "7");
        let auth = AsmrAuth {
            token: Some("test-token-123".into()),
            user: response.user,
            authenticated: true,
            logged_in: true,
            auth_enabled: true,
            registration_enabled: true,
        };
        let serialized = serde_json::to_value(auth).unwrap();
        assert!(serialized.get("token").is_none());
        assert_eq!(serialized["authenticated"], true);
    }

    #[test]
    fn browse_cache_is_permanent_and_refresh_can_fall_back_offline() {
        let directory =
            std::env::temp_dir().join(format!("moe-koo-asmr-browse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let client = Client::new(Some("http://127.0.0.1:9"), &directory).unwrap();
        let query = AsmrQuery {
            page: 1,
            page_size: 20,
            order: "create_date".into(),
            sort: "desc".into(),
            ..AsmrQuery::default()
        };
        let page = AsmrPage {
            works: vec![AsmrWork {
                id: "42".to_string(),
                title: "Cached".to_string(),
                ..AsmrWork::default()
            }],
            pagination: AsmrPagination {
                current_page: 1,
                page_size: 20,
                total_count: 1,
            },
        };
        client.write_browse(&query, &page).unwrap();

        assert_eq!(client.browse_with_refresh(&query, false).unwrap(), page);
        assert_eq!(client.browse_with_refresh(&query, true).unwrap(), page);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn detail_cache_works_offline() {
        let directory =
            std::env::temp_dir().join(format!("moe-koo-asmr-detail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let client = Client::new(Some("http://127.0.0.1:9"), &directory).unwrap();
        let detail = AsmrDetail {
            work: AsmrWork {
                id: "42".into(),
                title: "Cached".into(),
                ..AsmrWork::default()
            },
            tracks: vec![AsmrTrack {
                path: "A/Track.mp3".into(),
                kind: "audio".into(),
                ..AsmrTrack::default()
            }],
            ..AsmrDetail::default()
        };
        client
            .write_detail(
                "42",
                &CachedDetail {
                    detail: detail.clone(),
                    files: detail.tracks.clone(),
                },
            )
            .unwrap();
        assert_eq!(client.detail("42").unwrap(), detail);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn play_and_subtitle_download_atomically_and_reuse_cache() {
        use std::io::Read;
        use std::net::TcpListener;
        use std::thread;

        fn server(
            body: &'static [u8],
            requests: usize,
        ) -> (String, thread::JoinHandle<Vec<String>>) {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let handle = thread::spawn(move || {
                let mut received = Vec::new();
                for _ in 0..requests {
                    let (mut stream, _) = listener.accept().unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let mut request = Vec::new();
                    let mut buffer = [0_u8; 1024];
                    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                        let count = stream.read(&mut buffer).unwrap();
                        if count == 0 {
                            break;
                        }
                        request.extend_from_slice(&buffer[..count]);
                    }
                    received.push(String::from_utf8_lossy(&request).to_string());
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .unwrap();
                    stream.write_all(body).unwrap();
                }
                received
            });
            (format!("http://{address}"), handle)
        }

        let directory =
            std::env::temp_dir().join(format!("moe-koo-asmr-download-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let client = Client::new(None, &directory).unwrap();
        client.set_token("test-token-123").unwrap();
        const AUDIO: &[u8] = b"ID3 fake audio bytes";
        const SUBTITLE: &[u8] = b"1\n00:00:00,000 --> 00:00:01,000\nHello\n";
        let (audio_base, audio_server) = server(AUDIO, 1);
        let (subtitle_base, subtitle_server) = server(SUBTITLE, 1);
        let audio = AsmrTrack {
            path: "Folder/01.mp3".into(),
            title: "01.mp3".into(),
            kind: "audio".into(),
            hash: "work/1".into(),
            size: Some(AUDIO.len() as u64),
            media_stream_url: Some(format!("{audio_base}/audio.mp3")),
            ..AsmrTrack::default()
        };
        let subtitle = AsmrTrack {
            path: "Folder/01.srt".into(),
            title: "01.srt".into(),
            kind: "text".into(),
            hash: "work/2".into(),
            size: Some(SUBTITLE.len() as u64),
            media_stream_url: Some(format!("{subtitle_base}/subtitle.srt")),
            ..AsmrTrack::default()
        };
        let detail = pair_subtitles(AsmrWork::default(), &[audio.clone(), subtitle.clone()], &[]);
        client
            .write_detail(
                "42",
                &CachedDetail {
                    detail: detail.clone(),
                    files: vec![audio, subtitle],
                },
            )
            .unwrap();

        let playback = client.play("Folder/01.mp3", "42").unwrap();
        assert_eq!(std::fs::read(&playback.path).unwrap(), AUDIO);
        assert!(playback.path.starts_with(directory.join("asmr/media")));
        assert_eq!(
            playback.track.subtitle_path.as_deref(),
            Some("Folder/01.srt")
        );
        let subtitle = client
            .subtitle_with_refresh("Folder/01.mp3", "42", false)
            .unwrap();
        assert!(std::fs::read(&subtitle.path).unwrap().starts_with(b"1\n"));
        assert!(subtitle.path.starts_with(directory.join("asmr/subtitles")));
        assert_eq!(subtitle.track.path, "Folder/01.srt");

        for request in audio_server
            .join()
            .unwrap()
            .into_iter()
            .chain(subtitle_server.join().unwrap())
        {
            assert!(!request.to_ascii_lowercase().contains("authorization:"));
        }
        // Both files are now local; replay must not contact the servers again.
        assert_eq!(client.play("Folder/01.mp3", "42").unwrap(), playback);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn client_and_results_are_send_clone() {
        fn assert_send_clone<T: Send + Clone>() {}
        assert_send_clone::<Client>();
        assert_send_clone::<AsmrAuth>();
        assert_send_clone::<AsmrPage>();
        assert_send_clone::<AsmrDetail>();
        assert_send_clone::<AsmrPlayback>();
        assert_send_clone::<AsmrSubtitle>();
    }
}
