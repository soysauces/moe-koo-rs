use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use base64::Engine;
use reqwest::Url;
use reqwest::blocking::Client as HttpClient;
use serde::Serialize;

use crate::asmr;
use crate::auth;
use crate::auth_center::{AuthCenter, AuthUser, ModuleAuthStatus};
use crate::bangumi::{CalendarDay, Client, CollectionPage, Episode, Meta, SearchPage};
use crate::comic;
use crate::db::{Db, WatchLink};
use crate::media_server::MediaServer;
use crate::model::{Item, Kind, WatchStatus};
use crate::subtitle::Subtitle;
use crate::translation::Translator;

type CommandResult<T> = Result<T, String>;

const ACCESS_TOKEN_URL: &str = "https://next.bgm.tv/demo/access-token";
const LOGIN_URL: &str = "https://next.bgm.tv/demo/login?backTo=%2Fdemo%2Faccess-token";

pub struct DesktopState {
    db_path: PathBuf,
    roots: Vec<PathBuf>,
    status: Option<String>,
    bangumi: Arc<Client>,
    covers: Arc<HttpClient>,
    asmr: Arc<asmr::Client>,
    comic: Arc<comic::Client>,
    auth_center: Arc<AuthCenter>,
    media_server: Arc<MediaServer>,
    translator: Arc<Translator>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    version: &'static str,
    roots: Vec<String>,
    status: Option<String>,
    db_path: String,
    auth_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemDto {
    path: String,
    title: String,
    kind: String,
    kind_label: String,
    tags: Vec<String>,
    size_mb: u64,
    files: u32,
    rating: f32,
    status: String,
    status_label: String,
    progress: u32,
    watched_episodes: Vec<u32>,
    added: String,
    size_label: String,
    total_units: u32,
    unit_label: &'static str,
    meta: Option<Meta>,
}

impl ItemDto {
    fn new(item: &Item, meta: Option<&Meta>) -> Self {
        let total_units = meta.map(Meta::total_units).unwrap_or(0).max(item.files);
        let unit_label = meta
            .map(Meta::unit_label)
            .unwrap_or_else(|| item.kind.progress_unit());
        Self {
            path: item.path.display().to_string(),
            title: item.title.clone(),
            kind: item.kind.as_db().to_string(),
            kind_label: item.kind.label().to_string(),
            tags: item.tags.clone(),
            size_mb: item.size_mb,
            files: item.files,
            rating: item.rating,
            status: item.status.as_db().to_string(),
            status_label: item.status.label().to_string(),
            progress: item.progress,
            watched_episodes: item.watched_all(),
            added: item.added.clone(),
            size_label: item.size_label(),
            total_units,
            unit_label,
            meta: meta.cloned(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    info: AppInfo,
    items: Vec<ItemDto>,
    last_scan: Option<u64>,
    kinds: Vec<KindOption>,
    statuses: Vec<StatusOption>,
}

#[derive(Serialize)]
struct KindOption {
    value: String,
    label: String,
}

#[derive(Serialize)]
struct StatusOption {
    value: String,
    label: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    message: String,
    items: Vec<ItemDto>,
    roots: Vec<String>,
    last_scan: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubjectDetail {
    meta: Meta,
    episodes: Vec<Episode>,
    episode_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrBrowseResult {
    pub items: Vec<asmr::AsmrWork>,
    pub total: u64,
    pub page: u32,
    pub page_size: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrPlayback {
    pub url: String,
    pub cached: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AsmrSubtitle {
    pub cues: Vec<crate::subtitle::Cue>,
    pub language: Option<String>,
    pub path: String,
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn lock_state(
    state: &Mutex<DesktopState>,
) -> CommandResult<std::sync::MutexGuard<'_, DesktopState>> {
    state.lock().map_err(|_| "桌面状态不可用".to_string())
}

fn path_strings(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect()
}

fn display_path(path: &Path) -> String {
    path.display().to_string()
}

fn kind_options() -> Vec<KindOption> {
    Kind::ALL
        .into_iter()
        .map(|kind| KindOption {
            value: kind.as_db().to_string(),
            label: kind.label().to_string(),
        })
        .collect()
}

fn status_options() -> Vec<StatusOption> {
    WatchStatus::ALL
        .into_iter()
        .map(|status| StatusOption {
            value: status.as_db().to_string(),
            label: status.label().to_string(),
        })
        .collect()
}

fn read_items(db: &Db) -> Result<Vec<ItemDto>> {
    let items = db.items()?;
    let metas = db.metadata_all()?;
    Ok(items
        .iter()
        .map(|item| ItemDto::new(item, metas.get(&item.path)))
        .collect())
}

fn find_item(db: &Db, path: &str) -> CommandResult<Item> {
    db.items()
        .map_err(err)?
        .into_iter()
        .find(|item| item.path.display().to_string() == path)
        .ok_or_else(|| "收藏条目已不存在，请重新扫描".to_string())
}

fn parse_status(value: &str) -> CommandResult<WatchStatus> {
    WatchStatus::ALL
        .into_iter()
        .find(|status| status.as_db() == value)
        .ok_or_else(|| format!("未知的收藏状态: {value}"))
}

fn normalize_watched(mut episodes: Vec<u32>, total: u32) -> Vec<u32> {
    let limit = if total == 0 { 100_000 } else { total };
    episodes.retain(|episode| *episode > 0 && *episode <= limit);
    episodes.sort_unstable();
    episodes.dedup();
    episodes
}

fn validate_subject_id(id: u64) -> CommandResult<()> {
    if id == 0 || id > i64::MAX as u64 {
        return Err("Bangumi ID 必须大于 0".to_string());
    }
    Ok(())
}

fn validate_episode_id(episode_id: Option<u64>) -> CommandResult<u64> {
    let value = episode_id.unwrap_or(0);
    if value > i64::MAX as u64 {
        return Err("章节 ID 无效".to_string());
    }
    Ok(value)
}

fn validate_episode_sort(episode_sort: Option<f32>) -> CommandResult<f32> {
    let value = episode_sort.unwrap_or(0.0);
    if !value.is_finite() || value < 0.0 || value > 100_000.0 {
        return Err("章节编号必须是非负有效数字".to_string());
    }
    Ok(if value == 0.0 { 0.0 } else { value })
}

fn validate_watch_url(url: &str) -> CommandResult<String> {
    let url = url.trim();
    if url.is_empty() || url.len() > 4096 {
        return Err("观看链接长度无效".to_string());
    }
    let parsed = Url::parse(url).map_err(|_| "观看链接不是有效的 URL".to_string())?;
    if parsed.scheme() != "https" || parsed.host_str().is_none() {
        return Err("观看链接必须使用 HTTPS".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("观看链接不能包含账号或密码".to_string());
    }
    Ok(url.to_string())
}

fn encode_query(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::new();
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(*byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    encoded
}

fn watch_search_url(provider: &str, query: &str) -> CommandResult<String> {
    let query = query.trim();
    if query.is_empty() || query.len() > 200 {
        return Err("搜索关键词长度无效".to_string());
    }
    let encoded = encode_query(query);
    match provider {
        "bilibili" => Ok(format!("https://search.bilibili.com/all?keyword={encoded}")),
        "youku" => Ok(format!("https://so.youku.com/search_video/q_{encoded}")),
        "iqiyi" => Ok(format!("https://so.iqiyi.com/so/q_{encoded}")),
        "tencent" => Ok(format!("https://v.qq.com/x/search/?q={encoded}")),
        _ => Err("不支持的正版视频平台".to_string()),
    }
}

#[tauri::command]
pub fn app_info(state: tauri::State<'_, Mutex<DesktopState>>) -> CommandResult<AppInfo> {
    let state = lock_state(&state)?;
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        roots: path_strings(&state.roots),
        status: state.status.clone(),
        db_path: display_path(&state.db_path),
        auth_error: state.auth_center.startup_error("bangumi"),
    })
}

#[tauri::command]
pub async fn bootstrap(state: tauri::State<'_, Mutex<DesktopState>>) -> CommandResult<Bootstrap> {
    let (info, db_path) = {
        let state = lock_state(&state)?;
        let info = AppInfo {
            version: env!("CARGO_PKG_VERSION"),
            roots: path_strings(&state.roots),
            status: state.status.clone(),
            db_path: display_path(&state.db_path),
            auth_error: state.auth_center.startup_error("bangumi"),
        };
        (info, state.db_path.clone())
    };

    let (items, last_scan) = tauri::async_runtime::spawn_blocking(move || {
        let db = Db::open(&db_path).map_err(err)?;
        let items = read_items(&db).map_err(err)?;
        let last_scan = db.last_scan().map_err(err)?;
        Ok::<_, String>((items, last_scan))
    })
    .await
    .map_err(|error| format!("读取收藏失败: {error}"))??;

    Ok(Bootstrap {
        info,
        items,
        last_scan,
        kinds: kind_options(),
        statuses: status_options(),
    })
}

#[tauri::command]
pub async fn scan_library(
    state: tauri::State<'_, Mutex<DesktopState>>,
) -> CommandResult<ScanResult> {
    let db_path = lock_state(&state)?.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut db = Db::open(&db_path).map_err(err)?;
        let roots = db.roots().map_err(err)?;
        if roots.is_empty() {
            return Err("还没有收藏目录，请先添加一个目录".to_string());
        }
        let (count, files, errors) = crate::scan_and_save(&mut db, &roots).map_err(err)?;
        let items = read_items(&db).map_err(err)?;
        let last_scan = db.last_scan().map_err(err)?;
        Ok(ScanResult {
            message: crate::summary("扫描完成", count, files, errors),
            items,
            roots: path_strings(&roots),
            last_scan,
        })
    })
    .await
    .map_err(|error| format!("扫描任务失败: {error}"))?
}

#[tauri::command]
pub async fn add_root(
    state: tauri::State<'_, Mutex<DesktopState>>,
    path: String,
) -> CommandResult<Vec<String>> {
    let path = path.trim().trim_matches('"');
    if path.is_empty() {
        return Err("目录路径不能为空".to_string());
    }
    let path = PathBuf::from(path);
    if !path.is_dir() {
        return Err(format!("目录不存在或不是文件夹: {}", path.display()));
    }
    let path = path.canonicalize().map_err(err)?;
    let db_path = lock_state(&state)?.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let db = Db::open(&db_path).map_err(err)?;
        db.add_root(&path).map_err(err)?;
        Ok::<_, String>(path_strings(&db.roots().map_err(err)?))
    })
    .await
    .map_err(|error| format!("添加目录失败: {error}"))?
}

#[tauri::command]
pub async fn remove_root(
    state: tauri::State<'_, Mutex<DesktopState>>,
    path: String,
) -> CommandResult<Vec<String>> {
    let db_path = lock_state(&state)?.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let db = Db::open(&db_path).map_err(err)?;
        db.remove_root(Path::new(&path)).map_err(err)?;
        Ok::<_, String>(path_strings(&db.roots().map_err(err)?))
    })
    .await
    .map_err(|error| format!("移除目录失败: {error}"))?
}

#[tauri::command]
pub async fn set_rating(
    state: tauri::State<'_, Mutex<DesktopState>>,
    path: String,
    rating: f32,
) -> CommandResult<()> {
    if !rating.is_finite() || !(0.0..=10.0).contains(&rating) {
        return Err("评分必须在 0 到 10 之间".to_string());
    }
    let db_path = lock_state(&state)?.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let db = Db::open(&db_path).map_err(err)?;
        if db.set_rating(Path::new(&path), rating).map_err(err)? == 0 {
            return Err("收藏条目已不存在".to_string());
        }
        Ok(())
    })
    .await
    .map_err(|error| format!("保存评分失败: {error}"))?
}

#[tauri::command]
pub async fn set_tracking(
    state: tauri::State<'_, Mutex<DesktopState>>,
    path: String,
    status: String,
    progress: u32,
    watched_episodes: Vec<u32>,
) -> CommandResult<()> {
    let status = parse_status(&status)?;
    let db_path = lock_state(&state)?.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let db = Db::open(&db_path).map_err(err)?;
        if db
            .set_tracking(
                Path::new(&path),
                status,
                progress,
                &normalize_watched(watched_episodes, 100_000),
            )
            .map_err(err)?
            == 0
        {
            return Err("收藏条目已不存在".to_string());
        }
        Ok(())
    })
    .await
    .map_err(|error| format!("保存进度失败: {error}"))?
}

#[tauri::command]
pub async fn set_watched(
    state: tauri::State<'_, Mutex<DesktopState>>,
    path: String,
    watched_episodes: Vec<u32>,
    total: u32,
) -> CommandResult<ItemDto> {
    let db_path = lock_state(&state)?.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let db = Db::open(&db_path).map_err(err)?;
        let item = find_item(&db, &path)?;
        let watched = normalize_watched(watched_episodes, total);
        let progress = watched.len() as u32;
        if db
            .set_tracking(Path::new(&path), item.status, progress, &watched)
            .map_err(err)?
            == 0
        {
            return Err("收藏条目已不存在".to_string());
        }
        let item = find_item(&db, &path)?;
        let meta = db.metadata_all().map_err(err)?.remove(&item.path);
        Ok(ItemDto::new(&item, meta.as_ref()))
    })
    .await
    .map_err(|error| format!("保存单集进度失败: {error}"))?
}

#[tauri::command]
pub async fn match_local(
    state: tauri::State<'_, Mutex<DesktopState>>,
    path: String,
    subject_id: Option<u64>,
) -> CommandResult<ItemDto> {
    let (db_path, client) = {
        let state = lock_state(&state)?;
        (state.db_path.clone(), state.bangumi.clone())
    };
    tauri::async_runtime::spawn_blocking(move || {
        let db = Db::open(&db_path).map_err(err)?;
        let item = find_item(&db, &path)?;
        let meta = match subject_id {
            Some(id) if id > 0 => client.subject(id).map_err(err)?,
            _ => client.lookup(&item).map_err(err)?,
        };
        db.set_metadata(Path::new(&path), &meta).map_err(err)?;
        Ok(ItemDto::new(&item, Some(&meta)))
    })
    .await
    .map_err(|error| format!("匹配 Bangumi 失败: {error}"))?
}

#[tauri::command]
pub async fn unbind_local(
    state: tauri::State<'_, Mutex<DesktopState>>,
    path: String,
) -> CommandResult<ItemDto> {
    let db_path = lock_state(&state)?.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let db = Db::open(&db_path).map_err(err)?;
        db.delete_metadata(Path::new(&path)).map_err(err)?;
        let item = find_item(&db, &path)?;
        Ok(ItemDto::new(&item, None))
    })
    .await
    .map_err(|error| format!("解除匹配失败: {error}"))?
}

#[tauri::command]
pub async fn auth_overview(
    state: tauri::State<'_, Mutex<DesktopState>>,
) -> CommandResult<Vec<ModuleAuthStatus>> {
    let auth_center = lock_state(&state)?.auth_center.clone();
    tauri::async_runtime::spawn_blocking(move || Ok(auth_center.overview()))
        .await
        .map_err(|error| format!("读取账号中心失败: {error}"))?
}

#[tauri::command]
pub async fn auth_provider_status(
    state: tauri::State<'_, Mutex<DesktopState>>,
    provider: String,
) -> CommandResult<ModuleAuthStatus> {
    let auth_center = lock_state(&state)?.auth_center.clone();
    tauri::async_runtime::spawn_blocking(move || auth_center.status(&provider).map_err(err))
        .await
        .map_err(|error| format!("读取模块登录状态失败: {error}"))?
}

#[tauri::command]
pub async fn auth_logout(
    state: tauri::State<'_, Mutex<DesktopState>>,
    provider: String,
) -> CommandResult<ModuleAuthStatus> {
    let auth_center = lock_state(&state)?.auth_center.clone();
    tauri::async_runtime::spawn_blocking(move || auth_center.logout(&provider).map_err(err))
        .await
        .map_err(|error| format!("退出模块登录失败: {error}"))?
}

#[tauri::command]
pub async fn save_access_token(
    state: tauri::State<'_, Mutex<DesktopState>>,
    token: String,
) -> CommandResult<ModuleAuthStatus> {
    let token = auth::normalize_token(&token)
        .map_err(err)?
        .ok_or_else(|| "请输入 Bangumi 个人访问令牌".to_string())?;
    let client = lock_state(&state)?.bangumi.clone();
    let token_to_verify = token.clone();
    let user = tauri::async_runtime::spawn_blocking(move || client.verify_token(&token_to_verify))
        .await
        .map_err(|error| format!("验证登录令牌失败: {error}"))?
        .map_err(err)?;
    auth::save_token(&token).map_err(err)?;
    let state = lock_state(&state)?;
    state.bangumi.set_access_token(Some(token));
    state.bangumi.mark_auth_verified();
    Ok(ModuleAuthStatus::connected(
        "bangumi",
        AuthUser::from(&user),
        state.bangumi.auth_checked_at(),
    ))
}

#[tauri::command]
pub fn login_qr_code() -> CommandResult<String> {
    let code =
        qrcode::QrCode::new(LOGIN_URL).map_err(|error| format!("生成登录二维码失败: {error}"))?;
    let svg = code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(240, 240)
        .build();
    let encoded = base64::engine::general_purpose::STANDARD.encode(svg.as_bytes());
    Ok(format!("data:image/svg+xml;base64,{encoded}"))
}

#[tauri::command]
pub async fn open_login_page() -> CommandResult<()> {
    tauri::async_runtime::spawn_blocking(|| {
        open::that(LOGIN_URL).map_err(|error| format!("打开 Bangumi 登录页面失败: {error}"))
    })
    .await
    .map_err(|error| format!("打开网页任务失败: {error}"))?
}

#[tauri::command]
pub async fn open_access_token_page() -> CommandResult<()> {
    tauri::async_runtime::spawn_blocking(|| {
        open::that(ACCESS_TOKEN_URL).map_err(|error| format!("打开 Bangumi 令牌页面失败: {error}"))
    })
    .await
    .map_err(|error| format!("打开网页任务失败: {error}"))?
}

#[tauri::command]
pub async fn online_search(
    state: tauri::State<'_, Mutex<DesktopState>>,
    keyword: String,
    subject_type: Option<u8>,
    offset: u32,
    sort: Option<String>,
) -> CommandResult<SearchPage> {
    if subject_type.is_some_and(|kind| ![1, 2, 3, 4, 6].contains(&kind)) {
        return Err("不支持的 Bangumi 条目类型".to_string());
    }
    let sort = sort.unwrap_or_else(|| "rank".to_string());
    if !matches!(sort.as_str(), "rank" | "date") {
        return Err("不支持的 Bangumi 排序方式".to_string());
    }
    let client = lock_state(&state)?.bangumi.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let keyword = keyword.trim();
        if keyword.is_empty() {
            let kind = subject_type.ok_or_else(|| "请选择浏览分类".to_string())?;
            client.browse_sorted(kind, &sort, offset).map_err(err)
        } else {
            client.search(keyword, subject_type, offset).map_err(err)
        }
    })
    .await
    .map_err(|error| format!("在线请求失败: {error}"))?
}

#[tauri::command]
pub async fn bangumi_collections(
    state: tauri::State<'_, Mutex<DesktopState>>,
    subject_type: u8,
    collection_type: Option<u8>,
    offset: u32,
    limit: u32,
) -> CommandResult<CollectionPage> {
    let client = lock_state(&state)?.bangumi.clone();
    tauri::async_runtime::spawn_blocking(move || {
        client
            .collections(subject_type, collection_type, offset, limit)
            .map_err(err)
    })
    .await
    .map_err(|error| format!("读取 Bangumi 收藏失败: {error}"))?
}

#[tauri::command]
pub async fn asmr_login(
    state: tauri::State<'_, Mutex<DesktopState>>,
    name: String,
    password: String,
) -> CommandResult<ModuleAuthStatus> {
    let name = name.trim();
    if name.is_empty() || name.len() > 160 || password.is_empty() || password.len() > 1024 {
        return Err("请输入有效的 ASMR 账号和密码".to_string());
    }
    let client = lock_state(&state)?.asmr.clone();
    let name = name.to_string();
    let login_client = client.clone();
    let auth = tauri::async_runtime::spawn_blocking(move || login_client.login(&name, &password))
        .await
        .map_err(|error| format!("ASMR 登录任务失败: {error}"))?
        .map_err(err)?;
    let token = auth
        .token
        .clone()
        .ok_or_else(|| "ASMR 登录响应缺少令牌".to_string())?;
    if let Err(error) = auth::save_asmr_token(&token) {
        client.clear_token();
        return Err(format!("{error}"));
    }
    Ok(ModuleAuthStatus::connected(
        "asmr",
        AuthUser::from(&auth.user),
        None,
    ))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn asmr_browse(
    state: tauri::State<'_, Mutex<DesktopState>>,
    keyword: String,
    page: u32,
    page_size: u32,
    order: String,
    sort: String,
    subtitle: u8,
    refresh: bool,
) -> CommandResult<AsmrBrowseResult> {
    let keyword = keyword.trim();
    if keyword.len() > 200 {
        return Err("ASMR 搜索关键词过长".to_string());
    }
    if !(1..=10_000).contains(&page) || !(1..=100).contains(&page_size) {
        return Err("ASMR 分页参数无效".to_string());
    }
    if !matches!(
        order.as_str(),
        "create_date" | "release" | "dl_count" | "rate"
    ) {
        return Err("不支持的 ASMR 排序字段".to_string());
    }
    if !matches!(sort.as_str(), "asc" | "desc") || subtitle > 1 {
        return Err("不支持的 ASMR 筛选参数".to_string());
    }
    let client = lock_state(&state)?.asmr.clone();
    let mut query = if keyword.is_empty() {
        asmr::AsmrQuery::default()
    } else {
        asmr::AsmrQuery::search(keyword)
    };
    query.page = page;
    query.order = order;
    query.sort = sort;
    query.page_size = page_size;
    query.subtitle = subtitle;
    tauri::async_runtime::spawn_blocking(move || {
        let result = client.browse_with_refresh(&query, refresh).map_err(err)?;
        Ok(AsmrBrowseResult {
            total: result.total(),
            page: result.pagination.current_page,
            page_size: result.pagination.page_size,
            items: result.works,
        })
    })
    .await
    .map_err(|error| format!("ASMR 浏览任务失败: {error}"))?
}

#[tauri::command]
pub async fn asmr_detail(
    state: tauri::State<'_, Mutex<DesktopState>>,
    work_id: String,
    refresh: bool,
) -> CommandResult<asmr::AsmrDetail> {
    let work_id = work_id.trim();
    if work_id.is_empty() || work_id.len() > 160 {
        return Err("ASMR 作品 ID 无效".to_string());
    }
    let client = lock_state(&state)?.asmr.clone();
    let work_id = work_id.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let detail = if refresh {
            client.refresh_detail(&work_id).map_err(err)?
        } else {
            client.detail(&work_id).map_err(err)?
        };
        Ok(detail)
    })
    .await
    .map_err(|error| format!("读取 ASMR 作品失败: {error}"))?
}

#[tauri::command]
pub async fn asmr_play(
    state: tauri::State<'_, Mutex<DesktopState>>,
    work_id: String,
    track_path: String,
) -> CommandResult<AsmrPlayback> {
    let work_id = work_id.trim();
    let track_path = track_path.trim();
    if work_id.is_empty() || work_id.len() > 160 || track_path.is_empty() || track_path.len() > 2048
    {
        return Err("ASMR 音轨参数无效".to_string());
    }
    let (client, server) = {
        let state = lock_state(&state)?;
        (state.asmr.clone(), state.media_server.clone())
    };
    let work_id = work_id.to_string();
    let track_path = track_path.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let playback = client.play(&track_path, &work_id).map_err(err)?;
        let token = server.register(&playback.path).map_err(err)?;
        Ok(AsmrPlayback {
            url: server.url(&token),
            cached: true,
        })
    })
    .await
    .map_err(|error| format!("准备 ASMR 音轨失败: {error}"))?
}

#[tauri::command]
pub async fn asmr_subtitle(
    state: tauri::State<'_, Mutex<DesktopState>>,
    work_id: String,
    track_path: String,
    refresh: bool,
) -> CommandResult<AsmrSubtitle> {
    let work_id = work_id.trim();
    let track_path = track_path.trim();
    if work_id.is_empty() || work_id.len() > 160 || track_path.is_empty() || track_path.len() > 2048
    {
        return Err("ASMR 字幕参数无效".to_string());
    }
    let client = lock_state(&state)?.asmr.clone();
    let work_id = work_id.to_string();
    let track_path = track_path.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let subtitle = client
            .subtitle_with_refresh(&track_path, &work_id, refresh)
            .map_err(err)?;
        let bytes = std::fs::read(&subtitle.path).map_err(err)?;
        let content = if bytes.starts_with(&[0xff, 0xfe]) {
            if (bytes.len() - 2) % 2 != 0 {
                return Err("ASMR UTF-16 字幕数据不完整".to_string());
            }
            let units: Vec<u16> = bytes[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16(&units).map_err(err)?
        } else if bytes.starts_with(&[0xfe, 0xff]) {
            if (bytes.len() - 2) % 2 != 0 {
                return Err("ASMR UTF-16 字幕数据不完整".to_string());
            }
            let units: Vec<u16> = bytes[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16(&units).map_err(err)?
        } else {
            String::from_utf8(bytes).map_err(|_| "ASMR 字幕不是有效的 UTF-8 文本".to_string())?
        };
        let parsed = Subtitle::parse(&content, &subtitle.path.to_string_lossy()).map_err(err)?;
        Ok(AsmrSubtitle {
            cues: parsed.cues,
            language: parsed.language,
            path: subtitle.track.path.clone(),
        })
    })
    .await
    .map_err(|error| format!("加载 ASMR 字幕失败: {error}"))?
}

#[tauri::command]
pub async fn asmr_translate(
    state: tauri::State<'_, Mutex<DesktopState>>,
    texts: Vec<String>,
    target_language: String,
    refresh: bool,
) -> CommandResult<crate::translation::TranslationResult> {
    let translator = lock_state(&state)?.translator.clone();
    tauri::async_runtime::spawn_blocking(move || {
        translator
            .translate_with_refresh(&texts, &target_language, refresh)
            .map_err(err)
    })
    .await
    .map_err(|error| format!("字幕翻译任务失败: {error}"))?
}

#[tauri::command]
pub async fn comic_ranking(
    state: tauri::State<'_, Mutex<DesktopState>>,
    kind: String,
    tab: String,
    period: u32,
    refresh: bool,
) -> CommandResult<comic::ComicRanking> {
    if !matches!(kind.as_str(), "week" | "month") {
        return Err("不支持的 18comic 榜单".to_string());
    }
    if !matches!(tab.as_str(), "manga" | "hanman" | "another") {
        return Err("不支持的 18comic 榜单分类".to_string());
    }
    let client = lock_state(&state)?.comic.clone();
    tauri::async_runtime::spawn_blocking(move || {
        client.ranking(&kind, &tab, period, refresh).map_err(err)
    })
    .await
    .map_err(|error| format!("读取 18comic 榜单失败: {error}"))?
}

#[tauri::command]
pub async fn comic_search(
    state: tauri::State<'_, Mutex<DesktopState>>,
    keyword: String,
    page: u32,
    refresh: bool,
) -> CommandResult<comic::ComicList> {
    let keyword = keyword.trim();
    if keyword.is_empty() || keyword.len() > 160 {
        return Err("请输入有效的 18comic 搜索关键词".to_string());
    }
    if !(1..=2000).contains(&page) {
        return Err("18comic 搜索页码无效".to_string());
    }
    let client = lock_state(&state)?.comic.clone();
    let keyword = keyword.to_string();
    tauri::async_runtime::spawn_blocking(move || client.search(&keyword, page, refresh).map_err(err))
        .await
        .map_err(|error| format!("18comic 搜索失败: {error}"))?
}

#[tauri::command]
pub async fn comic_detail(
    state: tauri::State<'_, Mutex<DesktopState>>,
    album_id: String,
    refresh: bool,
) -> CommandResult<comic::ComicAlbum> {
    let album_id = album_id.trim();
    if album_id.is_empty() || album_id.len() > 64 {
        return Err("18comic 作品 ID 无效".to_string());
    }
    let client = lock_state(&state)?.comic.clone();
    let album_id = album_id.to_string();
    tauri::async_runtime::spawn_blocking(move || client.album(&album_id, refresh).map_err(err))
        .await
        .map_err(|error| format!("读取 18comic 作品失败: {error}"))?
}

#[tauri::command]
pub async fn comic_chapter(
    state: tauri::State<'_, Mutex<DesktopState>>,
    chapter_id: String,
    refresh: bool,
) -> CommandResult<comic::ComicChapter> {
    let chapter_id = chapter_id.trim();
    if chapter_id.is_empty() || chapter_id.len() > 64 {
        return Err("18comic 章节 ID 无效".to_string());
    }
    let client = lock_state(&state)?.comic.clone();
    let chapter_id = chapter_id.to_string();
    tauri::async_runtime::spawn_blocking(move || client.chapter(&chapter_id, refresh).map_err(err))
        .await
        .map_err(|error| format!("读取 18comic 章节失败: {error}"))?
}

#[tauri::command]
pub async fn comic_page(
    state: tauri::State<'_, Mutex<DesktopState>>,
    chapter_id: String,
    index: usize,
    refresh: bool,
) -> CommandResult<comic::ComicPage> {
    let chapter_id = chapter_id.trim();
    if chapter_id.is_empty() || chapter_id.len() > 64 || index > 10_000 {
        return Err("18comic 页码参数无效".to_string());
    }
    let (client, server) = {
        let state = lock_state(&state)?;
        (state.comic.clone(), state.media_server.clone())
    };
    let chapter_id = chapter_id.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let path = client
            .page(&chapter_id, index, refresh)
            .map_err(err)?;
        let token = server.register(&path).map_err(err)?;
        Ok(comic::ComicPage {
            index,
            url: server.url(&token),
            cached: true,
        })
    })
    .await
    .map_err(|error| format!("缓存 18comic 图片失败: {error}"))?
}

#[tauri::command]
pub async fn comic_cache_chapter(
    state: tauri::State<'_, Mutex<DesktopState>>,
    chapter_id: String,
) -> CommandResult<comic::ComicCacheReport> {
    let chapter_id = chapter_id.trim();
    if chapter_id.is_empty() || chapter_id.len() > 64 {
        return Err("18comic 章节 ID 无效".to_string());
    }
    let client = lock_state(&state)?.comic.clone();
    let chapter_id = chapter_id.to_string();
    tauri::async_runtime::spawn_blocking(move || client.cache_chapter(&chapter_id).map_err(err))
        .await
        .map_err(|error| format!("缓存 18comic 章节失败: {error}"))?
}

#[tauri::command]
pub async fn comic_login(
    state: tauri::State<'_, Mutex<DesktopState>>,
    username: String,
    password: String,
) -> CommandResult<ModuleAuthStatus> {
    let username = username.trim();
    if username.is_empty() || username.len() > 160 || password.is_empty() || password.len() > 1024
    {
        return Err("请输入有效的 18comic 账号和密码".to_string());
    }
    let client = lock_state(&state)?.comic.clone();
    let username = username.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let session = client.login(&username, &password).map_err(err)?;
        let stored = session.to_stored().map_err(err)?;
        if let Err(error) = auth::save_comic_session(&stored) {
            client.clear_session();
            return Err(error.to_string());
        }
        Ok(ModuleAuthStatus::connected(
            "comic",
            AuthUser {
                id: session.uid.clone(),
                username: session.username.clone(),
                nickname: if session.nickname.is_empty() {
                    session.username.clone()
                } else {
                    session.nickname.clone()
                },
                avatar: String::new(),
            },
            None,
        ))
    })
    .await
    .map_err(|error| format!("18comic 登录任务失败: {error}"))?
}

#[tauri::command]
pub async fn comic_checkin(
    state: tauri::State<'_, Mutex<DesktopState>>,
) -> CommandResult<comic::ComicCheckin> {
    let client = lock_state(&state)?.comic.clone();
    tauri::async_runtime::spawn_blocking(move || client.check_in().map_err(err))
        .await
        .map_err(|error| format!("18comic 签到任务失败: {error}"))?
}

#[tauri::command]
pub fn comic_config(
    state: tauri::State<'_, Mutex<DesktopState>>,
) -> CommandResult<comic::ComicConfig> {
    Ok(lock_state(&state)?.comic.config())
}

#[tauri::command]
pub fn comic_save_config(
    state: tauri::State<'_, Mutex<DesktopState>>,
    mirror: String,
    api_hosts: Vec<String>,
) -> CommandResult<comic::ComicConfig> {
    if mirror.len() > 512 || api_hosts.len() > 32 || api_hosts.iter().any(|host| host.len() > 512)
    {
        return Err("18comic 线路配置无效".to_string());
    }
    let client = lock_state(&state)?.comic.clone();
    client.save_config(&mirror, &api_hosts).map_err(err)
}

#[tauri::command]
pub async fn subject_detail(
    state: tauri::State<'_, Mutex<DesktopState>>,
    id: u64,
) -> CommandResult<SubjectDetail> {
    if id == 0 {
        return Err("Bangumi ID 必须大于 0".to_string());
    }
    let client = lock_state(&state)?.bangumi.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let meta = client.subject(id).map_err(err)?;
        let (episodes, episode_error) = match client.episodes(id) {
            Ok(episodes) => (episodes, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        Ok(SubjectDetail {
            meta,
            episodes,
            episode_error,
        })
    })
    .await
    .map_err(|error| format!("读取 Bangumi 详情失败: {error}"))?
}

#[tauri::command]
pub fn watch_links(
    state: tauri::State<'_, Mutex<DesktopState>>,
    subject_id: u64,
) -> CommandResult<Vec<WatchLink>> {
    validate_subject_id(subject_id)?;
    let state = lock_state(&state)?;
    let db = Db::open(&state.db_path).map_err(err)?;
    db.watch_links(subject_id).map_err(err)
}

#[tauri::command]
pub fn save_watch_link(
    state: tauri::State<'_, Mutex<DesktopState>>,
    subject_id: u64,
    episode_id: Option<u64>,
    episode_sort: Option<f32>,
    label: String,
    url: String,
    kind: String,
) -> CommandResult<WatchLink> {
    validate_subject_id(subject_id)?;
    let episode_id = validate_episode_id(episode_id)?;
    let episode_sort = validate_episode_sort(episode_sort)?;
    let label = label.trim();
    if label.is_empty() || label.len() > 120 {
        return Err("观看链接名称长度无效".to_string());
    }
    if !matches!(kind.as_str(), "video" | "hls" | "page") {
        return Err("观看链接类型无效".to_string());
    }
    let url = validate_watch_url(&url)?;
    let state = lock_state(&state)?;
    let db = Db::open(&state.db_path).map_err(err)?;
    db.save_watch_link(subject_id, episode_id, episode_sort, label, &url, &kind)
        .map_err(err)
}

#[tauri::command]
pub fn delete_watch_link(
    state: tauri::State<'_, Mutex<DesktopState>>,
    subject_id: u64,
    id: i64,
) -> CommandResult<bool> {
    validate_subject_id(subject_id)?;
    if id <= 0 {
        return Err("观看链接 ID 无效".to_string());
    }
    let state = lock_state(&state)?;
    let db = Db::open(&state.db_path).map_err(err)?;
    db.delete_watch_link(subject_id, id).map_err(err)
}

#[tauri::command]
pub async fn open_watch_url(url: String) -> CommandResult<()> {
    let url = validate_watch_url(&url)?;
    tauri::async_runtime::spawn_blocking(move || {
        open::that(url).map_err(|error| format!("打开观看链接失败: {error}"))
    })
    .await
    .map_err(|error| format!("打开网页任务失败: {error}"))?
}

#[tauri::command]
pub async fn open_watch_search(provider: String, query: String) -> CommandResult<()> {
    let url = watch_search_url(&provider, &query)?;
    tauri::async_runtime::spawn_blocking(move || {
        open::that(url).map_err(|error| format!("打开正版平台搜索失败: {error}"))
    })
    .await
    .map_err(|error| format!("打开网页任务失败: {error}"))?
}

#[tauri::command]
pub async fn calendar(
    state: tauri::State<'_, Mutex<DesktopState>>,
) -> CommandResult<Vec<CalendarDay>> {
    let client = lock_state(&state)?.bangumi.clone();
    tauri::async_runtime::spawn_blocking(move || client.calendar().map_err(err))
        .await
        .map_err(|error| format!("读取放送日历失败: {error}"))?
}

#[tauri::command]
pub async fn cover(
    state: tauri::State<'_, Mutex<DesktopState>>,
    url: String,
) -> CommandResult<String> {
    let parsed = reqwest::Url::parse(&url).map_err(|_| "封面地址无效".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("封面地址必须使用 HTTP 或 HTTPS".to_string());
    }
    let (db_path, client, comic, media_server) = {
        let state = lock_state(&state)?;
        (
            state.db_path.clone(),
            state.covers.clone(),
            state.comic.clone(),
            state.media_server.clone(),
        )
    };
    tauri::async_runtime::spawn_blocking(move || {
        if comic::is_cover_url(&url) {
            let path = comic.cover_file(&url)?;
            let token = media_server.register(&path).map_err(err)?;
            return Ok(media_server.url(&token));
        }
        let cache_dir = db_path
            .parent()
            .map(|dir| dir.join("covers"))
            .unwrap_or_else(|| PathBuf::from("covers"));
        crate::cover::cover_data_url(&client, &cache_dir, &url)
    })
    .await
    .map_err(|error| format!("封面任务失败: {error}"))?
}

#[tauri::command]
pub async fn open_path(path: String) -> CommandResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = PathBuf::from(path);
        if !path.exists() {
            return Err(format!("路径不存在: {}", path.display()));
        }
        open::that(path).map_err(|error| format!("打开失败: {error}"))
    })
    .await
    .map_err(|error| format!("打开任务失败: {error}"))?
}

#[tauri::command]
pub async fn open_subject(id: u64) -> CommandResult<()> {
    if id == 0 {
        return Err("Bangumi ID 必须大于 0".to_string());
    }
    tauri::async_runtime::spawn_blocking(move || {
        open::that(format!("https://bgm.tv/subject/{id}"))
            .map_err(|error| format!("打开网页失败: {error}"))
    })
    .await
    .map_err(|error| format!("打开任务失败: {error}"))?
}

pub fn run(
    db_path: PathBuf,
    roots: Vec<PathBuf>,
    proxy: Option<String>,
    status: Option<String>,
) -> Result<()> {
    let (access_token, auth_error) = match auth::load_token() {
        Ok(token) => (token, None),
        Err(error) => (None, Some(error.to_string())),
    };
    let bangumi = Arc::new(Client::with_cache(proxy.as_deref(), &db_path)?);
    bangumi.set_access_token(access_token);
    let mut cover_builder = HttpClient::builder()
        .user_agent(concat!("moe-koo-rs/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30));
    if let Some(proxy) = proxy.as_deref() {
        cover_builder = cover_builder.proxy(reqwest::Proxy::all(proxy)?);
    }
    let covers = Arc::new(cover_builder.build().context("初始化封面下载客户端失败")?);
    let data_dir = db_path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let asmr = Arc::new(asmr::Client::new(proxy.as_deref(), &data_dir)?);
    let comic = Arc::new(comic::Client::new(proxy.as_deref(), &data_dir)?);
    let comic_auth_error: Option<String> = match auth::load_comic_session() {
        Ok(Some(stored)) => match comic::ComicSession::from_stored(&stored) {
            Ok(session) => {
                comic.set_session(Some(session));
                None
            }
            Err(error) => Some(error.to_string()),
        },
        Ok(None) => None,
        Err(error) => Some(error.to_string()),
    };
    let media_server = Arc::new(MediaServer::start_with_roots(&[
        asmr.cache_dir().join("media"),
        data_dir.join("comic").join("media"),
        data_dir.join("comic").join("covers"),
    ])?);
    let (asmr_token, asmr_auth_error) = match auth::load_asmr_token() {
        Ok(token) => (token, None),
        Err(error) => (None, Some(error.to_string())),
    };
    asmr.load_token(asmr_token.as_deref())?;
    let translator = Arc::new(Translator::new(proxy.as_deref(), asmr.cache_dir())?);
    let auth_center = Arc::new(AuthCenter::new(
        bangumi.clone(),
        asmr.clone(),
        comic.clone(),
        auth_error,
        asmr_auth_error,
        comic_auth_error,
    ));

    tauri::Builder::default()
        .manage(Mutex::new(DesktopState {
            db_path,
            roots,
            status,
            bangumi,
            covers,
            asmr,
            comic,
            auth_center,
            media_server,
            translator,
        }))
        .invoke_handler(tauri::generate_handler![
            app_info,
            bootstrap,
            scan_library,
            add_root,
            remove_root,
            set_rating,
            set_tracking,
            set_watched,
            match_local,
            unbind_local,
            auth_overview,
            auth_provider_status,
            auth_logout,
            save_access_token,
            login_qr_code,
            open_login_page,
            open_access_token_page,
            online_search,
            bangumi_collections,
            asmr_login,
            asmr_browse,
            asmr_detail,
            asmr_play,
            asmr_subtitle,
            asmr_translate,
            comic_ranking,
            comic_search,
            comic_detail,
            comic_chapter,
            comic_page,
            comic_cache_chapter,
            comic_login,
            comic_checkin,
            comic_config,
            comic_save_config,
            subject_detail,
            watch_links,
            save_watch_link,
            delete_watch_link,
            open_watch_url,
            open_watch_search,
            calendar,
            cover,
            open_path,
            open_subject
        ])
        .run(tauri::generate_context!())
        .context("启动 MoeKoo RS 桌面窗口失败")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_qr_code_is_an_svg_data_url() {
        let data_url = login_qr_code().unwrap();
        let encoded = data_url.strip_prefix("data:image/svg+xml;base64,").unwrap();
        let svg = String::from_utf8(
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .unwrap(),
        )
        .unwrap();
        assert!(svg.contains("<svg"));
        assert!(svg.contains("viewBox"));
    }

    #[test]
    fn watched_episodes_are_sorted_clamped_and_unique() {
        assert_eq!(normalize_watched(vec![5, 2, 5, 0, 9, 1], 6), vec![1, 2, 5]);
    }

    #[test]
    fn tracking_status_requires_a_known_value() {
        assert_eq!(parse_status("doing").unwrap(), WatchStatus::Doing);
        assert!(parse_status("unknown").is_err());
    }

    #[test]
    fn watch_urls_require_https_without_credentials() {
        assert_eq!(
            validate_watch_url(" https://media.example.com/ep01.mp4 ").unwrap(),
            "https://media.example.com/ep01.mp4"
        );
        for invalid in [
            "http://media.example.com/ep01.mp4",
            "file:///D:/ep01.mp4",
            "javascript:alert(1)",
            "https://user:password@media.example.com/ep01.mp4",
            "not a url",
        ] {
            assert!(validate_watch_url(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn watch_episode_ids_allow_general_episodes_and_reject_overflow() {
        assert_eq!(validate_episode_id(None).unwrap(), 0);
        assert_eq!(validate_episode_id(Some(91_001)).unwrap(), 91_001);
        assert!(validate_episode_id(Some(i64::MAX as u64 + 1)).is_err());
    }

    #[test]
    fn watch_episode_sorts_allow_general_fractional_and_special_episodes() {
        assert_eq!(validate_episode_sort(None).unwrap(), 0.0);
        assert_eq!(validate_episode_sort(Some(1.0)).unwrap(), 1.0);
        assert_eq!(validate_episode_sort(Some(13.5)).unwrap(), 13.5);
        for invalid in [
            Some(-1.0),
            Some(f32::NAN),
            Some(f32::INFINITY),
            Some(100_001.0),
        ] {
            assert!(validate_episode_sort(invalid).is_err());
        }
    }

    #[test]
    fn official_watch_searches_encode_titles_and_reject_unknown_providers() {
        assert_eq!(
            watch_search_url("bilibili", "葬送的芙莉莲").unwrap(),
            "https://search.bilibili.com/all?keyword=%E8%91%AC%E9%80%81%E7%9A%84%E8%8A%99%E8%8E%89%E8%8E%B2"
        );
        assert_eq!(
            watch_search_url("tencent", "Frieren S01E01").unwrap(),
            "https://v.qq.com/x/search/?q=Frieren%20S01E01"
        );
        assert!(watch_search_url("unknown", "Frieren").is_err());
        assert!(watch_search_url("bilibili", "").is_err());
    }

    #[test]
    fn watch_subject_ids_must_fit_sqlite() {
        assert!(validate_subject_id(400_602).is_ok());
        assert!(validate_subject_id(0).is_err());
        assert!(validate_subject_id(i64::MAX as u64 + 1).is_err());
    }

    #[test]
    fn item_dto_keeps_legacy_progress_when_episode_list_is_empty() {
        let item = Item {
            path: PathBuf::from("show"),
            title: "Show".to_string(),
            kind: Kind::Anime,
            tags: Vec::new(),
            size_mb: 1024,
            files: 12,
            rating: 8.0,
            status: WatchStatus::Doing,
            progress: 3,
            watched_episodes: Vec::new(),
            added: String::new(),
        };
        let dto = ItemDto::new(&item, None);
        assert_eq!(dto.watched_episodes, vec![1, 2, 3]);
        assert_eq!(dto.total_units, 12);
        assert_eq!(dto.unit_label, "集");
    }
}
