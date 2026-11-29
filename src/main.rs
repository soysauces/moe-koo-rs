#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod api_cache;
mod app;
mod asmr;
mod auth;
mod auth_center;
mod bangumi;
mod comic;
mod cover;
mod db;
mod desktop;
mod media_server;
mod model;
mod scan;
mod subtitle;
mod translation;
mod ui;

use std::collections::HashMap;
use std::io::{self, Stdout};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use crossterm::event::{self, Event, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::app::App;
use crate::bangumi::{Job, JobResult, Meta, Worker};
use crate::db::Db;
use crate::model::{Item, Kind, WatchStatus};

type Tui = Terminal<CrosstermBackend<Stdout>>;

struct Options {
    roots: Vec<PathBuf>,
    db_path: PathBuf,
    rescan: bool,
    scan_only: bool,
    lookup: Option<String>,
    search: Option<String>,
    subject: Option<u64>,
    proxy: Option<String>,
    no_cover: bool,
    probe: bool,
    tui: bool,
}

fn main() -> Result<()> {
    let opts = parse_args()?;

    if let Some(keyword) = &opts.lookup {
        return run_lookup(keyword, opts.proxy.as_deref(), &opts.db_path);
    }
    if let Some(keyword) = &opts.search {
        return run_online_search(keyword, opts.proxy.as_deref(), &opts.db_path);
    }
    if let Some(id) = opts.subject {
        return run_subject(id, opts.proxy.as_deref(), &opts.db_path);
    }
    if opts.probe {
        let covers = cover::Covers::detect();
        println!("封面协议: {}", covers.protocol_name());
        return Ok(());
    }

    let mut database = Db::open(&opts.db_path)?;
    for root in &opts.roots {
        database.add_root(root)?;
    }
    let roots = database.roots()?;
    let mut items = database.items()?;
    let should_scan =
        opts.rescan || !opts.roots.is_empty() || (items.is_empty() && !roots.is_empty());

    let mut status = None;
    if should_scan && !roots.is_empty() {
        if opts.tui || opts.scan_only {
            eprintln!("扫描 {} 个收藏根目录…", roots.len());
        }
        let (count, files, errors) = scan_and_save(&mut database, &roots)?;
        items = database.items()?;
        status = Some(summary("扫描完成", count, files, errors));
    } else if let Some(scanned_at) = database.last_scan()? {
        status = Some(format!("上次扫描 {}", scan::ymd(scanned_at)));
    }

    if opts.scan_only {
        match &status {
            Some(text) => println!("{text}"),
            None => println!("没有收藏根目录。用法: moe-koo-rs <目录> [更多目录...]"),
        }
        return Ok(());
    }

    if !opts.tui {
        drop(database);
        return desktop::run(opts.db_path, roots, opts.proxy, status);
    }

    let metas = database.metadata_all()?;
    let covers = (!opts.no_cover).then(cover::Covers::detect);
    if let Some(covers) = &covers {
        eprintln!("封面协议: {}", covers.protocol_name());
    }
    let covers_dir = opts
        .db_path
        .parent()
        .map(|dir| dir.join("covers"))
        .unwrap_or_else(|| PathBuf::from("covers"));

    let _guard = TerminalGuard::enter()?;
    let mut terminal: Tui = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    terminal.clear()?;

    let mut app = App::new(items);
    app.status = status;
    app.set_metas(metas);
    app.covers = covers;
    run(
        &mut terminal,
        &mut app,
        &mut database,
        &roots,
        opts.proxy.clone(),
        opts.db_path.clone(),
        covers_dir,
    )
}

fn run(
    terminal: &mut Tui,
    app: &mut App,
    database: &mut Db,
    roots: &[PathBuf],
    proxy: Option<String>,
    cache_path: PathBuf,
    covers_dir: PathBuf,
) -> Result<()> {
    let worker = Worker::spawn(proxy.clone(), cache_path);
    let downloader = app
        .covers
        .is_some()
        .then(|| cover::Downloader::spawn(covers_dir, proxy));

    loop {
        app.tick = app.tick.wrapping_add(1);
        terminal.draw(|frame| ui::draw(frame, app))?;

        if event::poll(Duration::from_millis(120))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            app.on_key(key);
        }
        if app.should_quit {
            return Ok(());
        }

        while let Some(message) = worker.try_recv() {
            match message {
                JobResult::Fatal(err) => app.set_status(err, true),
                JobResult::Meta {
                    path,
                    request_id,
                    result,
                } => {
                    if !app.accepts_meta(&path, request_id) {
                        continue;
                    }
                    let left = app.finish_meta(&path, request_id);
                    match result {
                        Ok(meta) => {
                            if let Err(err) = database.set_metadata(&path, &meta) {
                                app.set_status(format!("元数据写入失败: {err}"), true);
                            } else {
                                app.insert_meta(path, meta);
                                app.set_status(
                                    if left > 0 {
                                        format!("元数据: 还剩 {left} 项")
                                    } else {
                                        "元数据已更新".to_string()
                                    },
                                    false,
                                );
                            }
                        }
                        Err(err) => app.set_status(
                            if left > 0 {
                                format!("{err}（还剩 {left} 项）")
                            } else {
                                err
                            },
                            true,
                        ),
                    }
                }
                JobResult::Search { request_id, result } => {
                    if !app.accepts_page(request_id) {
                        continue;
                    }
                    match result {
                        Ok(page) => {
                            let count = page.items.len();
                            let total = page.total;
                            app.set_online_page(page);
                            app.set_status(
                                format!("Bangumi: 显示 {count} 项 / 共 {total} 项"),
                                false,
                            );
                        }
                        Err(err) => app.fail_online(err),
                    }
                }
                JobResult::Subject { id, result } => {
                    if !app.accepts_detail(id) {
                        continue;
                    }
                    match result {
                        Ok(meta) => {
                            let has_episodes = meta.total_units() > 0;
                            app.set_online_detail(meta);
                            if has_episodes {
                                app.online_episodes_loading = true;
                                if let Err(err) = worker.request(Job::Episodes { id }) {
                                    app.fail_online(err.to_string());
                                }
                            }
                        }
                        Err(err) => app.fail_online(err),
                    }
                }
                JobResult::Episodes { id, result } => match result {
                    Ok(episodes) => {
                        app.set_online_episodes(id, episodes);
                        app.set_status("Bangumi 详情已更新", false);
                    }
                    Err(err) => {
                        if app
                            .online_detail
                            .as_ref()
                            .is_some_and(|meta| meta.bgm_id == id)
                        {
                            app.fail_online(err);
                        }
                    }
                },
                JobResult::Calendar { request_id, result } => {
                    if !app.accepts_calendar(request_id) {
                        continue;
                    }
                    match result {
                        Ok(days) => {
                            let count = days.iter().map(|day| day.items.len()).sum::<usize>();
                            app.set_calendar(days);
                            app.set_status(format!("每日放送: 当周共 {count} 项"), false);
                        }
                        Err(err) => app.fail_calendar(err),
                    }
                }
            }
        }

        if let Some(downloader) = &downloader {
            while let Some(done) = downloader.try_recv() {
                if done.path.as_os_str().is_empty() {
                    if let Err(err) = done.result {
                        app.set_status(err, true);
                    }
                    continue;
                }
                app.cover_pending.remove(&done.path);
                match done.result {
                    Ok(image) => {
                        if let Some(covers) = app.covers.as_mut() {
                            covers.insert(done.path, image);
                        }
                    }
                    Err(err) => {
                        app.cover_failed.insert(done.path);
                        app.set_status(format!("封面: {err}"), true);
                    }
                }
            }
            if let Some(job) = next_cover_job(app) {
                app.cover_pending.insert(job.path.clone());
                if let Err(err) = downloader.request(job) {
                    app.cover_pending.clear();
                    app.set_status(err.to_string(), true);
                }
            }
        }

        if app.open_requested {
            app.open_requested = false;
            if let Some(item) = app.selected_item() {
                let path = item.path.clone();
                if !path.exists() {
                    app.set_status(format!("路径不存在: {}", path.display()), true);
                } else if let Err(err) = open::that(&path) {
                    app.set_status(format!("打开失败: {err}"), true);
                }
            }
        }
        if let Some(url) = app.open_url_requested.take()
            && let Err(err) = open::that(url)
        {
            app.set_status(format!("打开网页失败: {err}"), true);
        }

        if let Some(change) = app.take_rating_change() {
            match database.set_rating(&change.path, change.rating) {
                Ok(0) => {
                    app.revert_rating(&change);
                    app.set_status("评分写入失败: 条目已不存在", true);
                }
                Ok(_) => {}
                Err(err) => {
                    app.revert_rating(&change);
                    app.set_status(format!("评分写入失败: {err}"), true);
                }
            }
        }
        if let Some(change) = app.take_tracking_change() {
            match database.set_tracking(
                &change.path,
                change.status,
                change.progress,
                &change.watched_episodes,
            ) {
                Ok(0) => {
                    app.revert_tracking(&change);
                    app.set_status("进度写入失败: 条目已不存在", true);
                }
                Ok(_) => {}
                Err(err) => {
                    app.revert_tracking(&change);
                    app.set_status(format!("进度写入失败: {err}"), true);
                }
            }
        }
        if let Some((path, meta)) = app.bind_request.take() {
            match database.set_metadata(&path, &meta) {
                Ok(()) => {
                    app.invalidate_meta(&path);
                    app.insert_meta(path, meta);
                    app.set_status("已绑定到当前本地收藏", false);
                }
                Err(err) => app.set_status(format!("绑定失败: {err}"), true),
            }
        }

        if app.request_meta {
            app.request_meta = false;
            if let Some(item) = app.selected_item().cloned() {
                if item.kind == Kind::Emote {
                    app.set_status("表情包没有对应的 Bangumi 条目", true);
                } else if app.is_meta_pending(&item) {
                    app.set_status("该条目正在查询 Bangumi", false);
                } else {
                    let path = item.path.clone();
                    let request_id = app.begin_meta(&path);
                    if let Err(err) = worker.request(Job::Lookup {
                        path,
                        item: Box::new(item.clone()),
                        request_id,
                    }) {
                        app.finish_meta(&item.path, request_id);
                        app.set_status(err.to_string(), true);
                    } else {
                        app.set_status("查询 Bangumi…", false);
                    }
                }
            }
        }

        if app.request_all_meta {
            app.request_all_meta = false;
            let items: Vec<Item> = app
                .visible
                .iter()
                .map(|&index| app.items()[index].clone())
                .filter(|item| {
                    item.kind != Kind::Emote
                        && !app.metas.contains_key(&item.path)
                        && !app.pending_meta.contains(&item.path)
                })
                .collect();
            if items.is_empty() {
                app.set_status("可见条目的元数据都已是最新的", false);
            } else {
                let total = items.len();
                for item in items {
                    let path = item.path.clone();
                    let request_id = app.begin_meta(&path);
                    if let Err(err) = worker.request(Job::Lookup {
                        path: path.clone(),
                        item: Box::new(item),
                        request_id,
                    }) {
                        app.finish_meta(&path, request_id);
                        app.set_status(err.to_string(), true);
                        break;
                    }
                }
                app.set_status(format!("拉取元数据… 共 {total} 项"), false);
            }
        }

        if let Some(request_id) = app.request_calendar.take()
            && let Err(err) = worker.request(Job::Calendar { request_id })
        {
            app.fail_calendar(err.to_string());
        }
        if let Some(offset) = app.request_online_page.take() {
            let request_id = app.online_request_id();
            let job = if app.online_query.trim().is_empty() {
                Job::Browse {
                    subject_type: app.online_subject_type,
                    offset,
                    request_id,
                }
            } else {
                Job::Search {
                    keyword: app.online_query.trim().to_string(),
                    subject_type: Some(app.online_subject_type),
                    offset,
                    request_id,
                }
            };
            if let Err(err) = worker.request(job) {
                app.fail_online(err.to_string());
            }
        }
        if let Some(id) = app.request_online_detail.take()
            && let Err(err) = worker.request(Job::Subject { id })
        {
            app.fail_online(err.to_string());
        }

        if app.rescan_requested {
            app.rescan_requested = false;
            if roots.is_empty() {
                app.set_status("先配置收藏目录: moe-koo-rs <目录>", true);
                continue;
            }
            app.set_status("扫描中…", false);
            terminal.draw(|frame| ui::draw(frame, app))?;
            match scan_and_save(database, roots) {
                Ok((count, files, errors)) => {
                    app.set_items(database.items()?);
                    app.set_metas(database.metadata_all()?);
                    app.reset_covers();
                    app.set_status(summary("扫描完成", count, files, errors), errors > 0);
                }
                Err(err) => app.set_status(format!("扫描失败: {err}"), true),
            }
        }
    }
}

fn next_cover_job(app: &App) -> Option<cover::Job> {
    match app.view {
        app::View::Library => {
            let item = app.selected_item()?;
            let meta = app.meta_for(item)?;
            if meta.image.is_empty()
                || app.cover_pending.contains(&item.path)
                || app.cover_failed.contains(&item.path)
                || app
                    .covers
                    .as_ref()
                    .is_some_and(|covers| covers.has(&item.path))
            {
                return None;
            }
            Some(cover::Job {
                path: item.path.clone(),
                url: meta.image.clone(),
            })
        }
        app::View::Bangumi | app::View::Calendar => {
            let meta = app.online_cover_meta()?;
            let path = PathBuf::from(format!("bgm:{}", meta.bgm_id));
            if meta.image.is_empty()
                || app.cover_pending.contains(&path)
                || app.cover_failed.contains(&path)
                || app.covers.as_ref().is_some_and(|covers| covers.has(&path))
            {
                return None;
            }
            Some(cover::Job {
                path,
                url: meta.image.clone(),
            })
        }
    }
}

pub(crate) fn scan_and_save(database: &mut Db, roots: &[PathBuf]) -> Result<(usize, u32, u32)> {
    let mut items = Vec::new();
    let mut index: HashMap<PathBuf, usize> = HashMap::new();
    let mut files = 0;
    let mut errors = 0;
    let mut error_details = Vec::new();
    for root in roots {
        let report = scan::scan(root);
        files += report.files;
        errors += report.errors;
        let remaining = 20usize.saturating_sub(error_details.len());
        error_details.extend(report.error_details.into_iter().take(remaining));
        for item in report.items {
            match index.get(&item.path) {
                Some(&i) => items[i] = item,
                None => {
                    index.insert(item.path.clone(), items.len());
                    items.push(item);
                }
            }
        }
    }
    if errors > 0 {
        let mut message = format!("扫描遇到 {errors} 个错误，已取消保存以保留现有收藏");
        for detail in error_details {
            message.push_str("\n  - ");
            message.push_str(&detail);
        }
        if errors as usize > 20 {
            message.push_str("\n  - 另有更多错误未显示");
        }
        anyhow::bail!("{message}");
    }
    database.save_scan(roots, &items)?;
    Ok((items.len(), files, errors))
}

pub(crate) fn summary(prefix: &str, count: usize, files: u32, errors: u32) -> String {
    if errors > 0 {
        format!("{prefix}: {count} 项 / {files} 文件 ({errors} 个错误)")
    } else {
        format!("{prefix}: {count} 项 / {files} 文件")
    }
}

fn lookup_item(keyword: &str) -> Item {
    Item {
        path: PathBuf::new(),
        title: keyword.to_string(),
        kind: Kind::Anime,
        tags: Vec::new(),
        size_mb: 0,
        files: 0,
        rating: 0.0,
        status: WatchStatus::None,
        progress: 0,
        watched_episodes: Vec::new(),
        added: String::new(),
    }
}

fn run_lookup(keyword: &str, proxy: Option<&str>, db_path: &Path) -> Result<()> {
    let client = bangumi::Client::with_cache(proxy, db_path)?;
    let meta = client.lookup(&lookup_item(keyword))?;
    print_meta(&meta);
    Ok(())
}

fn run_online_search(keyword: &str, proxy: Option<&str>, db_path: &Path) -> Result<()> {
    let client = bangumi::Client::with_cache(proxy, db_path)?;
    let page = client.search(keyword, None, 0)?;
    if page.items.is_empty() {
        println!("没有找到「{keyword}」");
        return Ok(());
    }
    for (index, meta) in page.items.iter().take(10).enumerate() {
        println!(
            "{:>2}. [{}] {} ({})  ★{:.1}  bgm.tv/subject/{}",
            index + 1,
            bangumi::subject_type_label(meta.subject_type),
            meta.display_name(),
            meta.name,
            meta.score,
            meta.bgm_id
        );
    }
    println!("共 {} 项", page.total);
    Ok(())
}

fn run_subject(id: u64, proxy: Option<&str>, db_path: &Path) -> Result<()> {
    let client = bangumi::Client::with_cache(proxy, db_path)?;
    let meta = client.subject(id)?;
    print_meta(&meta);
    let episodes = client.episodes(id)?;
    if !episodes.is_empty() {
        println!("\n章节（前 {} 项）", episodes.len().min(30));
        for episode in episodes.iter().take(30) {
            println!(
                "{:>5}  {}  {}",
                episode.sort,
                episode.display_name(),
                episode.airdate
            );
        }
    }
    Ok(())
}

fn print_meta(meta: &Meta) {
    println!(
        "{}（{}）",
        meta.display_name(),
        bangumi::subject_type_label(meta.subject_type)
    );
    println!("bgm id : {}", meta.bgm_id);
    if meta.rank > 0 {
        println!("排名   : #{}", meta.rank);
    }
    println!("首播   : {}", meta.date);
    println!("评分   : {:.1}", meta.score);
    println!("数量   : {}", meta.total_units());
    if !meta.tags.is_empty() {
        println!("标签   : {}", meta.tags.join(" · "));
    }
    println!("封面   : {}", meta.image);
    println!();
    println!("{}", meta.summary);
}

fn parse_args() -> Result<Options> {
    let mut opts = Options {
        roots: Vec::new(),
        db_path: db::default_db_path(),
        rescan: false,
        scan_only: false,
        lookup: None,
        search: None,
        subject: None,
        proxy: std::env::var("MOE_KOO_RS_PROXY").ok(),
        no_cover: false,
        probe: false,
        tui: false,
    };

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                std::process::exit(0);
            }
            "--rescan" => opts.rescan = true,
            "--scan-only" => opts.scan_only = true,
            "--no-cover" => opts.no_cover = true,
            "--probe" => opts.probe = true,
            "--tui" => opts.tui = true,
            "--db" => {
                let path = args.next().context("--db 后面需要一个路径")?;
                opts.db_path = PathBuf::from(path);
            }
            "--proxy" => {
                let proxy = args.next().context("--proxy 后面需要一个代理地址")?;
                opts.proxy = Some(proxy);
            }
            "--lookup" => {
                opts.lookup = Some(args.next().context("--lookup 后面需要一个关键词")?);
            }
            "--search" => {
                opts.search = Some(args.next().context("--search 后面需要一个关键词")?);
            }
            "--subject" => {
                let id = args
                    .next()
                    .context("--subject 后面需要一个 Bangumi 条目 ID")?
                    .parse()
                    .context("--subject 必须是数字 ID")?;
                opts.subject = Some(id);
            }
            other if other.starts_with('-') => anyhow::bail!("未知选项: {other}"),
            other => opts.roots.push(PathBuf::from(other)),
        }
    }
    Ok(opts)
}

fn print_help() {
    println!(
        "moe-koo-rs — MoeKoo RS（Rust 本地收藏与在线浏览客户端）

用法:
    moe-koo-rs [目录...] [选项]
    moe-koo-rs --search <关键词>
    moe-koo-rs --subject <Bangumi ID>

参数:
    <目录>                收藏根目录，会记进数据库，下次启动自动沿用

选项:
    --rescan              启动时强制重新扫描所有根目录
    --scan-only           只扫描并打印统计，不开界面
    --lookup <关键词>      按本地标题清洗规则匹配一条 Bangumi 动画
    --search <关键词>      搜索 Bangumi 并打印前 10 条，不开界面
    --subject <ID>         打印 Bangumi 条目详情与章节，不开界面
    --proxy <地址>         访问 Bangumi 用的代理，如 http://127.0.0.1:7897
                          也可以用环境变量 MOE_KOO_RS_PROXY
    --no-cover            关闭终端封面预览
    --tui                 使用旧版终端界面（默认启动桌面窗口）
    --probe               只探测并打印终端支持的图片协议
    --db <路径>           指定数据库文件（也可用 MOE_KOO_RS_DB）
    -h, --help            显示帮助

默认数据库: {}",
        db::default_db_path().display()
    );
}

struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> Result<Self> {
        enable_raw_mode()?;
        if let Err(err) = execute!(io::stdout(), EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(err.into());
        }
        Ok(Self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_scan_does_not_prune_existing_collection() {
        let path =
            std::env::temp_dir().join(format!("moe-koo-rs-scan-abort-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let root =
            std::env::temp_dir().join(format!("bangumi-missing-root-{}", std::process::id()));
        let mut item = lookup_item("Frieren");
        item.path = root.join("Anime").join("Frieren");
        item.files = 1;

        {
            let mut db = Db::open(&path).unwrap();
            db.add_root(&root).unwrap();
            db.save_scan(std::slice::from_ref(&root), std::slice::from_ref(&item))
                .unwrap();
            db.set_metadata(
                &item.path,
                &Meta {
                    bgm_id: 400_602,
                    name: "葬送のフリーレン".into(),
                    ..Meta::default()
                },
            )
            .unwrap();

            let error = scan_and_save(&mut db, std::slice::from_ref(&root)).unwrap_err();
            let message = error.to_string();
            assert!(message.contains("取消保存"));
            assert!(message.contains("收藏目录不存在"));
            assert!(message.contains(&root.display().to_string()));
            assert_eq!(db.items().unwrap().len(), 1);
            assert!(db.metadata_all().unwrap().contains_key(&item.path));
        }
        let _ = std::fs::remove_file(path);
    }
}
