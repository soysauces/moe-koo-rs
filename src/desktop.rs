use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use base64::Engine;
use reqwest::blocking::Client as HttpClient;
use serde::Serialize;

use crate::auth;
use crate::bangumi::{BangumiUser, CalendarDay, Client, Episode, Meta, SearchPage};
use crate::db::Db;
use crate::model::{Item, Kind, WatchStatus};

type CommandResult<T> = Result<T, String>;

const ACCESS_TOKEN_URL: &str = "https://next.bgm.tv/demo/access-token";
const LOGIN_URL: &str = "https://next.bgm.tv/demo/login?backTo=%2Fdemo%2Faccess-token";

pub struct DesktopState {
    db_path: PathBuf,
    roots: Vec<PathBuf>,
    status: Option<String>,
    auth_error: Option<String>,
    bangumi: Arc<Client>,
    covers: Arc<HttpClient>,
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
pub struct AuthStatus {
    pub token_stored: bool,
    pub user: Option<BangumiUser>,
    pub error: Option<String>,
    pub checked_at: Option<i64>,
}

impl AuthStatus {
    fn signed_out(error: Option<String>, checked_at: Option<i64>) -> Self {
        Self {
            token_stored: false,
            user: None,
            error,
            checked_at,
        }
    }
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

#[tauri::command]
pub fn app_info(state: tauri::State<'_, Mutex<DesktopState>>) -> CommandResult<AppInfo> {
    let state = lock_state(&state)?;
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        roots: path_strings(&state.roots),
        status: state.status.clone(),
        db_path: display_path(&state.db_path),
        auth_error: state.auth_error.clone(),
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
            auth_error: state.auth_error.clone(),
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
pub async fn auth_status(
    state: tauri::State<'_, Mutex<DesktopState>>,
) -> CommandResult<AuthStatus> {
    let (client, stored_error) = {
        let state = lock_state(&state)?;
        (state.bangumi.clone(), state.auth_error.clone())
    };
    tauri::async_runtime::spawn_blocking(move || {
        if !client.has_access_token() {
            match auth::load_token() {
                Ok(Some(token)) => client.set_access_token(Some(token)),
                Ok(None) => {
                    return Ok(AuthStatus::signed_out(
                        client.auth_error().or(stored_error),
                        client.auth_checked_at(),
                    ));
                }
                Err(error) => {
                    return Ok(AuthStatus::signed_out(
                        Some(error.to_string()),
                        client.auth_checked_at(),
                    ));
                }
            }
        }
        match client.me() {
            Ok(user) => Ok(AuthStatus {
                token_stored: true,
                user: Some(user),
                error: None,
                checked_at: client.auth_checked_at(),
            }),
            Err(error) => {
                let invalidated = !client.has_access_token() && client.auth_error().is_some();
                let (token_stored, message) = if invalidated {
                    match auth::clear_token() {
                        Ok(()) => (false, error.to_string()),
                        Err(clear_error) => (true, format!("{error}；{clear_error}")),
                    }
                } else {
                    (true, error.to_string())
                };
                Ok(AuthStatus {
                    token_stored,
                    user: None,
                    error: Some(message),
                    checked_at: client.auth_checked_at(),
                })
            }
        }
    })
    .await
    .map_err(|error| format!("读取登录状态失败: {error}"))?
}

#[tauri::command]
pub async fn save_access_token(
    state: tauri::State<'_, Mutex<DesktopState>>,
    token: String,
) -> CommandResult<AuthStatus> {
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
    let mut state = lock_state(&state)?;
    state.bangumi.set_access_token(Some(token));
    state.bangumi.mark_auth_verified();
    state.auth_error = None;
    Ok(AuthStatus {
        token_stored: true,
        user: Some(user),
        error: None,
        checked_at: state.bangumi.auth_checked_at(),
    })
}

#[tauri::command]
pub async fn logout(state: tauri::State<'_, Mutex<DesktopState>>) -> CommandResult<AuthStatus> {
    auth::clear_token().map_err(err)?;
    let mut state = lock_state(&state)?;
    state.bangumi.set_access_token(None);
    state.auth_error = None;
    Ok(AuthStatus {
        token_stored: false,
        user: None,
        error: None,
        checked_at: None,
    })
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
    let (db_path, client) = {
        let state = lock_state(&state)?;
        (state.db_path.clone(), state.covers.clone())
    };
    tauri::async_runtime::spawn_blocking(move || {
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
        .user_agent(concat!("bangumi-rs/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30));
    if let Some(proxy) = proxy.as_deref() {
        cover_builder = cover_builder.proxy(reqwest::Proxy::all(proxy)?);
    }
    let covers = Arc::new(cover_builder.build().context("初始化封面下载客户端失败")?);

    tauri::Builder::default()
        .manage(Mutex::new(DesktopState {
            db_path,
            roots,
            status,
            auth_error,
            bangumi,
            covers,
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
            auth_status,
            save_access_token,
            logout,
            login_qr_code,
            open_login_page,
            open_access_token_page,
            online_search,
            subject_detail,
            calendar,
            cover,
            open_path,
            open_subject
        ])
        .run(tauri::generate_context!())
        .context("启动 Bangumi RS 桌面窗口失败")?;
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
