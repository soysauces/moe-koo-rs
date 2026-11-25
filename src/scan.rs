use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use walkdir::{DirEntry, WalkDir};

use crate::model::{Item, Kind};

const VIDEO_EXT: &[&str] = &[
    "mkv", "mp4", "avi", "rmvb", "webm", "mov", "flv", "ts", "m2ts", "wmv",
];
const BOOK_EXT: &[&str] = &[
    "cbz", "cbr", "cb7", "pdf", "epub", "mobi", "azw", "azw3", "fb2", "djvu", "txt",
];
const AUDIO_EXT: &[&str] = &[
    "mp3", "flac", "wav", "aac", "m4a", "ogg", "opus", "wma", "ape", "aiff", "dts",
];
const GAME_EXT: &[&str] = &["exe", "msi", "iso", "apk", "nsp", "xci", "pkg"];
const ARCHIVE_EXT: &[&str] = &["zip", "7z", "rar", "tar"];
const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "avif"];

const IGNORED_DIRS: &[&str] = &[
    "$recycle.bin",
    "system volume information",
    "node_modules",
    "target",
    "lost+found",
];

/// 小于 1KB 的文件多半是封面/缩略图/说明，不算收藏。
const MIN_FILE_BYTES: u64 = 1024;

/// 目录名/文件名里的关键字 → 类型。长度 >= 4 的关键字按前缀匹配（`Anime Movies` 也算），
/// 更短的必须完全相等，免得 `gal` 误伤 `gallery`。
const HINTS: &[(Kind, &[&str])] = &[
    (Kind::Anime, &["anime", "番剧", "动画", "新番"]),
    (
        Kind::Manga,
        &[
            "manga",
            "comic",
            "book",
            "books",
            "书籍",
            "图书",
            "漫画",
            "小说",
            "轻小说",
        ],
    ),
    (Kind::Music, &["music", "audio", "音乐", "歌曲", "专辑"]),
    (
        Kind::Galgame,
        &["game", "games", "galgame", "eroge", "视觉小说", "游戏"],
    ),
    (
        Kind::Emote,
        &["emote", "emoji", "sticker", "表情", "表情包"],
    ),
];

fn kind_by_ext(ext: &str) -> Option<Kind> {
    let ext = ext.to_ascii_lowercase();
    let ext = ext.as_str();
    if VIDEO_EXT.contains(&ext) {
        Some(Kind::Anime)
    } else if BOOK_EXT.contains(&ext) {
        Some(Kind::Manga)
    } else if AUDIO_EXT.contains(&ext) {
        Some(Kind::Music)
    } else if GAME_EXT.contains(&ext) {
        Some(Kind::Galgame)
    } else if IMAGE_EXT.contains(&ext) {
        Some(Kind::Emote)
    } else {
        None
    }
}

fn kind_for_file(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?;
    if ARCHIVE_EXT.contains(&ext.to_ascii_lowercase().as_str())
        && path_hint(path) == Some(Kind::Galgame)
    {
        return Some(Kind::Galgame);
    }
    kind_by_ext(ext)
}

fn hint_kind(name: &str) -> Option<Kind> {
    let name = name.to_lowercase();
    HINTS.iter().find_map(|(kind, keys)| {
        keys.iter()
            .any(|key| name == *key || (key.chars().count() >= 4 && name.starts_with(key)))
            .then_some(*kind)
    })
}

fn path_hint(path: &Path) -> Option<Kind> {
    path.components()
        .filter_map(|c| c.as_os_str().to_str())
        .find_map(hint_kind)
}

fn is_ignored(entry: &DirEntry) -> bool {
    if entry.depth() == 0 {
        return false;
    }
    let name = entry.file_name().to_string_lossy().to_lowercase();
    name.starts_with('.') || IGNORED_DIRS.contains(&name.as_str())
}

/// 文件属于哪个“合集”目录。
///
/// 规则（`<root>` 是扫描根目录）：
/// - `<root>/Anime/<合集>/...` / `<root>/漫画/<合集>/...`：类型目录下的那一层
/// - `<root>/<合集>/...`：第一层目录
/// - `<root>/文件.mkv`：文件自己
fn collection_of(root: &Path, file: &Path) -> PathBuf {
    let Ok(rel) = file.strip_prefix(root) else {
        return file.to_path_buf();
    };

    let comps: Vec<Component> = rel.components().collect();
    // 最后一个 component 是文件名
    let dirs = &comps[..comps.len().saturating_sub(1)];

    let take = |depth: usize| {
        let mut path = root.to_path_buf();
        for comp in comps.iter().take(depth) {
            path.push(comp.as_os_str());
        }
        path
    };

    if let Some(pos) = dirs.iter().position(|c| {
        c.as_os_str()
            .to_str()
            .is_some_and(|n| hint_kind(n).is_some())
    }) {
        let depth = if dirs.len() > pos + 1 {
            pos + 2
        } else {
            pos + 1
        };
        return take(depth);
    }

    if dirs.is_empty() {
        file.to_path_buf()
    } else {
        take(1)
    }
}

#[derive(Default)]
struct Acc {
    bytes: u64,
    files: u32,
    /// 按 Kind::index() 投票，用来在没有目录名提示时决定类型。
    votes: [u32; Kind::ALL.len()],
    newest: Option<u64>,
}

pub struct Report {
    pub items: Vec<Item>,
    pub files: u32,
    pub errors: u32,
    pub error_details: Vec<String>,
}

impl Report {
    fn add_error(&mut self, message: String) {
        self.errors += 1;
        if self.error_details.len() < 20 {
            self.error_details.push(message);
        }
    }
}

/// 扫描一个根目录，按合集聚合。
pub fn scan(root: &Path) -> Report {
    let mut report = Report {
        items: Vec::new(),
        files: 0,
        errors: 0,
        error_details: Vec::new(),
    };

    match std::fs::metadata(root) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => {
            report.add_error(format!("收藏路径不是文件夹: {}", root.display()));
            return report;
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            report.add_error(format!("收藏目录不存在: {}", root.display()));
            return report;
        }
        Err(err) => {
            report.add_error(format!("无法访问收藏目录 {}: {err}", root.display()));
            return report;
        }
    }

    let mut accs: HashMap<PathBuf, Acc> = HashMap::new();

    let walker = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| !is_ignored(e));

    for entry in walker {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                let path = err
                    .path()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| root.display().to_string());
                report.add_error(format!("无法读取 {path}: {err}"));
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }

        let Some(kind) = kind_for_file(entry.path()) else {
            continue;
        };

        let meta = match entry.metadata() {
            Ok(meta) => meta,
            Err(err) => {
                report.add_error(format!(
                    "无法读取文件信息 {}: {err}",
                    entry.path().display()
                ));
                continue;
            }
        };
        if meta.len() < MIN_FILE_BYTES {
            continue;
        }

        let acc = accs.entry(collection_of(root, entry.path())).or_default();
        acc.bytes += meta.len();
        acc.files += 1;
        acc.votes[kind.index()] += 1;
        if let Some(secs) = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
        {
            acc.newest = Some(acc.newest.map_or(secs, |old| old.max(secs)));
        }
        report.files += 1;
    }

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    report.items = accs
        .into_iter()
        .map(|(path, acc)| {
            let kind = path_hint(&path).unwrap_or_else(|| {
                let mut best = Kind::Anime;
                let mut best_votes = 0;
                for kind in Kind::ALL {
                    let votes = acc.votes[kind.index()];
                    if votes > best_votes {
                        best_votes = votes;
                        best = kind;
                    }
                }
                best
            });

            // 直接躺在根目录里的文件，合集会带媒体扩展名，标题取文件名。
            let is_media_file = kind_for_file(&path).is_some();
            let title = if is_media_file {
                path.file_stem()
            } else {
                path.file_name()
            }
            .and_then(|s| s.to_str())
            .unwrap_or("(未命名)")
            .to_string();

            Item {
                path,
                title,
                kind,
                tags: Vec::new(),
                size_mb: acc.bytes.div_ceil(1024 * 1024),
                files: acc.files,
                rating: 0.0,
                status: crate::model::WatchStatus::None,
                progress: 0,
                watched_episodes: Vec::new(),
                added: ymd(acc.newest.unwrap_or(now)),
            }
        })
        .collect();

    report
        .items
        .sort_by_key(|item| (item.kind.index(), item.title.to_lowercase()));

    report
}

/// Unix 秒 → `YYYY-MM-DD`（UTC）。不引 chrono，够用就行。
pub fn ymd(secs: u64) -> String {
    let (year, month, day) = civil_from_days((secs / 86_400) as i64);
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn weekday(secs: u64) -> u8 {
    ((secs / 86_400 + 3).rem_euclid(7) + 1) as u8
}

pub fn weekday_from_date(date: &str) -> Option<u8> {
    let days = days_from_date(date)?;
    Some(((days + 3).rem_euclid(7) + 1) as u8)
}

pub fn shift_ymd(date: &str, days: i32) -> Option<String> {
    let shifted = days_from_date(date)?.saturating_add(i64::from(days));
    let (year, month, day) = civil_from_days(shifted);
    (1..=9999)
        .contains(&year)
        .then(|| format!("{year:04}-{month:02}-{day:02}"))
}

fn days_from_date(date: &str) -> Option<i64> {
    if date.len() != 10 || date.as_bytes()[4] != b'-' || date.as_bytes()[7] != b'-' {
        return None;
    }
    let year = date.get(0..4)?.parse::<i64>().ok()?;
    let month = date.get(5..7)?.parse::<u32>().ok()?;
    let day = date.get(8..10)?.parse::<u32>().ok()?;
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    (civil_from_days(days) == (year, month, day)).then_some(days)
}

fn days_from_civil(mut year: i64, month: u32, day: u32) -> i64 {
    year -= i64::from(month <= 2);
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = i64::from(if month > 2 { month - 3 } else { month + 9 });
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_collapses_kind_dir_and_seasons() {
        let root = Path::new("lib");
        assert_eq!(
            collection_of(root, Path::new("lib/Anime/Frieren/S01/E01.mkv")),
            PathBuf::from("lib/Anime/Frieren")
        );
        assert_eq!(
            collection_of(root, Path::new("lib/漫画/电锯人/ch1.cbz")),
            PathBuf::from("lib/漫画/电锯人")
        );
        // 没有类型目录时取第一层目录
        assert_eq!(
            collection_of(root, Path::new("lib/Frieren/S01/E01.mkv")),
            PathBuf::from("lib/Frieren")
        );
        // 直接放在根目录下的文件自成一条
        assert_eq!(
            collection_of(root, Path::new("lib/OVA.mkv")),
            PathBuf::from("lib/OVA.mkv")
        );
    }

    #[test]
    fn hint_keywords_are_conservative() {
        assert_eq!(hint_kind("Anime"), Some(Kind::Anime));
        assert_eq!(hint_kind("Anime Movies"), Some(Kind::Anime));
        assert_eq!(hint_kind("Books"), Some(Kind::Manga));
        assert_eq!(hint_kind("音乐"), Some(Kind::Music));
        assert_eq!(hint_kind("Games"), Some(Kind::Galgame));
        assert_eq!(hint_kind("Galgame"), Some(Kind::Galgame));
        assert_eq!(hint_kind("gallery"), None, "gal 不应匹配 gallery");
        assert_eq!(hint_kind("随机"), None);
        assert_eq!(kind_by_ext("epub"), Some(Kind::Manga));
        assert_eq!(kind_by_ext("flac"), Some(Kind::Music));
        assert_eq!(kind_by_ext("exe"), Some(Kind::Galgame));
    }

    #[test]
    fn date_conversion() {
        assert_eq!(ymd(0), "1970-01-01");
        assert_eq!(ymd(1_700_000_000), "2023-11-14");
        assert_eq!(weekday(0), 4);
        assert_eq!(weekday_from_date("2026-11-24"), Some(2));
        assert_eq!(shift_ymd("2024-02-28", 1).as_deref(), Some("2024-02-29"));
        assert_eq!(shift_ymd("2024-03-01", -1).as_deref(), Some("2024-02-29"));
        assert_eq!(shift_ymd("2026-11-24", -7).as_deref(), Some("2026-11-17"));
        assert_eq!(shift_ymd("2026-02-30", 1), None);
        assert_eq!(weekday_from_date("not-a-date"), None);
    }

    fn write_file(path: &Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![0u8; bytes]).unwrap();
    }

    #[test]
    fn scans_a_real_tree_into_collections() {
        let root = std::env::temp_dir().join(format!("bangumi-rs-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        write_file(&root.join("Anime/Show/S01/ep1.mkv"), 2 * 1024 * 1024);
        write_file(&root.join("Anime/Show/S01/ep2.mkv"), 1024 * 1024);
        write_file(&root.join("Anime/Show/S01/cover.jpg"), 500); // < 1KB，忽略
        write_file(&root.join("漫画/Comic/ch1.cbz"), 4096);
        write_file(&root.join("书籍/Novel/volume.epub"), 4096);
        write_file(&root.join("音乐/Album/track.flac"), 4096);
        write_file(&root.join("游戏/VisualNovel/game.exe"), 4096);
        write_file(&root.join("游戏/VisualNovel/patch.7z"), 4096);
        write_file(&root.join("Emote/doro/a.gif"), 2048);
        write_file(&root.join("Emote/doro/b.gif"), 2048);
        write_file(&root.join("loose.mkv"), 2048);
        write_file(&root.join(".trash/junk.mkv"), 2048); // 隐藏目录，忽略

        let report = scan(&root);
        let titles: Vec<&str> = report.items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "loose",
                "Show",
                "Comic",
                "Novel",
                "Album",
                "VisualNovel",
                "doro"
            ],
            "{titles:?}"
        );
        assert_eq!(report.files, 10);

        let show = &report.items[1];
        assert_eq!(show.kind, Kind::Anime);
        assert_eq!(show.files, 2);
        assert_eq!(show.size_mb, 3);
        assert!(!show.added.is_empty());

        assert_eq!(report.items[2].kind, Kind::Manga);
        assert_eq!(report.items[3].kind, Kind::Manga);
        assert_eq!(report.items[4].kind, Kind::Music);
        assert_eq!(report.items[5].kind, Kind::Galgame);
        assert_eq!(report.items[5].files, 2);
        assert_eq!(report.items[6].kind, Kind::Emote);
        assert_eq!(report.items[0].kind, Kind::Anime);

        let _ = std::fs::remove_dir_all(&root);
    }
}
