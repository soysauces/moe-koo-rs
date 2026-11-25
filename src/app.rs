use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use ratatui::widgets::ListState;

use crate::bangumi::{CalendarDay, Episode, Meta, SearchPage};
use crate::cover::Covers;
use crate::model::{Item, Kind, WatchStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Library,
    Bangumi,
    Calendar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Search,
    OnlineSearch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalFilter {
    All,
    Kind(Kind),
}

impl LocalFilter {
    pub fn label(self) -> &'static str {
        match self {
            LocalFilter::All => "全部",
            LocalFilter::Kind(kind) => kind.label(),
        }
    }

    fn next(self) -> Self {
        match self {
            LocalFilter::All => LocalFilter::Kind(Kind::ALL[0]),
            LocalFilter::Kind(kind) => {
                let next = kind.index() + 1;
                if next < Kind::ALL.len() {
                    LocalFilter::Kind(Kind::ALL[next])
                } else {
                    LocalFilter::All
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Default,
    Title,
    Score,
    Size,
}

impl Sort {
    pub fn label(self) -> &'static str {
        match self {
            Sort::Default => "默认",
            Sort::Title => "标题",
            Sort::Score => "评分",
            Sort::Size => "体积",
        }
    }

    fn next(self) -> Self {
        match self {
            Sort::Default => Sort::Title,
            Sort::Title => Sort::Score,
            Sort::Score => Sort::Size,
            Sort::Size => Sort::Default,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RatingChange {
    pub path: PathBuf,
    pub rating: f32,
    pub previous: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackingChange {
    pub path: PathBuf,
    pub status: WatchStatus,
    pub progress: u32,
    pub watched_episodes: Vec<u32>,
    pub previous_status: WatchStatus,
    pub previous_progress: u32,
    pub previous_watched_episodes: Vec<u32>,
}

pub struct App {
    items: Vec<Item>,
    pub visible: Vec<usize>,
    pub selected: usize,
    pub list_state: ListState,
    pub query: String,
    pub mode: Mode,
    pub view: View,
    pub kind_filter: LocalFilter,
    pub sort: Sort,
    pub should_quit: bool,
    pub rescan_requested: bool,
    pub open_requested: bool,
    pub open_url_requested: Option<String>,
    pub rating_change: Option<RatingChange>,
    pub tracking_change: Option<TrackingChange>,
    pub tick: u64,
    pub status: Option<String>,
    pub status_is_error: bool,
    pub metas: HashMap<PathBuf, Meta>,
    pub pending_meta: HashSet<PathBuf>,
    meta_request_seq: u64,
    meta_request_ids: HashMap<PathBuf, u64>,
    pub request_meta: bool,
    pub request_all_meta: bool,
    pub covers: Option<Covers>,
    pub cover_pending: HashSet<PathBuf>,
    pub cover_failed: HashSet<PathBuf>,
    pub help_open: bool,

    pub online: Vec<Meta>,
    pub online_selected: usize,
    pub online_state: ListState,
    pub online_query: String,
    pub online_total: u64,
    pub online_offset: u32,
    pub online_limit: u32,
    pub online_subject_type: u8,
    pub online_loading: bool,
    pub request_online_page: Option<u32>,
    online_request_seq: u64,
    online_request_id: u64,
    pub request_online_detail: Option<u64>,
    pub online_detail: Option<Meta>,
    pub online_detail_loading: bool,
    online_detail_target: Option<u64>,
    pub online_episodes: Vec<Episode>,
    pub online_episodes_loading: bool,
    pub detail_open: bool,
    pub detail_scroll: u16,
    pub bind_request: Option<(PathBuf, Meta)>,
    local_anchor: Option<PathBuf>,

    pub progress_open: bool,
    progress_path: Option<PathBuf>,
    pub progress_cursor: usize,
    pub progress_columns: usize,

    pub calendar_days: Vec<CalendarDay>,
    pub calendar_day: u8,
    pub calendar_today: String,
    pub calendar_selected: usize,
    pub calendar_state: ListState,
    pub calendar_loading: bool,
    calendar_request_seq: u64,
    calendar_request_id: u64,
    pub request_calendar: Option<u64>,
}

impl App {
    pub fn new(items: Vec<Item>) -> Self {
        let mut app = Self {
            items,
            visible: Vec::new(),
            selected: 0,
            list_state: ListState::default(),
            query: String::new(),
            mode: Mode::Normal,
            view: View::Library,
            kind_filter: LocalFilter::All,
            sort: Sort::Default,
            should_quit: false,
            rescan_requested: false,
            open_requested: false,
            open_url_requested: None,
            rating_change: None,
            tracking_change: None,
            tick: 0,
            status: None,
            status_is_error: false,
            metas: HashMap::new(),
            pending_meta: HashSet::new(),
            meta_request_seq: 0,
            meta_request_ids: HashMap::new(),
            request_meta: false,
            request_all_meta: false,
            covers: None,
            cover_pending: HashSet::new(),
            cover_failed: HashSet::new(),
            help_open: false,
            online: Vec::new(),
            online_selected: 0,
            online_state: ListState::default(),
            online_query: String::new(),
            online_total: 0,
            online_offset: 0,
            online_limit: 30,
            online_subject_type: 2,
            online_loading: false,
            request_online_page: None,
            online_request_seq: 0,
            online_request_id: 0,
            request_online_detail: None,
            online_detail: None,
            online_detail_loading: false,
            online_detail_target: None,
            online_episodes: Vec::new(),
            online_episodes_loading: false,
            detail_open: false,
            detail_scroll: 0,
            bind_request: None,
            local_anchor: None,
            progress_open: false,
            progress_path: None,
            progress_cursor: 0,
            progress_columns: 6,
            calendar_days: Vec::new(),
            calendar_day: 1,
            calendar_today: String::new(),
            calendar_selected: 0,
            calendar_state: ListState::default(),
            calendar_loading: false,
            calendar_request_seq: 0,
            calendar_request_id: 0,
            request_calendar: None,
        };
        let today_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs().saturating_add(8 * 60 * 60))
            .unwrap_or(0);
        app.calendar_today = crate::scan::ymd(today_secs);
        app.calendar_day = crate::scan::weekday(today_secs);
        app.refilter();
        app
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn is_library_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn selected_item(&self) -> Option<&Item> {
        self.visible.get(self.selected).map(|&i| &self.items[i])
    }

    pub fn selected_online(&self) -> Option<&Meta> {
        match self.view {
            View::Bangumi => self.online.get(self.online_selected),
            View::Calendar => self.calendar_items().get(self.calendar_selected),
            View::Library => None,
        }
    }

    pub fn calendar_items(&self) -> &[Meta] {
        self.calendar_days
            .iter()
            .find(|day| day.weekday.id == self.calendar_day)
            .map_or(&[], |day| day.items.as_slice())
    }

    pub fn calendar_date(&self) -> String {
        let current =
            crate::scan::weekday_from_date(&self.calendar_today).unwrap_or(self.calendar_day);
        crate::scan::shift_ymd(
            &self.calendar_today,
            i32::from(self.calendar_day) - i32::from(current),
        )
        .unwrap_or_else(|| self.calendar_today.clone())
    }

    pub fn online_cover_meta(&self) -> Option<&Meta> {
        if self.detail_open {
            self.online_detail.as_ref()
        } else {
            self.selected_online()
        }
    }

    fn detail_local_path(&self) -> Option<PathBuf> {
        let meta = self.online_detail.as_ref()?;
        let is_bound = |path: &Path| {
            self.items.iter().any(|item| item.path == path)
                && self
                    .metas
                    .get(path)
                    .is_some_and(|bound| bound.bgm_id == meta.bgm_id)
        };
        self.local_anchor
            .as_deref()
            .filter(|path| is_bound(path))
            .map(Path::to_path_buf)
            .or_else(|| {
                self.items
                    .iter()
                    .find(|item| is_bound(&item.path))
                    .map(|item| item.path.clone())
            })
    }

    pub fn detail_watched(&self) -> Option<Vec<u32>> {
        let path = self.detail_local_path()?;
        self.items
            .iter()
            .find(|item| item.path == path)
            .map(|item| item.watched(self.online_episodes.len() as u32))
    }

    pub fn meta_for(&self, item: &Item) -> Option<&Meta> {
        self.metas.get(&item.path)
    }

    pub fn display_score(&self, item: &Item) -> f32 {
        if item.rating > 0.0 {
            item.rating
        } else {
            self.metas.get(&item.path).map_or(0.0, |meta| meta.score)
        }
    }

    pub fn progress_limit(&self, item: &Item) -> u32 {
        self.metas
            .get(&item.path)
            .map_or(item.files, |meta| meta.total_units().max(item.files))
    }

    pub fn progress_item(&self) -> Option<&Item> {
        self.progress_path
            .as_ref()
            .and_then(|path| self.items.iter().find(|item| &item.path == path))
    }

    pub fn progress_uses_online_episodes(&self) -> bool {
        self.detail_open
            && self.online_detail.as_ref().is_some_and(|meta| {
                self.progress_item().is_some_and(|item| {
                    self.metas
                        .get(&item.path)
                        .is_some_and(|bound| bound.bgm_id == meta.bgm_id)
                })
            })
            && !self.online_episodes.is_empty()
    }

    pub fn progress_total(&self) -> u32 {
        self.progress_item().map_or(0, |item| {
            if self.progress_uses_online_episodes() {
                self.online_episodes.len() as u32
            } else {
                self.progress_limit(item)
            }
        })
    }

    pub fn progress_watched(&self) -> Vec<u32> {
        self.progress_item()
            .map_or_else(Vec::new, |item| item.watched(self.progress_total()))
    }

    pub fn progress_episode_label(&self, episode: u32) -> String {
        if self.progress_uses_online_episodes()
            && let Some(episode) = self.online_episodes.get(episode.saturating_sub(1) as usize)
        {
            format!("EP {} · {}", episode.sort, episode.display_name())
        } else if let Some(item) = self.progress_item() {
            let unit = self
                .metas
                .get(&item.path)
                .map_or_else(|| item.kind.progress_unit(), Meta::unit_label);
            format!("第 {episode} {unit}")
        } else {
            format!("第 {episode} 集")
        }
    }

    fn open_progress(&mut self) {
        let path = if self.detail_open {
            self.detail_local_path()
        } else {
            self.selected_item().map(|item| item.path.clone())
        };
        let Some(path) = path else {
            self.set_status(
                if self.detail_open {
                    "请先按 l 把这个条目绑定到本地收藏"
                } else {
                    "先选中一条本地收藏"
                },
                true,
            );
            return;
        };
        self.progress_path = Some(path);
        self.progress_cursor = 0;
        self.progress_open = true;
        if self.progress_total() == 0 {
            self.set_status("这个条目还没有可管理的集数", true);
        }
    }

    fn move_progress_cursor(&mut self, delta: isize) {
        let total = self.progress_total() as isize;
        if total > 0 {
            self.progress_cursor =
                (self.progress_cursor as isize + delta).clamp(0, total - 1) as usize;
        }
    }

    fn toggle_progress_episode(&mut self, episode: u32) {
        let Some(path) = self.progress_path.clone() else {
            return;
        };
        let Some(index) = self.items.iter().position(|item| item.path == path) else {
            return;
        };
        let total = if self.progress_uses_online_episodes() {
            self.online_episodes.len() as u32
        } else {
            self.progress_limit(&self.items[index])
        };
        if episode == 0 || episode > total {
            self.progress_cursor = self.progress_cursor.min(total.saturating_sub(1) as usize);
            return;
        }
        let mut watched = self.items[index].watched_all();
        if watched.contains(&episode) {
            watched.retain(|&current| current != episode);
        } else {
            watched.push(episode);
            watched.sort_unstable();
        }
        self.apply_watched(index, watched);
    }

    fn set_all_progress(&mut self, watched: bool) {
        let Some(path) = self.progress_path.clone() else {
            return;
        };
        let Some(index) = self.items.iter().position(|item| item.path == path) else {
            return;
        };
        let total = if self.progress_uses_online_episodes() {
            self.online_episodes.len() as u32
        } else {
            self.progress_limit(&self.items[index])
        };
        let episodes = if watched {
            let mut episodes = self.items[index].watched_all();
            episodes.extend(1..=total);
            episodes.sort_unstable();
            episodes.dedup();
            episodes
        } else {
            Vec::new()
        };
        self.apply_watched(index, episodes);
    }

    fn apply_watched(&mut self, index: usize, watched: Vec<u32>) {
        let total = if self.progress_uses_online_episodes() {
            self.online_episodes.len() as u32
        } else {
            self.progress_limit(&self.items[index])
        };
        let item = &mut self.items[index];
        let progress = watched.len() as u32;
        let visible_watched = watched
            .iter()
            .filter(|&&episode| episode > 0 && episode <= total)
            .count() as u32;
        let status = if total > 0 && visible_watched == total {
            WatchStatus::Done
        } else if item.status == WatchStatus::Done
            || (item.status == WatchStatus::None && progress > 0)
        {
            WatchStatus::Doing
        } else {
            item.status
        };
        self.change_tracking_at(index, status, progress, watched);
    }

    pub fn is_meta_pending(&self, item: &Item) -> bool {
        self.pending_meta.contains(&item.path)
    }

    pub fn is_busy(&self) -> bool {
        !self.pending_meta.is_empty()
            || !self.cover_pending.is_empty()
            || self.online_loading
            || self.online_detail_loading
            || self.online_episodes_loading
            || self.calendar_loading
    }

    pub fn set_status(&mut self, text: impl Into<String>, is_error: bool) {
        self.status = Some(text.into());
        self.status_is_error = is_error;
    }

    pub fn set_metas(&mut self, metas: HashMap<PathBuf, Meta>) {
        self.metas = metas;
        self.refilter();
    }

    pub fn insert_meta(&mut self, path: PathBuf, meta: Meta) {
        self.metas.insert(path, meta);
        self.refilter();
    }

    pub fn begin_meta(&mut self, path: &Path) -> u64 {
        self.meta_request_seq = self.meta_request_seq.wrapping_add(1);
        let request_id = self.meta_request_seq;
        self.pending_meta.insert(path.to_path_buf());
        self.meta_request_ids.insert(path.to_path_buf(), request_id);
        request_id
    }

    pub fn accepts_meta(&self, path: &Path, request_id: u64) -> bool {
        self.meta_request_ids.get(path) == Some(&request_id)
    }

    pub fn finish_meta(&mut self, path: &Path, request_id: u64) -> usize {
        if self.accepts_meta(path, request_id) {
            self.pending_meta.remove(path);
            self.meta_request_ids.remove(path);
        }
        self.pending_meta.len()
    }

    pub fn invalidate_meta(&mut self, path: &Path) {
        self.pending_meta.remove(path);
        self.meta_request_ids.remove(path);
    }

    pub fn online_request_id(&self) -> u64 {
        self.online_request_id
    }

    pub fn accepts_page(&self, request_id: u64) -> bool {
        self.online_request_id == request_id
    }

    pub fn set_online_page(&mut self, page: SearchPage) {
        self.online = page.items;
        self.online_total = page.total;
        self.online_offset = page.offset;
        self.online_limit = page.limit.max(1);
        self.online_selected = 0;
        self.online_loading = false;
        self.online_detail = None;
        self.online_detail_loading = false;
        self.online_detail_target = None;
        self.online_episodes.clear();
        self.online_episodes_loading = false;
        self.detail_open = false;
        self.detail_scroll = 0;
        self.sync_online_state();
    }

    pub fn fail_online(&mut self, error: String) {
        self.online_loading = false;
        self.online_detail_loading = false;
        self.online_detail_target = None;
        self.online_episodes_loading = false;
        self.set_status(error, true);
    }

    pub fn accepts_calendar(&self, request_id: u64) -> bool {
        self.calendar_request_id == request_id
    }

    pub fn request_calendar_now(&mut self) {
        self.calendar_request_seq = self.calendar_request_seq.wrapping_add(1);
        self.calendar_request_id = self.calendar_request_seq;
        self.request_calendar = Some(self.calendar_request_id);
        self.calendar_loading = true;
        self.status = None;
        self.status_is_error = false;
    }

    pub fn set_calendar(&mut self, days: Vec<CalendarDay>) {
        self.calendar_days = days;
        self.calendar_loading = false;
        if !self
            .calendar_days
            .iter()
            .any(|day| day.weekday.id == self.calendar_day)
        {
            self.calendar_day = self.calendar_days.first().map_or(1, |day| day.weekday.id);
        }
        self.calendar_selected = 0;
        self.sync_calendar_state();
    }

    pub fn fail_calendar(&mut self, error: String) {
        self.calendar_loading = false;
        self.set_status(error, true);
    }

    fn sync_calendar_state(&mut self) {
        self.calendar_state
            .select(if self.calendar_items().is_empty() {
                None
            } else {
                Some(self.calendar_selected)
            });
    }

    fn move_calendar_selection(&mut self, delta: isize) {
        let len = self.calendar_items().len();
        if len == 0 {
            return;
        }
        self.calendar_selected =
            (self.calendar_selected as isize + delta).clamp(0, len as isize - 1) as usize;
        self.sync_calendar_state();
    }

    fn select_calendar_day(&mut self, day: u8) {
        self.calendar_day = day.clamp(1, 7);
        self.calendar_selected = 0;
        self.sync_calendar_state();
    }

    pub fn accepts_detail(&self, id: u64) -> bool {
        self.online_detail_target == Some(id)
    }

    pub fn set_online_detail(&mut self, meta: Meta) {
        if let Some(item) = self
            .online
            .iter_mut()
            .find(|item| item.bgm_id == meta.bgm_id)
        {
            *item = meta.clone();
        }
        self.online_detail = Some(meta);
        self.online_detail_target = None;
        self.online_detail_loading = false;
        self.online_episodes.clear();
        self.online_episodes_loading = false;
        self.detail_open = true;
        self.detail_scroll = 0;
    }

    pub fn set_online_episodes(&mut self, id: u64, episodes: Vec<Episode>) {
        if self
            .online_detail
            .as_ref()
            .is_some_and(|meta| meta.bgm_id == id)
        {
            self.online_episodes = episodes;
            self.online_episodes_loading = false;
            if self.progress_open && self.progress_uses_online_episodes() {
                self.progress_cursor = self
                    .progress_cursor
                    .min(self.online_episodes.len().saturating_sub(1));
            }
        }
    }

    pub fn take_rating_change(&mut self) -> Option<RatingChange> {
        self.rating_change.take()
    }

    pub fn take_tracking_change(&mut self) -> Option<TrackingChange> {
        self.tracking_change.take()
    }

    pub fn revert_rating(&mut self, change: &RatingChange) {
        if let Some(item) = self.items.iter_mut().find(|item| item.path == change.path) {
            item.rating = change.previous;
            self.refilter();
        }
    }

    pub fn revert_tracking(&mut self, change: &TrackingChange) {
        if let Some(item) = self.items.iter_mut().find(|item| item.path == change.path) {
            item.status = change.previous_status;
            item.progress = change.previous_progress;
            item.watched_episodes = change.previous_watched_episodes.clone();
            self.refilter();
        }
    }

    pub fn reset_covers(&mut self) {
        if let Some(covers) = self.covers.as_mut() {
            covers.clear();
        }
        self.cover_pending.clear();
        self.cover_failed.clear();
    }

    pub fn set_items(&mut self, items: Vec<Item>) {
        let selected_path = self.selected_item().map(|item| item.path.clone());
        self.items = items;
        self.refilter();
        if let Some(path) = selected_path
            && let Some(position) = self
                .visible
                .iter()
                .position(|&index| self.items[index].path == path)
        {
            self.selected = position;
            self.sync_state();
        }
    }

    pub fn refilter(&mut self) {
        let selected_path = self.selected_item().map(|item| item.path.clone());
        let query = self.query.trim().to_string();
        let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
        let mut hay_buf = Vec::new();
        let mut needle_buf = Vec::new();
        let mut scored: Vec<(Option<u32>, usize)> = Vec::new();

        for (index, item) in self.items.iter().enumerate() {
            if let LocalFilter::Kind(kind) = self.kind_filter
                && item.kind != kind
            {
                continue;
            }

            let score = if query.is_empty() {
                None
            } else {
                let mut best: Option<u32> = None;
                let mut note = |score: Option<u32>| {
                    if let Some(score) = score {
                        best = Some(best.map_or(score, |current| current.max(score)));
                    }
                };
                note(
                    score_match(
                        &mut matcher,
                        &item.title,
                        &query,
                        &mut hay_buf,
                        &mut needle_buf,
                    )
                    .map(|score| score * 3),
                );
                if let Some(meta) = self.metas.get(&item.path) {
                    note(
                        score_match(
                            &mut matcher,
                            meta.display_name(),
                            &query,
                            &mut hay_buf,
                            &mut needle_buf,
                        )
                        .map(|score| score * 2),
                    );
                    note(
                        score_match(
                            &mut matcher,
                            &meta.name,
                            &query,
                            &mut hay_buf,
                            &mut needle_buf,
                        )
                        .map(|score| score * 2),
                    );
                    for tag in &meta.tags {
                        note(
                            score_match(&mut matcher, tag, &query, &mut hay_buf, &mut needle_buf)
                                .map(|score| score * 2),
                        );
                    }
                }
                note(
                    score_match(
                        &mut matcher,
                        item.kind.label(),
                        &query,
                        &mut hay_buf,
                        &mut needle_buf,
                    )
                    .map(|score| score * 2),
                );
                note(
                    score_match(
                        &mut matcher,
                        item.status.label(),
                        &query,
                        &mut hay_buf,
                        &mut needle_buf,
                    )
                    .map(|score| score * 2),
                );
                for tag in &item.tags {
                    note(
                        score_match(&mut matcher, tag, &query, &mut hay_buf, &mut needle_buf)
                            .map(|score| score * 2),
                    );
                }
                note(score_match(
                    &mut matcher,
                    &item.path.to_string_lossy(),
                    &query,
                    &mut hay_buf,
                    &mut needle_buf,
                ));
                best
            };
            if query.is_empty() || score.is_some() {
                scored.push((score, index));
            }
        }

        if !query.is_empty() && self.sort == Sort::Default {
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        } else {
            match self.sort {
                Sort::Default => {}
                Sort::Title => scored.sort_by(|a, b| {
                    self.items[a.1]
                        .title
                        .to_lowercase()
                        .cmp(&self.items[b.1].title.to_lowercase())
                }),
                Sort::Score => scored.sort_by(|a, b| {
                    self.display_score(&self.items[b.1])
                        .total_cmp(&self.display_score(&self.items[a.1]))
                        .then(a.1.cmp(&b.1))
                }),
                Sort::Size => scored.sort_by(|a, b| {
                    self.items[b.1]
                        .size_mb
                        .cmp(&self.items[a.1].size_mb)
                        .then(a.1.cmp(&b.1))
                }),
            }
        }

        self.visible = scored.into_iter().map(|(_, index)| index).collect();
        self.selected = selected_path
            .and_then(|path| {
                self.visible
                    .iter()
                    .position(|&index| self.items[index].path == path)
            })
            .unwrap_or(0)
            .min(self.visible.len().saturating_sub(1));
        self.sync_state();
    }

    fn sync_state(&mut self) {
        self.list_state.select(if self.visible.is_empty() {
            None
        } else {
            Some(self.selected)
        });
    }

    fn sync_online_state(&mut self) {
        self.online_state.select(if self.online.is_empty() {
            None
        } else {
            Some(self.online_selected)
        });
    }

    fn move_selection(&mut self, delta: isize) {
        if self.visible.is_empty() {
            return;
        }
        let last = self.visible.len() as isize - 1;
        self.selected = (self.selected as isize + delta).clamp(0, last) as usize;
        self.sync_state();
    }

    fn move_online_selection(&mut self, delta: isize) {
        if self.online.is_empty() {
            return;
        }
        let last = self.online.len() as isize - 1;
        self.online_selected = (self.online_selected as isize + delta).clamp(0, last) as usize;
        self.sync_online_state();
    }

    fn jump(&mut self, to_end: bool) {
        if self.visible.is_empty() {
            return;
        }
        self.selected = if to_end { self.visible.len() - 1 } else { 0 };
        self.sync_state();
    }

    fn jump_online(&mut self, to_end: bool) {
        if self.online.is_empty() {
            return;
        }
        self.online_selected = if to_end { self.online.len() - 1 } else { 0 };
        self.sync_online_state();
    }

    fn switch_view(&mut self) {
        self.mode = Mode::Normal;
        self.help_open = false;
        self.detail_open = false;
        self.progress_open = false;
        self.progress_path = None;
        self.view = match self.view {
            View::Library => {
                self.local_anchor = self.selected_item().map(|item| item.path.clone());
                self.view = View::Bangumi;
                if self.online.is_empty() && self.online_query.trim().is_empty() {
                    self.request_page(0);
                }
                self.set_status("Bangumi 在线浏览", false);
                View::Bangumi
            }
            View::Bangumi => {
                if self.calendar_days.is_empty() && !self.calendar_loading {
                    self.request_calendar_now();
                }
                self.set_status("Bangumi 每日放送 · UTC+8", false);
                View::Calendar
            }
            View::Calendar => {
                self.set_status("本地收藏", false);
                View::Library
            }
        };
    }

    fn request_page(&mut self, offset: u32) {
        self.online_request_seq = self.online_request_seq.wrapping_add(1);
        self.online_request_id = self.online_request_seq;
        self.request_online_page = Some(offset);
        self.online_loading = true;
        self.detail_open = false;
    }

    fn request_detail(&mut self) {
        if self.online_detail_loading {
            self.set_status("正在获取 Bangumi 详情", false);
            return;
        }
        if let Some(meta) = self.selected_online() {
            let id = meta.bgm_id;
            self.request_online_detail = Some(id);
            self.online_detail_target = Some(id);
            self.online_detail_loading = true;
            self.online_detail = None;
            self.online_episodes.clear();
            self.online_episodes_loading = false;
            self.status = None;
            self.status_is_error = false;
            self.detail_open = true;
            self.detail_scroll = 0;
        }
    }

    fn bind_selected_online(&mut self) {
        let meta = if self.detail_open {
            self.online_detail.clone()
        } else {
            self.selected_online().cloned()
        };
        let Some(meta) = meta else {
            self.set_status("先选中一条 Bangumi 搜索结果", true);
            return;
        };
        let Some(path) = self.local_anchor.clone() else {
            self.set_status("没有可绑定的本地条目", true);
            return;
        };
        if !self.items.iter().any(|item| item.path == path) {
            self.set_status("原本地条目已不存在，请返回收藏页重新选择", true);
            return;
        }
        self.bind_request = Some((path, meta));
    }

    fn rate_selected(&mut self, rating: f32) {
        let Some(&index) = self.visible.get(self.selected) else {
            return;
        };
        let previous = self.items[index].rating;
        if (previous - rating).abs() < f32::EPSILON {
            return;
        }
        let path = self.items[index].path.clone();
        self.items[index].rating = rating;
        self.rating_change = Some(RatingChange {
            path,
            rating,
            previous,
        });
        self.refilter();
        self.set_status(
            if rating > 0.0 {
                format!("已评分 {rating:.1} / 10")
            } else {
                "已清除评分".to_string()
            },
            false,
        );
    }

    fn change_tracking_at(
        &mut self,
        index: usize,
        status: WatchStatus,
        progress: u32,
        watched_episodes: Vec<u32>,
    ) {
        let item = &mut self.items[index];
        if item.status == status
            && item.progress == progress
            && item.watched_episodes == watched_episodes
        {
            return;
        }
        let change = TrackingChange {
            path: item.path.clone(),
            status,
            progress,
            watched_episodes: watched_episodes.clone(),
            previous_status: item.status,
            previous_progress: item.progress,
            previous_watched_episodes: item.watched_episodes.clone(),
        };
        item.status = status;
        item.progress = progress;
        item.watched_episodes = watched_episodes;
        self.tracking_change = Some(change);
        self.refilter();
        self.set_status(format!("{} · 进度 {progress}", status.label()), false);
    }

    fn cycle_status(&mut self) {
        let Some(item) = self.selected_item() else {
            return;
        };
        let status = item.status.next();
        let limit = self.progress_limit(item);
        let mut watched = item.watched_all();
        if status == WatchStatus::Done && limit > 0 {
            watched.extend(1..=limit);
            watched.sort_unstable();
            watched.dedup();
        }
        if status == WatchStatus::Doing
            && limit > 0
            && watched
                .iter()
                .filter(|&&episode| episode > 0 && episode <= limit)
                .count() as u32
                == limit
            && let Some(index) = watched.iter().rposition(|&episode| episode <= limit)
        {
            watched.remove(index);
        }
        let progress = watched.len() as u32;
        let Some(&index) = self.visible.get(self.selected) else {
            return;
        };
        self.change_tracking_at(index, status, progress, watched);
    }

    fn adjust_progress(&mut self, delta: i32) {
        let Some(&index) = self.visible.get(self.selected) else {
            return;
        };
        let limit = self.progress_limit(&self.items[index]);
        let mut watched = self.items[index].watched_all();
        if delta > 0 {
            if let Some(episode) = (1..=limit).find(|episode| !watched.contains(episode)) {
                watched.push(episode);
                watched.sort_unstable();
            }
        } else if let Some(index) = watched.iter().rposition(|&episode| episode <= limit) {
            watched.remove(index);
        }
        let progress = watched.len() as u32;
        let visible_watched = watched
            .iter()
            .filter(|&&episode| episode > 0 && episode <= limit)
            .count() as u32;
        let status = if limit > 0 && visible_watched == limit {
            WatchStatus::Done
        } else if self.items[index].status == WatchStatus::Done
            || (self.items[index].status == WatchStatus::None && progress > 0)
        {
            WatchStatus::Doing
        } else {
            self.items[index].status
        };
        self.change_tracking_at(index, status, progress, watched);
    }

    pub fn on_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }
        if self.help_open {
            match key.code {
                KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') => self.help_open = false,
                _ => {}
            }
            return;
        }
        if self.progress_open {
            self.on_key_progress(key);
            return;
        }
        if self.detail_open {
            self.on_key_detail(key);
            return;
        }
        match self.mode {
            Mode::Normal => self.on_key_normal(key),
            Mode::Search => self.on_key_search(key),
            Mode::OnlineSearch => self.on_key_online_search(key),
        }
    }

    fn on_key_progress(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.progress_open = false;
                self.progress_path = None;
            }
            KeyCode::Char(' ') | KeyCode::Enter => {
                self.toggle_progress_episode(self.progress_cursor as u32 + 1);
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_progress_cursor(self.progress_columns.max(1) as isize);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_progress_cursor(-(self.progress_columns.max(1) as isize));
            }
            KeyCode::Char('h') | KeyCode::Left => self.move_progress_cursor(-1),
            KeyCode::Char('l') | KeyCode::Right => self.move_progress_cursor(1),
            KeyCode::Char('g') | KeyCode::Home => self.progress_cursor = 0,
            KeyCode::Char('G') | KeyCode::End => {
                self.progress_cursor = self.progress_total().saturating_sub(1) as usize;
            }
            KeyCode::Char('a') => self.set_all_progress(true),
            KeyCode::Char('c') => self.set_all_progress(false),
            _ => {}
        }
    }

    fn on_key_detail(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.detail_open = false;
                self.online_detail_target = None;
                self.request_online_detail = None;
                self.online_detail_loading = false;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.detail_scroll = self.detail_scroll.saturating_add(1)
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.detail_scroll = self.detail_scroll.saturating_sub(1)
            }
            KeyCode::Char('g') | KeyCode::Home => self.detail_scroll = 0,
            KeyCode::Char('G') | KeyCode::End => self.detail_scroll = u16::MAX,
            KeyCode::Char('e') => self.open_progress(),
            KeyCode::Char('l') => self.bind_selected_online(),
            KeyCode::Char('o') => {
                if let Some(meta) = &self.online_detail {
                    self.open_url_requested =
                        Some(format!("https://bgm.tv/subject/{}", meta.bgm_id));
                }
            }
            _ => {}
        }
    }

    fn on_key_normal(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            KeyCode::Tab => self.switch_view(),
            KeyCode::Char('?') => self.help_open = true,
            KeyCode::Char('j') | KeyCode::Down => match self.view {
                View::Library => self.move_selection(1),
                View::Bangumi => self.move_online_selection(1),
                View::Calendar => self.move_calendar_selection(1),
            },
            KeyCode::Char('k') | KeyCode::Up => match self.view {
                View::Library => self.move_selection(-1),
                View::Bangumi => self.move_online_selection(-1),
                View::Calendar => self.move_calendar_selection(-1),
            },
            KeyCode::Char('g') | KeyCode::Home => match self.view {
                View::Library => self.jump(false),
                View::Bangumi => self.jump_online(false),
                View::Calendar => {
                    self.calendar_selected = 0;
                    self.sync_calendar_state();
                }
            },
            KeyCode::Char('G') | KeyCode::End => match self.view {
                View::Library => self.jump(true),
                View::Bangumi => self.jump_online(true),
                View::Calendar => {
                    self.calendar_selected = self.calendar_items().len().saturating_sub(1);
                    self.sync_calendar_state();
                }
            },
            KeyCode::Char('/') => match self.view {
                View::Library => {
                    self.mode = Mode::Search;
                    self.query.clear();
                    self.selected = 0;
                    self.refilter();
                }
                View::Bangumi | View::Calendar => {
                    self.view = View::Bangumi;
                    self.mode = Mode::OnlineSearch;
                }
            },
            KeyCode::Enter => match self.view {
                View::Library => self.open_requested = true,
                View::Bangumi | View::Calendar => {
                    if self.selected_online().is_none() {
                        if self.view == View::Bangumi {
                            self.request_page(0);
                        } else if self.calendar_days.is_empty() {
                            self.request_calendar_now();
                        }
                    } else if self.online_loading && self.view == View::Bangumi {
                        self.set_status("在线结果加载中，请稍候", false);
                    } else {
                        self.request_detail();
                    }
                }
            },
            KeyCode::Char('r') => match self.view {
                View::Library => self.rescan_requested = true,
                View::Bangumi => self.request_page(0),
                View::Calendar => self.request_calendar_now(),
            },
            KeyCode::Char('f') if self.view == View::Library => {
                self.kind_filter = self.kind_filter.next();
                self.selected = 0;
                self.refilter();
                self.set_status(format!("类型筛选: {}", self.kind_filter.label()), false);
            }
            KeyCode::Char('s') if self.view == View::Library => {
                self.sort = self.sort.next();
                self.refilter();
                self.set_status(format!("排序: {}", self.sort.label()), false);
            }
            KeyCode::Char('x') if self.view == View::Library => {
                self.query.clear();
                self.kind_filter = LocalFilter::All;
                self.refilter();
                self.set_status("已清除搜索与筛选", false);
            }
            KeyCode::Char('w') if self.view == View::Library => self.cycle_status(),
            KeyCode::Char(']') if self.view == View::Library => self.adjust_progress(1),
            KeyCode::Char('[') if self.view == View::Library => self.adjust_progress(-1),
            KeyCode::Char(c @ '0'..='9') if self.view == View::Library => {
                let rating = if c == '0' {
                    10.0
                } else {
                    c.to_digit(10).unwrap_or(0) as f32
                };
                self.rate_selected(rating);
            }
            KeyCode::Backspace | KeyCode::Delete if self.view == View::Library => {
                self.rate_selected(0.0)
            }
            KeyCode::Char('m') if self.view == View::Library => self.request_meta = true,
            KeyCode::Char('M') if self.view == View::Library => self.request_all_meta = true,
            KeyCode::Char('e') if self.view == View::Library => self.open_progress(),
            KeyCode::Char('h') if self.view == View::Calendar => {
                self.select_calendar_day(self.calendar_day.saturating_sub(1));
            }
            KeyCode::Char('l') if self.view == View::Calendar => {
                self.select_calendar_day((self.calendar_day + 1).min(7));
            }
            KeyCode::Char(day @ '1'..='7') if self.view == View::Calendar => {
                self.select_calendar_day(day.to_digit(10).unwrap_or(1) as u8);
            }
            KeyCode::Char('t') if self.view == View::Bangumi => {
                self.online_subject_type = match self.online_subject_type {
                    2 => 1,
                    1 => 4,
                    4 => 3,
                    3 => 6,
                    _ => 2,
                };
                self.online_query.clear();
                self.request_page(0);
                self.set_status(
                    format!(
                        "在线类型: {}",
                        crate::bangumi::subject_type_label(self.online_subject_type)
                    ),
                    false,
                );
            }
            KeyCode::Char('n') if self.view == View::Bangumi => {
                let next = self.online_offset.saturating_add(self.online_limit);
                if next < self.online_total as u32 {
                    self.request_page(next);
                }
            }
            KeyCode::Char('p') if self.view == View::Bangumi => {
                self.request_page(self.online_offset.saturating_sub(self.online_limit));
            }
            KeyCode::Char('l') if self.view == View::Bangumi => self.bind_selected_online(),
            KeyCode::Char('o') if self.view == View::Bangumi => {
                if let Some(meta) = self.selected_online() {
                    self.open_url_requested =
                        Some(format!("https://bgm.tv/subject/{}", meta.bgm_id));
                }
            }
            _ => {}
        }
    }

    fn on_key_search(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Enter | KeyCode::Esc => self.mode = Mode::Normal,
            KeyCode::Backspace => {
                self.query.pop();
                self.selected = 0;
                self.refilter();
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.query.clear();
                self.selected = 0;
                self.refilter();
            }
            KeyCode::Up => self.move_selection(-1),
            KeyCode::Down => self.move_selection(1),
            KeyCode::Char(c) => {
                self.query.push(c);
                self.selected = 0;
                self.refilter();
            }
            _ => {}
        }
    }

    fn on_key_online_search(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Enter => {
                self.mode = Mode::Normal;
                self.request_page(0);
            }
            KeyCode::Esc => self.mode = Mode::Normal,
            KeyCode::Backspace => {
                self.online_query.pop();
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.online_query.clear()
            }
            KeyCode::Char(c) => self.online_query.push(c),
            _ => {}
        }
    }
}

fn score_match(
    matcher: &mut Matcher,
    haystack: &str,
    needle: &str,
    hay_buf: &mut Vec<char>,
    needle_buf: &mut Vec<char>,
) -> Option<u32> {
    let needle = Utf32Str::new(needle, needle_buf);
    matcher
        .fuzzy_match(Utf32Str::new(haystack, hay_buf), needle)
        .map(u32::from)
}

#[cfg(test)]
impl App {
    pub fn demo() -> Self {
        Self::new(demo_items())
    }
}

#[cfg(test)]
fn demo_items() -> Vec<Item> {
    let mk = |title: &str, kind, tags: &[&str], size_mb, rating, path: &str, added: &str| Item {
        title: title.to_string(),
        kind,
        tags: tags.iter().map(|tag| tag.to_string()).collect(),
        size_mb,
        files: 12,
        rating,
        status: WatchStatus::None,
        progress: 0,
        watched_episodes: Vec::new(),
        path: path.into(),
        added: added.to_string(),
    };

    vec![
        mk(
            "葬送的芙莉莲 S01",
            Kind::Anime,
            &["奇幻", "治愈"],
            12_400,
            9.3,
            r"D:\ACG\Anime\Frieren\S01",
            "2026-09-12",
        ),
        mk(
            "赛博朋克：边缘行者",
            Kind::Anime,
            &["科幻", "致郁"],
            8_900,
            9.0,
            r"D:\ACG\Anime\Edgerunners",
            "2026-05-03",
        ),
        mk(
            "孤独摇滚！",
            Kind::Anime,
            &["日常", "音乐"],
            6_100,
            9.1,
            r"D:\ACG\Anime\Bocchi",
            "2025-12-21",
        ),
        mk(
            "电锯人 1-97",
            Kind::Manga,
            &["战斗", "猎奇"],
            1_800,
            8.5,
            r"D:\ACG\Manga\ChainsawMan",
            "2026-02-14",
        ),
        mk(
            "YOASOBI Selection",
            Kind::Music,
            &["J-POP", "流行"],
            680,
            8.9,
            r"D:\ACG\Music\YOASOBI",
            "2026-03-08",
        ),
        mk(
            "ATRI -My Dear Moments-",
            Kind::Galgame,
            &["泣系", "科幻"],
            5_800,
            8.7,
            r"D:\ACG\Galgame\ATRI",
            "2026-01-06",
        ),
        mk(
            "doro 表情包 合集",
            Kind::Emote,
            &["梗", "可爱"],
            42,
            8.0,
            r"D:\ACG\Emote\doro",
            "2026-10-01",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bangumi::{Episode, Meta};
    use crossterm::event::{KeyCode, KeyEvent};

    fn episode() -> Episode {
        Episode {
            id: 1,
            sort: 1.0,
            name: String::new(),
            name_cn: "第一集".into(),
            airdate: String::new(),
            duration: String::new(),
            desc: String::new(),
        }
    }

    #[test]
    fn f_cycles_through_all_media_kinds() {
        let mut app = App::demo();
        for kind in Kind::ALL {
            app.on_key(KeyEvent::from(KeyCode::Char('f')));
            assert_eq!(app.kind_filter, LocalFilter::Kind(kind));
            assert!(!app.visible.is_empty());
            assert!(
                app.visible
                    .iter()
                    .all(|&index| app.items[index].kind == kind)
            );
        }
        app.on_key(KeyEvent::from(KeyCode::Char('f')));
        assert_eq!(app.kind_filter, LocalFilter::All);
        assert_eq!(app.visible.len(), app.items.len());
    }

    #[test]
    fn stale_meta_requests_are_rejected_after_rebinding() {
        let mut app = App::demo();
        let path = app.items[0].path.clone();
        let first = app.begin_meta(&path);
        let second = app.begin_meta(&path);
        assert!(!app.accepts_meta(&path, first));
        assert!(app.accepts_meta(&path, second));
        assert_eq!(app.finish_meta(&path, first), 1);
        assert!(app.pending_meta.contains(&path));
        app.invalidate_meta(&path);
        assert!(!app.accepts_meta(&path, second));
        assert!(!app.pending_meta.contains(&path));
    }

    #[test]
    fn progress_edits_preserve_episodes_outside_current_limit() {
        let mut items = demo_items();
        items.truncate(1);
        items[0].files = 100;
        items[0].status = WatchStatus::Doing;
        items[0].progress = 100;
        let path = items[0].path.clone();
        let mut app = App::new(items);
        app.insert_meta(
            path,
            Meta {
                subject_type: 2,
                total_episodes: 10,
                ..Meta::default()
            },
        );
        app.adjust_progress(1);
        assert_eq!(app.items[0].progress, 100);
        assert_eq!(app.items[0].watched_all(), (1..=100).collect::<Vec<_>>());
    }

    #[test]
    fn shrinking_online_episodes_clamps_cursor_and_rejects_out_of_range_edits() {
        let mut items = demo_items();
        items.truncate(1);
        items[0].files = 100;
        items[0].status = WatchStatus::Doing;
        items[0].progress = 2;
        items[0].watched_episodes = vec![1, 100];
        let path = items[0].path.clone();
        let meta = Meta {
            bgm_id: 400_602,
            subject_type: 2,
            total_episodes: 100,
            ..Meta::default()
        };
        let mut app = App::new(items);
        app.insert_meta(path, meta.clone());
        app.online_detail = Some(meta);
        app.detail_open = true;
        app.online_episodes = vec![episode(); 100];
        app.open_progress();
        app.progress_cursor = 99;
        app.set_online_episodes(400_602, vec![episode(); 10]);
        assert_eq!(app.progress_cursor, 9);
        app.toggle_progress_episode(100);
        assert_eq!(app.items[0].watched_episodes, vec![1, 100]);
        assert!(app.take_tracking_change().is_none());
        app.toggle_progress_episode(10);
        assert_eq!(app.items[0].watched_episodes, vec![1, 10, 100]);
        assert_eq!(app.items[0].progress, 3);
    }

    #[test]
    fn detail_progress_prefers_the_local_anchor_for_duplicate_bindings() {
        let mut items = demo_items();
        items.truncate(2);
        let first = items[0].path.clone();
        let second = items[1].path.clone();
        let meta = Meta {
            bgm_id: 400_602,
            subject_type: 2,
            total_episodes: 12,
            ..Meta::default()
        };
        let mut app = App::new(items);
        app.insert_meta(first, meta.clone());
        app.insert_meta(second.clone(), meta.clone());
        app.selected = 1;
        app.list_state.select(Some(1));
        app.on_key(KeyEvent::from(KeyCode::Tab));
        app.online_detail = Some(meta);
        app.detail_open = true;
        app.on_key(KeyEvent::from(KeyCode::Char('e')));
        assert_eq!(app.progress_path.as_deref(), Some(second.as_path()));
        app.on_key(KeyEvent::from(KeyCode::Char(' ')));
        let change = app.take_tracking_change().unwrap();
        assert_eq!(change.path, second);
    }
}
