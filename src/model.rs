use std::path::PathBuf;

use ratatui::style::Color;

/// 条目类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Anime,
    Manga,
    Music,
    Galgame,
    Emote,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Anime,
        Kind::Manga,
        Kind::Music,
        Kind::Galgame,
        Kind::Emote,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Anime => "动画",
            Kind::Manga => "书籍",
            Kind::Music => "音乐",
            Kind::Galgame => "游戏",
            Kind::Emote => "表情包",
        }
    }

    pub fn accent(self) -> Color {
        match self {
            Kind::Anime => Color::Rgb(0xF5, 0x7F, 0xB8),
            Kind::Manga => Color::Rgb(0x7F, 0xC8, 0xF5),
            Kind::Music => Color::Rgb(0xC7, 0x9F, 0xF5),
            Kind::Galgame => Color::Rgb(0xF5, 0xD1, 0x7F),
            Kind::Emote => Color::Rgb(0x9B, 0xE5, 0x9B),
        }
    }

    pub fn progress_unit(self) -> &'static str {
        match self {
            Kind::Anime => "集",
            Kind::Manga => "话",
            Kind::Music | Kind::Galgame | Kind::Emote => "项",
        }
    }

    /// 存进 SQLite 的值。用固定字符串而不是枚举序号，方便手改库。
    pub fn as_db(self) -> &'static str {
        match self {
            Kind::Anime => "anime",
            Kind::Manga => "manga",
            Kind::Music => "music",
            Kind::Galgame => "galgame",
            Kind::Emote => "emote",
        }
    }

    pub fn from_db(value: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.as_db() == value)
    }

    pub fn index(self) -> usize {
        Kind::ALL.iter().position(|k| *k == self).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchStatus {
    None,
    Wish,
    Doing,
    Done,
    OnHold,
    Dropped,
}

impl WatchStatus {
    pub const ALL: [WatchStatus; 6] = [
        WatchStatus::None,
        WatchStatus::Wish,
        WatchStatus::Doing,
        WatchStatus::Done,
        WatchStatus::OnHold,
        WatchStatus::Dropped,
    ];

    pub fn label(self) -> &'static str {
        match self {
            WatchStatus::None => "未标记",
            WatchStatus::Wish => "想看",
            WatchStatus::Doing => "在看",
            WatchStatus::Done => "看过",
            WatchStatus::OnHold => "搁置",
            WatchStatus::Dropped => "抛弃",
        }
    }

    pub fn as_db(self) -> &'static str {
        match self {
            WatchStatus::None => "none",
            WatchStatus::Wish => "wish",
            WatchStatus::Doing => "doing",
            WatchStatus::Done => "done",
            WatchStatus::OnHold => "on_hold",
            WatchStatus::Dropped => "dropped",
        }
    }

    pub fn from_db(value: &str) -> Self {
        WatchStatus::ALL
            .into_iter()
            .find(|status| status.as_db() == value)
            .unwrap_or(WatchStatus::None)
    }

    pub fn next(self) -> Self {
        let index = WatchStatus::ALL
            .iter()
            .position(|status| *status == self)
            .unwrap_or(0);
        WatchStatus::ALL[(index + 1) % WatchStatus::ALL.len()]
    }
}

/// 一条收藏。一个合集（比如 `D:\ACG\Anime\Frieren`）对应一条，而不是每个文件一条。
#[derive(Debug, Clone)]
pub struct Item {
    pub path: PathBuf,
    pub title: String,
    pub kind: Kind,
    pub tags: Vec<String>,
    pub size_mb: u64,
    /// 这个合集里被识别到的文件数（集数 / 图片张数）。
    pub files: u32,
    /// 0.0 表示还没评分。
    pub rating: f32,
    pub status: WatchStatus,
    /// 已看集数 / 已读话数；漫画也可以用它记录进度。
    pub progress: u32,
    /// 已看单集的序号；空数组兼容旧的纯数字进度。
    pub watched_episodes: Vec<u32>,
    pub added: String,
}

impl Item {
    pub fn watched_all(&self) -> Vec<u32> {
        if self.watched_episodes.is_empty() {
            return (1..=self.progress).collect();
        }
        let mut watched: Vec<u32> = self
            .watched_episodes
            .iter()
            .copied()
            .filter(|&episode| episode > 0)
            .collect();
        watched.sort_unstable();
        watched.dedup();
        watched
    }

    pub fn watched(&self, limit: u32) -> Vec<u32> {
        self.watched_all()
            .into_iter()
            .filter(|&episode| episode <= limit)
            .collect()
    }

    pub fn size_label(&self) -> String {
        if self.size_mb >= 1024 {
            format!("{:.1} GB", self.size_mb as f32 / 1024.0)
        } else {
            format!("{} MB", self.size_mb)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_kinds_keep_legacy_database_values() {
        assert_eq!(
            Kind::ALL.map(Kind::label),
            ["动画", "书籍", "音乐", "游戏", "表情包"]
        );
        for kind in Kind::ALL {
            assert_eq!(Kind::from_db(kind.as_db()), Some(kind));
        }
        assert_eq!(Kind::from_db("manga"), Some(Kind::Manga));
        assert_eq!(Kind::from_db("galgame"), Some(Kind::Galgame));
        assert_eq!(Kind::from_db("music"), Some(Kind::Music));
    }
}
