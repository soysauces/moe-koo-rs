use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use reqwest::blocking::{Client as HttpClient, RequestBuilder, Response};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::api_cache::ApiCache;
use crate::model::{Item, Kind};

const API: &str = "https://api.bgm.tv/v0";
const PAGE_SIZE: u32 = 30;
const SEARCH_TTL: Duration = Duration::from_secs(10 * 60);
const BROWSE_TTL: Duration = Duration::from_secs(60 * 60);
const SUBJECT_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const EPISODES_AIRING_TTL: Duration = Duration::from_secs(6 * 60 * 60);
const EPISODES_STABLE_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const CALENDAR_TTL: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    pub bgm_id: u64,
    pub subject_type: u8,
    pub name: String,
    pub name_cn: String,
    pub summary: String,
    pub score: f32,
    pub rank: u32,
    pub date: String,
    pub image: String,
    pub tags: Vec<String>,
    pub eps: u32,
    pub volumes: u32,
    pub total_episodes: u32,
    pub nsfw: bool,
}

impl Meta {
    pub fn display_name(&self) -> &str {
        if self.name_cn.is_empty() {
            &self.name
        } else {
            &self.name_cn
        }
    }

    fn from_subject(subject: Subject) -> Self {
        subject.into()
    }

    pub fn unit_label(&self) -> &'static str {
        match self.subject_type {
            1 => "话",
            2 => "集",
            3 => "条",
            _ => "项",
        }
    }

    pub fn total_units(&self) -> u32 {
        if self.subject_type == 1 {
            self.volumes.max(self.eps)
        } else {
            self.total_episodes.max(self.eps)
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Episode {
    pub id: u64,
    pub sort: f32,
    pub name: String,
    pub name_cn: String,
    pub airdate: String,
    pub duration: String,
    pub desc: String,
}

impl Episode {
    pub fn display_name(&self) -> &str {
        if self.name_cn.is_empty() {
            &self.name
        } else {
            &self.name_cn
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPage {
    pub items: Vec<Meta>,
    pub total: u64,
    pub offset: u32,
    pub limit: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectedSubject {
    #[serde(flatten)]
    pub meta: Meta,
    pub my_rating: u8,
    pub collection_type: u8,
    pub comment: String,
    pub personal_tags: Vec<String>,
    pub episode_status: u32,
    pub volume_status: u32,
    pub updated_at: String,
    pub private: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionPage {
    pub user: BangumiUser,
    pub items: Vec<CollectedSubject>,
    pub total: u64,
    pub offset: u32,
    pub limit: u32,
}

#[derive(Debug, Default, Deserialize)]
struct UserCollection {
    #[serde(default)]
    rate: u8,
    #[serde(default)]
    r#type: u8,
    #[serde(default)]
    comment: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    ep_status: u32,
    #[serde(default)]
    vol_status: u32,
    #[serde(default)]
    updated_at: String,
    #[serde(default)]
    private: bool,
    subject: Subject,
}

impl From<UserCollection> for CollectedSubject {
    fn from(collection: UserCollection) -> Self {
        Self {
            meta: Meta::from(collection.subject),
            my_rating: collection.rate,
            collection_type: collection.r#type,
            comment: collection.comment,
            personal_tags: collection.tags,
            episode_status: collection.ep_status,
            volume_status: collection.vol_status,
            updated_at: collection.updated_at,
            private: collection.private,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Weekday {
    pub id: u8,
    pub cn: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarDay {
    pub weekday: Weekday,
    pub items: Vec<Meta>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BangumiUser {
    pub id: u64,
    pub username: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub avatar: String,
}

pub struct Client {
    http: HttpClient,
    cache: Option<ApiCache>,
    access_token: RwLock<Option<String>>,
    auth_error: RwLock<Option<String>>,
    auth_checked_at: RwLock<Option<i64>>,
}

impl Client {
    #[cfg(test)]
    pub fn new(proxy: Option<&str>) -> Result<Self> {
        Self::build(proxy, None)
    }

    pub fn with_cache(proxy: Option<&str>, cache_path: &Path) -> Result<Self> {
        Self::build(proxy, Some(ApiCache::open(cache_path)?))
    }

    fn build(proxy: Option<&str>, cache: Option<ApiCache>) -> Result<Self> {
        let mut builder = HttpClient::builder()
            .user_agent(concat!(
                "moe-koo-rs/",
                env!("CARGO_PKG_VERSION"),
                " (local Bangumi client)"
            ))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20));

        if let Some(proxy) = proxy {
            builder = builder.proxy(reqwest::Proxy::all(proxy).context("代理地址无效")?);
        }

        Ok(Self {
            http: builder.build()?,
            cache,
            access_token: RwLock::new(None),
            auth_error: RwLock::new(None),
            auth_checked_at: RwLock::new(None),
        })
    }

    pub fn set_access_token(&self, token: Option<String>) {
        let token = token.and_then(|value| {
            let value = value.trim().to_string();
            (!value.is_empty()).then_some(value)
        });
        if let Ok(mut current) = self.access_token.write() {
            *current = token;
        }
        if let Ok(mut error) = self.auth_error.write() {
            *error = None;
        }
        if let Ok(mut checked_at) = self.auth_checked_at.write() {
            *checked_at = None;
        }
    }

    pub fn has_access_token(&self) -> bool {
        self.access_token
            .read()
            .ok()
            .and_then(|token| token.clone())
            .is_some()
    }

    pub fn auth_error(&self) -> Option<String> {
        self.auth_error.read().ok().and_then(|error| error.clone())
    }

    pub fn auth_checked_at(&self) -> Option<i64> {
        self.auth_checked_at.read().ok().and_then(|value| *value)
    }

    pub fn mark_auth_verified(&self) {
        if let Ok(mut error) = self.auth_error.write() {
            *error = None;
        }
        if let Ok(mut checked_at) = self.auth_checked_at.write() {
            *checked_at = Some(now_secs());
        }
    }

    fn invalidate_access_token(&self, status: reqwest::StatusCode) -> String {
        let message =
            format!("Bangumi 登录已失效（HTTP {status}），已切换为公开浏览。请到设置中重新登录。");
        self.set_access_token(None);
        if let Ok(mut error) = self.auth_error.write() {
            *error = Some(message.clone());
        }
        if let Ok(mut checked_at) = self.auth_checked_at.write() {
            *checked_at = Some(now_secs());
        }
        message
    }

    pub fn verify_token(&self, token: &str) -> Result<BangumiUser> {
        let response = self
            .http
            .get(format!("{API}/me"))
            .bearer_auth(token.trim())
            .send()
            .context("请求 Bangumi 失败")?;
        let status = response.status();
        if !status.is_success() {
            let reason = match status {
                reqwest::StatusCode::UNAUTHORIZED => "令牌无效、已过期或已被撤销",
                reqwest::StatusCode::FORBIDDEN => "令牌没有访问该接口的权限",
                reqwest::StatusCode::TOO_MANY_REQUESTS => "请求过于频繁，请稍后重试",
                _ => "Bangumi 服务暂时无法验证令牌",
            };
            anyhow::bail!("Bangumi 令牌验证失败（HTTP {status}）：{reason}");
        }
        response.json().context("解析 Bangumi 用户信息失败")
    }

    pub fn me(&self) -> Result<BangumiUser> {
        let checked_at = now_secs();
        let result = self.get_json(&format!("{API}/me"));
        match &result {
            Ok(_) => self.mark_auth_verified(),
            Err(_) => {
                if let Ok(mut last_checked) = self.auth_checked_at.write() {
                    *last_checked = Some(checked_at);
                }
            }
        }
        result
    }

    pub fn lookup(&self, item: &Item) -> Result<Meta> {
        let subject_type = subject_type(item.kind)
            .with_context(|| format!("{} 没有对应的 Bangumi 条目类型", item.kind.label()))?;
        let keyword = clean_title(&item.title);
        let page = self.search(&keyword, Some(subject_type), 0)?;
        let subject = pick_best(&page.items, &keyword)
            .with_context(|| format!("Bangumi 没找到「{keyword}」"))?;
        Ok(subject.clone())
    }

    pub fn search(
        &self,
        keyword: &str,
        subject_type: Option<u8>,
        offset: u32,
    ) -> Result<SearchPage> {
        let keyword = keyword.trim();
        if keyword.is_empty() {
            anyhow::bail!("搜索关键词不能为空");
        }

        let key = format!(
            "search:{}",
            serde_json::to_string(&(keyword, subject_type, offset))?
        );
        self.cached(&key, SEARCH_TTL, || {
            let request = SearchRequest {
                keyword,
                sort: "match",
                filter: Filter {
                    r#type: subject_type.map(|kind| vec![kind]),
                },
            };
            let response: Paged<Subject> = self.post_json(
                &format!("{API}/search/subjects?limit={PAGE_SIZE}&offset={offset}"),
                &request,
            )?;
            Ok(response.into_page())
        })
    }

    pub fn browse(&self, subject_type: u8, offset: u32) -> Result<SearchPage> {
        self.browse_sorted(subject_type, "rank", offset)
    }

    pub fn browse_sorted(&self, subject_type: u8, sort: &str, offset: u32) -> Result<SearchPage> {
        if !matches!(sort, "rank" | "date") {
            anyhow::bail!("不支持的 Bangumi 排序方式");
        }
        let key = format!("browse:{subject_type}:{sort}:{offset}");
        self.cached(&key, BROWSE_TTL, || {
            let response: Paged<Subject> = self.get_json(&format!(
                "{API}/subjects?type={subject_type}&sort={sort}&limit={PAGE_SIZE}&offset={offset}"
            ))?;
            Ok(response.into_page())
        })
    }

    pub fn collections(
        &self,
        subject_type: u8,
        collection_type: Option<u8>,
        offset: u32,
        limit: u32,
    ) -> Result<CollectionPage> {
        if ![1, 2, 3, 4, 6].contains(&subject_type) {
            anyhow::bail!("不支持的 Bangumi 条目类型");
        }
        if collection_type.is_some_and(|kind| !(1..=5).contains(&kind)) {
            anyhow::bail!("不支持的 Bangumi 收藏状态");
        }
        if !(1..=50).contains(&limit) {
            anyhow::bail!("收藏分页大小必须在 1 到 50 之间");
        }
        if !self.has_access_token() {
            anyhow::bail!("请先登录 Bangumi，再读取你的收藏");
        }
        let user = self.me()?;
        let mut url = reqwest::Url::parse("https://api.bgm.tv/")?;
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("Bangumi 收藏地址无效"))?
            .extend(["v0", "users", &user.username, "collections"]);
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("subject_type", &subject_type.to_string());
            if let Some(kind) = collection_type {
                query.append_pair("type", &kind.to_string());
            }
            query.append_pair("offset", &offset.to_string());
            query.append_pair("limit", &limit.to_string());
        }
        let response: Paged<UserCollection> = self.get_json(url.as_str())?;
        Ok(CollectionPage {
            user,
            items: response.data.into_iter().map(Into::into).collect(),
            total: response.total,
            offset: response.offset,
            limit: response.limit,
        })
    }

    pub fn subject(&self, id: u64) -> Result<Meta> {
        let key = format!("subject:{id}");
        self.cached(&key, SUBJECT_TTL, || {
            let subject: Subject = self.get_json(&format!("{API}/subjects/{id}"))?;
            Ok(Meta::from_subject(subject))
        })
    }

    pub fn calendar(&self) -> Result<Vec<CalendarDay>> {
        let key = format!("calendar:week:{}", utc8_week_start(now_secs()));
        self.cached(&key, CALENDAR_TTL, || {
            let days: Vec<ApiCalendarDay> = self.get_json("https://api.bgm.tv/calendar")?;
            Ok(days.into_iter().map(CalendarDay::from).collect())
        })
    }

    pub fn episodes(&self, id: u64) -> Result<Vec<Episode>> {
        let key = format!("episodes:{id}");
        let ttl = self
            .subject(id)
            .ok()
            .map(|meta| episode_ttl(&meta.date))
            .unwrap_or(EPISODES_AIRING_TTL);
        self.cached(&key, ttl, || {
            let mut episodes: Vec<Episode> = Vec::new();
            let mut offset: u32 = 0;
            loop {
                let response: Paged<ApiEpisode> = self.get_json(&format!(
                    "{API}/episodes?subject_id={id}&limit=200&offset={offset}"
                ))?;
                let count = response.data.len();
                let total = response.total;
                episodes.extend(response.data.into_iter().map(Into::into));
                if count == 0 || episodes.len() as u64 >= total {
                    break;
                }
                offset = offset.saturating_add(count as u32);
            }
            episodes.sort_by(|a, b| a.sort.total_cmp(&b.sort).then(a.id.cmp(&b.id)));
            Ok(episodes)
        })
    }

    fn cached<T, F>(&self, key: &str, ttl: Duration, fetch: F) -> Result<T>
    where
        T: DeserializeOwned + Serialize,
        F: FnOnce() -> Result<T>,
    {
        match &self.cache {
            Some(cache) => cache.fetch(key, ttl, fetch),
            None => fetch(),
        }
    }

    fn post_json<T: DeserializeOwned>(&self, url: &str, body: &impl Serialize) -> Result<T> {
        let response = self
            .authorize(self.http.post(url))
            .json(body)
            .send()
            .context("请求 Bangumi 失败")?;
        self.checked_response(response)?
            .json()
            .context("解析 Bangumi 响应失败")
    }

    fn get_json<T: DeserializeOwned>(&self, url: &str) -> Result<T> {
        let response = self
            .authorize(self.http.get(url))
            .send()
            .context("请求 Bangumi 失败")?;
        self.checked_response(response)?
            .json()
            .context("解析 Bangumi 响应失败")
    }

    fn checked_response(&self, response: Response) -> Result<Response> {
        let status = response.status();
        if matches!(
            status,
            reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN
        ) && self.has_access_token()
        {
            anyhow::bail!(self.invalidate_access_token(status));
        }
        response
            .error_for_status()
            .with_context(|| format!("Bangumi 返回了错误状态（HTTP {status}）"))
    }

    fn authorize(&self, request: RequestBuilder) -> RequestBuilder {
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

fn utc8_days(timestamp: i64) -> i64 {
    timestamp
        .saturating_add(8 * 60 * 60)
        .div_euclid(24 * 60 * 60)
}

fn utc8_week_start(timestamp: i64) -> i64 {
    let days = utc8_days(timestamp);
    days - (days + 3).rem_euclid(7)
}

fn episode_ttl(date: &str) -> Duration {
    date_days(date)
        .map(|date| {
            if utc8_days(now_secs()).saturating_sub(date) >= 180 {
                EPISODES_STABLE_TTL
            } else {
                EPISODES_AIRING_TTL
            }
        })
        .unwrap_or(EPISODES_AIRING_TTL)
}

fn date_days(date: &str) -> Option<i64> {
    let bytes = date.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i64 = date.get(0..4)?.parse().ok()?;
    let month: i64 = date.get(5..7)?.parse().ok()?;
    let day: i64 = date.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_prime = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn subject_type(kind: Kind) -> Option<u8> {
    match kind {
        Kind::Anime => Some(2),
        Kind::Manga => Some(1),
        Kind::Music => Some(3),
        Kind::Galgame => Some(4),
        Kind::Emote => None,
    }
}

pub fn subject_type_label(subject_type: u8) -> &'static str {
    match subject_type {
        1 => "书籍",
        2 => "动画",
        3 => "音乐",
        4 => "游戏",
        6 => "三次元",
        _ => "未知",
    }
}

fn pick_best<'a>(items: &'a [Meta], keyword: &str) -> Option<&'a Meta> {
    let keyword = keyword.to_lowercase();
    items
        .iter()
        .find(|item| item.name_cn.to_lowercase() == keyword || item.name.to_lowercase() == keyword)
        .or_else(|| {
            items.iter().find(|item| {
                let name_cn = item.name_cn.to_lowercase();
                let name = item.name.to_lowercase();
                (!name_cn.is_empty() && name_cn.contains(&keyword)) || name.contains(&keyword)
            })
        })
        .or_else(|| items.first())
}

pub fn clean_title(raw: &str) -> String {
    let mut text = raw.to_string();

    for (open, close) in [('[', ']'), ('(', ')'), ('【', '】')] {
        while let Some(start) = text.find(open) {
            let Some(offset) = text[start..].find(close) else {
                break;
            };
            text.replace_range(start..start + offset + close.len_utf8(), " ");
        }
    }

    if !text.contains(char::is_whitespace) && text.contains('.') {
        text = text.replace('.', " ");
    }

    const NOISE: &[&str] = &[
        "1080p", "720p", "2160p", "480p", "4k", "x264", "x265", "h264", "h265", "hevc", "webrip",
        "web-dl", "bluray", "bdrip", "hdtv", "aac", "flac", "合集", "完结", "全集", "tv", "ova",
        "sp", "season",
    ];

    let cleaned = text
        .split_whitespace()
        .filter(|token| {
            let token = token.to_lowercase();
            if NOISE.contains(&token.as_str()) {
                return false;
            }
            if token.starts_with('s')
                && token.len() >= 2
                && token[1..].chars().all(|c| c.is_ascii_digit())
            {
                return false;
            }
            if token.starts_with('第') && token.ends_with('集') {
                return false;
            }
            if token.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
            !matches!(token.as_str(), "-" | "~" | "|")
        })
        .collect::<Vec<_>>()
        .join(" ");

    if cleaned.trim().is_empty() {
        raw.trim().to_string()
    } else {
        cleaned.trim().to_string()
    }
}

#[derive(Debug, Serialize)]
struct SearchRequest<'a> {
    keyword: &'a str,
    sort: &'a str,
    filter: Filter,
}

#[derive(Debug, Serialize)]
struct Filter {
    #[serde(skip_serializing_if = "Option::is_none")]
    r#type: Option<Vec<u8>>,
}

#[derive(Debug, Deserialize)]
struct Paged<T> {
    #[serde(default)]
    data: Vec<T>,
    #[serde(default)]
    total: u64,
    #[serde(default)]
    offset: u32,
    #[serde(default)]
    limit: u32,
}

impl Paged<Subject> {
    fn into_page(self) -> SearchPage {
        SearchPage {
            items: self.data.into_iter().map(Meta::from_subject).collect(),
            total: self.total,
            offset: self.offset,
            limit: self.limit,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct Subject {
    id: u64,
    #[serde(default)]
    r#type: u8,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    name_cn: Option<String>,
    #[serde(default, alias = "short_summary")]
    summary: Option<String>,
    #[serde(default, alias = "air_date")]
    date: Option<String>,
    #[serde(default)]
    images: Option<Images>,
    #[serde(default)]
    rating: Option<Rating>,
    #[serde(default)]
    score: Option<f32>,
    #[serde(default)]
    tags: Option<Vec<Tag>>,
    #[serde(default)]
    eps: Option<u32>,
    #[serde(default)]
    volumes: Option<u32>,
    #[serde(default)]
    total_episodes: Option<u32>,
    #[serde(default)]
    eps_count: Option<u32>,
    #[serde(default)]
    rank: Option<u64>,
    #[serde(default)]
    nsfw: bool,
}

impl From<Subject> for Meta {
    fn from(subject: Subject) -> Self {
        let name = subject.name.unwrap_or_default();
        let name_cn = subject.name_cn.unwrap_or_default();
        Self {
            bgm_id: subject.id,
            subject_type: subject.r#type,
            name: if name.is_empty() {
                format!("#{}", subject.id)
            } else {
                name
            },
            name_cn,
            summary: subject.summary.unwrap_or_default(),
            score: subject
                .rating
                .as_ref()
                .and_then(|rating| rating.score)
                .or(subject.score)
                .unwrap_or_default(),
            rank: subject
                .rating
                .as_ref()
                .and_then(|r| r.rank)
                .or(subject.rank)
                .map(|rank| rank.min(u64::from(u32::MAX)) as u32)
                .unwrap_or_default(),
            date: subject.date.unwrap_or_default(),
            image: subject
                .images
                .as_ref()
                .and_then(|i| i.large.clone())
                .unwrap_or_default(),
            tags: subject
                .tags
                .unwrap_or_default()
                .into_iter()
                .map(|tag| tag.name)
                .filter(|name| !name.is_empty())
                .collect(),
            eps: subject.eps.unwrap_or_default(),
            volumes: subject.volumes.unwrap_or_default(),
            total_episodes: subject
                .total_episodes
                .or(subject.eps_count)
                .unwrap_or_default(),
            nsfw: subject.nsfw,
        }
    }
}

#[derive(Debug, Deserialize)]
struct ApiCalendarDay {
    #[serde(default)]
    weekday: Option<ApiWeekday>,
    #[serde(default)]
    items: Vec<Subject>,
}

impl From<ApiCalendarDay> for CalendarDay {
    fn from(day: ApiCalendarDay) -> Self {
        Self {
            weekday: day.weekday.map_or_else(
                || Weekday {
                    id: 1,
                    cn: "星期一".into(),
                },
                |weekday| Weekday {
                    id: weekday.id,
                    cn: weekday.cn,
                },
            ),
            items: day.items.into_iter().map(Meta::from_subject).collect(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct ApiWeekday {
    #[serde(default)]
    id: u8,
    #[serde(default)]
    cn: String,
}

#[derive(Debug, Deserialize)]
struct Images {
    #[serde(default)]
    large: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Rating {
    #[serde(default)]
    score: Option<f32>,
    #[serde(default)]
    rank: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct Tag {
    #[serde(default)]
    name: String,
}

#[derive(Debug, Default, Deserialize)]
struct ApiEpisode {
    id: u64,
    #[serde(default)]
    sort: f32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    name_cn: String,
    #[serde(default)]
    airdate: String,
    #[serde(default)]
    duration: String,
    #[serde(default)]
    desc: String,
}

impl From<ApiEpisode> for Episode {
    fn from(episode: ApiEpisode) -> Self {
        Self {
            id: episode.id,
            sort: episode.sort,
            name: episode.name,
            name_cn: episode.name_cn,
            airdate: episode.airdate,
            duration: episode.duration,
            desc: episode.desc,
        }
    }
}

pub enum Job {
    Lookup {
        path: PathBuf,
        item: Box<Item>,
        request_id: u64,
    },
    Search {
        keyword: String,
        subject_type: Option<u8>,
        offset: u32,
        request_id: u64,
    },
    Browse {
        subject_type: u8,
        offset: u32,
        request_id: u64,
    },
    Subject {
        id: u64,
    },
    Episodes {
        id: u64,
    },
    Calendar {
        request_id: u64,
    },
}

pub enum JobResult {
    Meta {
        path: PathBuf,
        request_id: u64,
        result: Result<Meta, String>,
    },
    Search {
        request_id: u64,
        result: Result<SearchPage, String>,
    },
    Subject {
        id: u64,
        result: Result<Meta, String>,
    },
    Episodes {
        id: u64,
        result: Result<Vec<Episode>, String>,
    },
    Calendar {
        request_id: u64,
        result: Result<Vec<CalendarDay>, String>,
    },
    Fatal(String),
}

pub struct Worker {
    jobs: Sender<Job>,
    results: Receiver<JobResult>,
}

impl Worker {
    pub fn spawn(proxy: Option<String>, cache_path: PathBuf) -> Self {
        let (job_tx, job_rx) = mpsc::channel::<Job>();
        let (result_tx, result_rx) = mpsc::channel::<JobResult>();

        thread::spawn(move || {
            let client = match Client::with_cache(proxy.as_deref(), &cache_path) {
                Ok(client) => client,
                Err(err) => {
                    let _ = result_tx.send(JobResult::Fatal(format!(
                        "初始化 Bangumi 客户端失败: {err:#}"
                    )));
                    return;
                }
            };

            while let Ok(job) = job_rx.recv() {
                let (result, failed) = match job {
                    Job::Lookup {
                        path,
                        item,
                        request_id,
                    } => (
                        JobResult::Meta {
                            path,
                            request_id,
                            result: client.lookup(&item).map_err(|err| format!("{err:#}")),
                        },
                        false,
                    ),
                    Job::Search {
                        keyword,
                        subject_type,
                        offset,
                        request_id,
                    } => {
                        let result = client.search(&keyword, subject_type, offset);
                        let failed = result.is_err();
                        (
                            JobResult::Search {
                                request_id,
                                result: result.map_err(|err| format!("{err:#}")),
                            },
                            failed,
                        )
                    }
                    Job::Browse {
                        subject_type,
                        offset,
                        request_id,
                    } => {
                        let result = client.browse(subject_type, offset);
                        let failed = result.is_err();
                        (
                            JobResult::Search {
                                request_id,
                                result: result.map_err(|err| format!("{err:#}")),
                            },
                            failed,
                        )
                    }
                    Job::Subject { id } => {
                        let result = client.subject(id);
                        let failed = result.is_err();
                        (
                            JobResult::Subject {
                                id,
                                result: result.map_err(|err| format!("{err:#}")),
                            },
                            failed,
                        )
                    }
                    Job::Episodes { id } => {
                        let result = client.episodes(id);
                        let failed = result.is_err();
                        (
                            JobResult::Episodes {
                                id,
                                result: result.map_err(|err| format!("{err:#}")),
                            },
                            failed,
                        )
                    }
                    Job::Calendar { request_id } => {
                        let result = client.calendar();
                        let failed = result.is_err();
                        (
                            JobResult::Calendar {
                                request_id,
                                result: result.map_err(|err| format!("{err:#}")),
                            },
                            failed,
                        )
                    }
                };
                let failed = failed
                    || matches!(
                        &result,
                        JobResult::Meta { result: Err(_), .. }
                            | JobResult::Search { result: Err(_), .. }
                            | JobResult::Subject { result: Err(_), .. }
                            | JobResult::Episodes { result: Err(_), .. }
                            | JobResult::Calendar { result: Err(_), .. }
                    );
                if result_tx.send(result).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(if failed { 1500 } else { 500 }));
            }
        });

        Self {
            jobs: job_tx,
            results: result_rx,
        }
    }

    pub fn request(&self, job: Job) -> Result<()> {
        self.jobs
            .send(job)
            .map_err(|_| anyhow::anyhow!("Bangumi 线程已退出"))
    }

    pub fn try_recv(&self) -> Option<JobResult> {
        self.results.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn spawn_status_response(status: &'static str) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
        });
        (format!("http://{address}"), handle)
    }

    #[test]
    fn access_token_is_added_and_removed_from_requests() {
        let client = Client::new(Some("http://127.0.0.1:9")).unwrap();
        let anonymous = client
            .authorize(client.http.get("https://example.com"))
            .build()
            .unwrap();
        assert!(
            !anonymous
                .headers()
                .contains_key(reqwest::header::AUTHORIZATION)
        );

        client.set_access_token(Some("  test-token  ".to_string()));
        assert!(client.has_access_token());
        let authenticated = client
            .authorize(client.http.get("https://example.com"))
            .build()
            .unwrap();
        assert_eq!(
            authenticated.headers().get(reqwest::header::AUTHORIZATION),
            Some(&reqwest::header::HeaderValue::from_static(
                "Bearer test-token"
            ))
        );

        client.set_access_token(None);
        assert!(!client.has_access_token());
    }

    #[test]
    fn unauthorized_response_switches_to_anonymous_browsing() {
        let client = Client::new(None).unwrap();
        client.set_access_token(Some("expired-test-token".to_string()));
        let (url, server) = spawn_status_response("401 Unauthorized");

        let error = client.get_json::<serde_json::Value>(&url).unwrap_err();
        server.join().unwrap();

        assert!(!client.has_access_token());
        assert!(error.to_string().contains("已切换为公开浏览"));
        assert!(client.auth_error().unwrap().contains("HTTP 401"));
        assert!(client.auth_checked_at().is_some());

        client.set_access_token(Some("replacement-test-token".to_string()));
        assert!(client.auth_error().is_none());
        assert!(client.auth_checked_at().is_none());
        client.mark_auth_verified();
        assert!(client.auth_checked_at().is_some());
    }

    #[test]
    fn server_error_keeps_the_saved_token() {
        let client = Client::new(None).unwrap();
        client.set_access_token(Some("valid-test-token".to_string()));
        let (url, server) = spawn_status_response("500 Internal Server Error");

        let error = client.get_json::<serde_json::Value>(&url).unwrap_err();
        server.join().unwrap();

        assert!(client.has_access_token());
        assert!(client.auth_error().is_none());
        assert!(error.to_string().contains("HTTP 500"));
    }

    #[test]
    fn user_response_does_not_expose_private_profile_fields() {
        let user: BangumiUser = serde_json::from_str(
            r#"{"id":42,"username":"demo","nickname":"示例用户","avatar":"https://x/a.png",
            "email":"private@example.com","reg_time":"2020-01-01T00:00:00+08:00"}"#,
        )
        .unwrap();
        let value = serde_json::to_value(user).unwrap();
        assert_eq!(value["username"], "demo");
        assert!(value.get("email").is_none());
        assert!(value.get("regTime").is_none());
    }

    #[test]
    fn parses_account_collection_with_slim_subject() {
        let page: Paged<UserCollection> = serde_json::from_str(
            r#"{"total":1,"offset":0,"limit":30,"data":[{
                "subject_id":400602,"subject_type":2,"rate":8,"type":3,
                "comment":"继续追番","tags":["治愈"],"ep_status":12,"vol_status":0,
                "updated_at":"2026-11-26T10:00:00+08:00","private":true,
                "subject":{"id":400602,"type":2,"name":"葬送のフリーレン",
                "name_cn":"葬送的芙莉莲","short_summary":"简介","date":"2023-09-29",
                "images":{"large":"https://x/cover.jpg"},"score":8.5,"rank":43,
                "tags":[{"name":"奇幻","count":100}],"eps":28,"volumes":0,
                "collection_total":1000}}]}"#,
        )
        .unwrap();
        let collected = CollectedSubject::from(page.data.into_iter().next().unwrap());
        assert_eq!(collected.meta.bgm_id, 400602);
        assert_eq!(collected.meta.display_name(), "葬送的芙莉莲");
        assert_eq!(collected.meta.summary, "简介");
        assert_eq!(collected.meta.score, 8.5);
        assert_eq!(collected.meta.rank, 43);
        assert_eq!(collected.my_rating, 8);
        assert_eq!(collected.collection_type, 3);
        assert_eq!(collected.episode_status, 12);
        assert_eq!(collected.personal_tags, vec!["治愈"]);
        assert!(collected.private);

        let value = serde_json::to_value(collected).unwrap();
        assert_eq!(value["bgmId"], 400602);
        assert_eq!(value["myRating"], 8);
        assert_eq!(value["episodeStatus"], 12);
        assert!(value.get("subject").is_none());
    }

    #[test]
    fn account_collection_requires_login_before_network_access() {
        let client = Client::new(Some("http://127.0.0.1:9")).unwrap();
        let error = client.collections(2, None, 0, 30).unwrap_err();
        assert!(error.to_string().contains("请先登录 Bangumi"));
    }

    #[test]
    fn cleans_common_release_names() {
        assert_eq!(clean_title("葬送的芙莉莲 S01"), "葬送的芙莉莲");
        assert_eq!(
            clean_title("[Nekomoe kissaten] 孤独摇滚！ - 01 [1080p]"),
            "孤独摇滚！"
        );
        assert_eq!(clean_title("Frieren.S01.1080p"), "Frieren");
        assert_eq!(
            clean_title("ATRI -My Dear Moments-"),
            "ATRI -My Dear Moments-"
        );
        assert_eq!(clean_title("电锯人 1-97"), "电锯人 1-97");
        assert_eq!(clean_title("第01集"), "第01集");
    }

    #[test]
    fn subject_cache_hit_does_not_need_network() {
        let path = std::env::temp_dir().join(format!(
            "moe-koo-rs-subject-cache-{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let expected = meta(42, "Cached", "缓存条目");
        {
            let cache = ApiCache::open(&path).unwrap();
            cache.put("subject:42", &expected).unwrap();
        }

        let client = Client::with_cache(Some("http://127.0.0.1:9"), &path).unwrap();
        let actual = client.subject(42).unwrap();
        assert_eq!(actual.bgm_id, 42);
        assert_eq!(actual.name_cn, "缓存条目");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn episode_cache_lives_longer_for_old_titles() {
        assert_eq!(episode_ttl("2020-01-01"), EPISODES_STABLE_TTL);
        let today = crate::scan::ymd((now_secs() + 8 * 60 * 60) as u64);
        assert_eq!(episode_ttl(&today), EPISODES_AIRING_TTL);
        assert_eq!(episode_ttl(""), EPISODES_AIRING_TTL);
    }

    #[test]
    fn cache_calendar_key_changes_at_utc8_monday() {
        assert_eq!(date_days("1970-01-01"), Some(0));
        assert_eq!(utc8_week_start(0), -3);
        assert_eq!(utc8_week_start(4 * 24 * 60 * 60), 4);
    }

    #[test]
    fn local_media_kinds_map_to_bangumi_subject_types() {
        assert_eq!(subject_type(Kind::Anime), Some(2));
        assert_eq!(subject_type(Kind::Manga), Some(1));
        assert_eq!(subject_type(Kind::Music), Some(3));
        assert_eq!(subject_type(Kind::Galgame), Some(4));
        assert_eq!(subject_type(Kind::Emote), None);
        assert_eq!(Meta::unit_label(&meta(1, "", "")), "集");
        for (subject_type, label) in [(1, "话"), (2, "集"), (3, "条"), (4, "项")] {
            let mut item = meta(1, "", "");
            item.subject_type = subject_type;
            assert_eq!(item.unit_label(), label);
        }
    }

    fn meta(id: u64, name: &str, name_cn: &str) -> Meta {
        Meta {
            bgm_id: id,
            subject_type: 2,
            name: name.into(),
            name_cn: name_cn.into(),
            ..Meta::default()
        }
    }

    #[test]
    fn picks_exact_match_first() {
        let items = vec![
            meta(1, "Frieren", "葬送的芙莉莲 第二季"),
            meta(2, "Sousou no Frieren", "葬送的芙莉莲"),
        ];
        assert_eq!(pick_best(&items, "葬送的芙莉莲").unwrap().bgm_id, 2);
        assert_eq!(pick_best(&items, "Frieren").unwrap().bgm_id, 1);
        assert_eq!(pick_best(&items, "完全不存在").unwrap().bgm_id, 1);
    }

    #[test]
    fn tolerates_null_and_missing_fields_from_api() {
        let json = r#"{"total":1,"offset":0,"limit":30,"data":[{"id":1,"type":2,
            "name":"X","name_cn":null,"summary":null,"date":null,"images":null,
            "rating":null,"tags":null,"eps":null,"volumes":null}]}"#;
        let parsed: Paged<Subject> = serde_json::from_str(json).unwrap();
        let page = parsed.into_page();
        let item = &page.items[0];
        assert_eq!(item.name, "X");
        assert_eq!(item.name_cn, "");
        assert_eq!(item.score, 0.0);
        assert_eq!(item.image, "");
        assert_eq!(page.total, 1);
    }

    #[test]
    #[ignore = "需要网络，手动运行"]
    fn loads_real_calendar() {
        let client = Client::new(std::env::var("MOE_KOO_RS_PROXY").ok().as_deref()).unwrap();
        let days = client.calendar().unwrap();
        assert_eq!(days.len(), 7);
        for day in &days {
            assert!((1..=7).contains(&day.weekday.id));
            println!("{}: {} 项", day.weekday.cn, day.items.len());
        }
    }

    #[test]
    fn parses_legacy_calendar_response() {
        let days: Vec<ApiCalendarDay> = serde_json::from_str(
            r#"[{"weekday":{"id":2,"cn":"星期二","en":"Tue","ja":"火曜日"},
            "items":[{"id":400602,"type":2,"name":"葬送のフリーレン",
            "name_cn":"葬送的芙莉莲","summary":null,"air_date":"2023-09-29",
            "air_weekday":5,"images":{"large":"https://x/cover.jpg"},
            "rating":{"score":8.5},"rank":10,"eps":28,"eps_count":28}]}]"#,
        )
        .unwrap();
        let day = CalendarDay::from(days.into_iter().next().unwrap());
        assert_eq!(day.weekday.id, 2);
        assert_eq!(day.weekday.cn, "星期二");
        assert_eq!(day.items.len(), 1);
        assert_eq!(day.items[0].display_name(), "葬送的芙莉莲");
        assert_eq!(day.items[0].date, "2023-09-29");
        assert_eq!(day.items[0].rank, 10);
        assert_eq!(day.items[0].total_units(), 28);
    }

    #[test]
    fn parses_subject_details_and_episodes() {
        let subject: Subject = serde_json::from_str(
            r#"{"id":400602,"type":2,"name":"葬送のフリーレン","name_cn":"葬送的芙莉莲",
            "summary":"简介","date":"2023-09-29","images":{"large":"https://x/cover.jpg"},
            "rating":{"score":8.5,"rank":10},"tags":[{"name":"奇幻","count":100}],
            "eps":28,"total_episodes":28,"nsfw":false}"#,
        )
        .unwrap();
        let meta = Meta::from(subject);
        assert_eq!(meta.rank, 10);
        assert_eq!(meta.tags, vec!["奇幻"]);
        assert_eq!(meta.total_units(), 28);
        assert_eq!(meta.unit_label(), "集");

        let page: Paged<ApiEpisode> = serde_json::from_str(
            r#"{"data":[{"id":8,"sort":2,"name":"ep2","name_cn":"第二集","airdate":"",
            "duration":"24m","desc":"desc"},{"id":7,"sort":1,"name":"ep1","name_cn":"",
            "airdate":"","duration":"","desc":""}],"total":2}"#,
        )
        .unwrap();
        let mut episodes: Vec<Episode> = page.data.into_iter().map(Into::into).collect();
        episodes.sort_by(|a, b| a.sort.total_cmp(&b.sort));
        assert_eq!(episodes[0].display_name(), "ep1");
        assert_eq!(episodes[1].display_name(), "第二集");
    }
}
