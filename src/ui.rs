use std::path::PathBuf;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::prelude::Stylize;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph, Scrollbar,
    ScrollbarOrientation, ScrollbarState, Wrap,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, LocalFilter, Mode, View};
use crate::bangumi::{Episode, Meta, subject_type_label};
use crate::model::{Item, Kind, WatchStatus};

const ACCENT: Color = Color::Rgb(0xF4, 0xA6, 0xC8);
const ACCENT_DIM: Color = Color::Rgb(0xB9, 0x78, 0x9A);
const CYAN: Color = Color::Rgb(0x8F, 0xCB, 0xD3);
const GOLD: Color = Color::Rgb(0xF2, 0xCF, 0x88);
const TEXT: Color = Color::Rgb(0xF2, 0xEE, 0xF5);
const MUTED: Color = Color::Rgb(0x9A, 0x94, 0xA8);
const DIM: Color = Color::Rgb(0x6E, 0x68, 0x7C);
const SELECT_BG: Color = Color::Rgb(0x35, 0x26, 0x3A);
const LINE: Color = Color::Rgb(0x3A, 0x34, 0x48);
const ERROR: Color = Color::Rgb(0xF1, 0x9A, 0x9A);
const GREEN: Color = Color::Rgb(0xA8, 0xD8, 0xB9);
const BG: Color = Color::Rgb(0x14, 0x13, 0x1C);
const PANEL_BG: Color = Color::Rgb(0x1B, 0x19, 0x24);

pub fn draw(frame: &mut Frame, app: &mut App) {
    paint_background(frame);
    if app.help_open {
        draw_help(frame);
        return;
    }
    if app.progress_open {
        draw_progress(frame, app);
        return;
    }
    if app.detail_open {
        draw_online_detail(frame, app);
        return;
    }

    let [header, rule, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(6),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    draw_header(frame, header, app);
    frame.render_widget(
        Paragraph::new("─".repeat(rule.width as usize)).style(Style::new().fg(LINE)),
        rule,
    );
    let [list_area, side] =
        Layout::horizontal([Constraint::Percentage(48), Constraint::Min(24)]).areas(body);
    let [cover_area, detail_area, stats_area] = Layout::vertical([
        Constraint::Length(9),
        Constraint::Min(6),
        Constraint::Length(8),
    ])
    .areas(side);

    draw_cover(frame, cover_area, app);
    match app.view {
        View::Library => {
            draw_list(frame, list_area, app);
            draw_local_detail(frame, detail_area, app);
            draw_stats(frame, stats_area, app);
        }
        View::Bangumi => {
            draw_online_list(frame, list_area, app);
            draw_online_summary(frame, detail_area, app);
            draw_online_stats(frame, stats_area, app);
        }
        View::Calendar => {
            draw_calendar_list(frame, list_area, app);
            draw_online_summary(frame, detail_area, app);
            draw_calendar_stats(frame, stats_area, app);
        }
    }
    draw_footer(frame, footer, app);
}

fn paint_background(frame: &mut Frame) {
    let area = frame.area();
    frame.render_widget(Block::new().style(Style::new().bg(BG)), area);
}

fn keycap(key: &str) -> Span<'static> {
    Span::styled(
        format!(" {key} "),
        Style::new()
            .fg(TEXT)
            .bg(SELECT_BG)
            .add_modifier(Modifier::BOLD),
    )
}

fn panel(title: &str, active: bool) -> Block<'static> {
    Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(if active { ACCENT_DIM } else { LINE }))
        .style(Style::new().bg(PANEL_BG))
        .padding(ratatui::widgets::Padding::horizontal(1))
        .title(Line::from(Span::styled(
            format!(" {title} "),
            Style::new()
                .fg(if active { ACCENT } else { MUTED })
                .add_modifier(Modifier::BOLD),
        )))
}

fn tab(label: &str, active: bool) -> Span<'static> {
    Span::styled(
        format!(" {label} "),
        Style::new()
            .fg(if active { Color::Black } else { MUTED })
            .bg(if active { ACCENT } else { Color::Reset })
            .add_modifier(Modifier::BOLD),
    )
}

fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
    let [brand, tabs, counts] = Layout::horizontal([
        Constraint::Length(22),
        Constraint::Min(48),
        Constraint::Length(36),
    ])
    .areas(area);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                " Bangumi RS ",
                Style::new()
                    .fg(Color::Black)
                    .bg(ACCENT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                concat!(" v", env!("CARGO_PKG_VERSION")),
                Style::new().fg(LINE),
            ),
        ])),
        brand,
    );

    let local_tab = tab("本地收藏", app.view == View::Library);
    let online_tab = tab("Bangumi", app.view == View::Bangumi);
    let calendar_tab = tab("每日放送", app.view == View::Calendar);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            local_tab,
            Span::styled(" │ ", Style::new().fg(LINE)),
            online_tab,
            Span::styled(" │ ", Style::new().fg(LINE)),
            calendar_tab,
            Span::styled("  Tab 切换", Style::new().fg(DIM)),
        ])),
        tabs,
    );

    let count = match app.view {
        View::Library => {
            if app.query.trim().is_empty() {
                format!("共 {} 项 · 显示 {}", app.items().len(), app.visible.len())
            } else {
                format!("“{}” 命中 {}", fit(&app.query, 12), app.visible.len())
            }
        }
        View::Bangumi => {
            if app.online_loading {
                "Bangumi 加载中…".to_string()
            } else {
                format!(
                    "共 {} 项 · 第 {} 页",
                    app.online_total,
                    app.online_offset / 30 + 1
                )
            }
        }
        View::Calendar => {
            if app.calendar_loading {
                "每日放送加载中…".to_string()
            } else {
                format!(
                    "{} · {} 项",
                    app.calendar_date(),
                    app.calendar_items().len()
                )
            }
        }
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(count, Style::new().fg(MUTED))).right_aligned()),
        counts,
    );
}

fn draw_cover(frame: &mut Frame, area: Rect, app: &mut App) {
    let block = panel("封面", false);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let selected = match app.view {
        View::Library => app.selected_item().map(|item| {
            (
                item.path.clone(),
                app.meta_for(item).map(|meta| meta.image.clone()),
            )
        }),
        View::Bangumi | View::Calendar => app.online_cover_meta().map(|meta| {
            (
                PathBuf::from(format!("bgm:{}", meta.bgm_id)),
                Some(meta.image.clone()),
            )
        }),
    };
    let Some((path, image)) = selected else {
        render_centered(frame, inner, &["Bangumi RS", "选择一条收藏或 Bangumi 条目"]);
        return;
    };
    let has_image = image.as_deref().is_some_and(|url| !url.is_empty());
    if !has_image {
        let hint = match app.view {
            View::Library => "按 m 获取 Bangumi 资料",
            View::Bangumi | View::Calendar => "该条目没有封面",
        };
        render_centered(frame, inner, &["还没有封面", hint]);
        return;
    }
    if let Some(covers) = app.covers.as_mut()
        && covers.render(frame, inner, &path)
    {
        return;
    }

    let (text, color) = if app.cover_failed.contains(&path) {
        ("封面下载失败".to_string(), ERROR)
    } else if app.covers.is_none() {
        ("封面已禁用".to_string(), MUTED)
    } else {
        (format!("{} 正在下载封面…", spinner(app.tick)), ACCENT_DIM)
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(text, Style::new().fg(color))).centered()),
        inner,
    );
}

fn render_centered(frame: &mut Frame, area: Rect, lines: &[&str]) {
    let mut rendered = vec![Line::from("")];
    for (index, text) in lines.iter().enumerate() {
        rendered.push(Line::from(Span::styled(
            *text,
            Style::new().fg(if index == 0 { MUTED } else { ACCENT_DIM }),
        )));
        if index + 1 < lines.len() {
            rendered.push(Line::from(""));
        }
    }
    frame.render_widget(Paragraph::new(rendered).centered(), area);
}

fn draw_list(frame: &mut Frame, area: Rect, app: &mut App) {
    let title = match app.kind_filter {
        LocalFilter::All => "收藏".to_string(),
        LocalFilter::Kind(kind) => format!("收藏 · {}", kind.label()),
    };
    let block = panel(&title, true).title_bottom(
        Line::from(format!(
            " {} 项 · 排序 {} ",
            app.visible.len(),
            app.sort.label()
        ))
        .right_aligned(),
    );
    if app.visible.is_empty() {
        draw_list_empty(frame, area, block, app);
        return;
    }

    let inner = block.inner(area);
    let scroll = app.visible.len() * 2 > inner.height as usize;
    let content_w = inner
        .width
        .saturating_sub(2)
        .saturating_sub(u16::from(scroll)) as usize;
    let rows: Vec<ListItem> = app
        .visible
        .iter()
        .enumerate()
        .map(|(position, &index)| {
            let item = &app.items()[index];
            let selected = position == app.selected;
            ListItem::new(vec![
                item_first_line(item, app.display_score(item), content_w, selected),
                item_second_line(item, app.progress_limit(item), content_w, selected),
            ])
        })
        .collect();
    let list = List::new(rows)
        .block(block)
        .highlight_symbol(Line::from(Span::styled("▌ ", Style::new().fg(ACCENT))))
        .highlight_style(Style::new().bg(SELECT_BG));
    frame.render_stateful_widget(list, area, &mut app.list_state);

    if scroll && inner.width > 0 {
        let scroll_area = Rect {
            x: inner.x + inner.width - 1,
            y: inner.y,
            width: 1,
            height: inner.height,
        };
        let mut state = ScrollbarState::new(app.visible.len()).position(app.selected);
        frame.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(Some("│"))
                .thumb_symbol("█")
                .style(Style::new().fg(LINE))
                .thumb_style(Style::new().fg(ACCENT)),
            scroll_area,
            &mut state,
        );
    }
}

fn draw_list_empty(frame: &mut Frame, area: Rect, block: Block<'static>, app: &App) {
    let lines = if app.is_library_empty() {
        vec![
            Line::from(""),
            Line::from(Span::styled(
                "还没有收藏数据",
                Style::new().fg(TEXT).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from("支持五类收藏：".fg(MUTED)),
            Line::from("动画 / 书籍 / 音乐".fg(TEXT)),
            Line::from("游戏 / 表情包".fg(TEXT)),
            Line::from(""),
            Line::from("放入目录后按 r 扫描".fg(MUTED)),
            Line::from("f 可循环切换分类".fg(MUTED)),
            Line::from("Tab 浏览 Bangumi".fg(MUTED)),
        ]
    } else {
        vec![
            Line::from(""),
            Line::from(Span::styled(
                "没有匹配的条目",
                Style::new().fg(TEXT).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from("按 / 搜索，f 切换类型，x 清除筛选".fg(MUTED)),
        ]
    };
    frame.render_widget(Paragraph::new(lines).centered().block(block), area);
}

fn item_first_line(item: &Item, score: f32, width: usize, selected: bool) -> Line<'static> {
    let badge = format!(" {} ", item.kind.label());
    let badge_w = cell_width(&badge);
    let score_text = if score > 0.0 {
        format!("★{score:.1} ")
    } else {
        "— ".to_string()
    };
    let score_w = cell_width(&score_text);
    let title_w = width.saturating_sub(badge_w + 2 + score_w);
    let title = fit(&item.title, title_w);
    let gap = width.saturating_sub(badge_w + 1 + cell_width(&title) + score_w);
    let badge_style = if selected {
        Style::new().fg(item.kind.accent())
    } else {
        Style::new().fg(Color::Black).bg(item.kind.accent())
    };
    Line::from(vec![
        Span::styled(badge, badge_style),
        Span::raw(" "),
        Span::styled(title, Style::new().fg(TEXT).add_modifier(Modifier::BOLD)),
        Span::raw(" ".repeat(gap)),
        Span::styled(
            score_text,
            Style::new().fg(if score > 0.0 { GOLD } else { MUTED }),
        ),
    ])
}

fn item_second_line(item: &Item, limit: u32, width: usize, selected: bool) -> Line<'static> {
    let progress = if limit > 0 {
        format!("{}/{}", item.progress.min(limit), limit)
    } else {
        item.progress.to_string()
    };
    let tags = if item.tags.is_empty() || (limit > 0 && width < 72) {
        String::new()
    } else {
        format!(" · {}", item.tags.join(" · "))
    };
    let bar = if width >= 40 && limit > 0 {
        let current = item.watched(limit).len() as u32;
        format!("  {}", mini_bar(current, limit, 8))
    } else {
        String::new()
    };
    let left = format!(" {} {progress}{bar}{tags}", item.status.label());
    let info = format!("{} 个文件 · {}", item.files, item.size_label());
    let info_w = cell_width(&info);
    let left = fit(&left, width.saturating_sub(info_w + 3).max(4));
    let gap = width.saturating_sub(cell_width(&left) + info_w).max(2);
    Line::from(vec![
        Span::styled("●", Style::new().fg(status_color(item.status))),
        Span::styled(left, Style::new().fg(if selected { TEXT } else { MUTED })),
        Span::raw(" ".repeat(gap.saturating_sub(2))),
        Span::styled(info, Style::new().fg(if selected { MUTED } else { DIM })),
    ])
}

fn draw_local_detail(frame: &mut Frame, area: Rect, app: &App) {
    let block = panel("详情", false);
    let Some(item) = app.selected_item() else {
        frame.render_widget(
            Paragraph::new("选中一条收藏查看详情")
                .centered()
                .style(Style::new().fg(MUTED))
                .block(block),
            area,
        );
        return;
    };

    let inner_w = area.width.saturating_sub(4) as usize;
    let score = app.display_score(item);
    let limit = app.progress_limit(item);
    let badge = format!(" {} ", item.kind.label());
    let title = fit(&item.title, inner_w.saturating_sub(cell_width(&badge) + 1));
    let progress_visual = if inner_w >= 44 && limit > 0 {
        format!("  {}", mini_bar(item.watched(limit).len() as u32, limit, 8))
    } else {
        String::new()
    };
    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                title.clone(),
                Style::new().fg(TEXT).add_modifier(Modifier::BOLD),
            ),
            Span::raw(" ".repeat(inner_w.saturating_sub(cell_width(&title) + cell_width(&badge)))),
            Span::styled(badge, Style::new().fg(Color::Black).bg(item.kind.accent())),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled("状态 ", MUTED),
            Span::styled(item.status.label(), status_color(item.status)),
            Span::styled("  进度 ", MUTED),
            Span::styled(
                if limit > 0 {
                    format!("{} / {}", item.progress, limit)
                } else {
                    item.progress.to_string()
                },
                TEXT,
            ),
            Span::styled(progress_visual, Style::new().fg(status_color(item.status))),
            Span::styled("  [ ] 调整", DIM),
            Span::styled("  e 单集", ACCENT_DIM),
        ]),
        Line::from(vec![
            Span::styled("大小 ", MUTED),
            Span::styled(pad_cells(&item.size_label(), 12), TEXT),
            Span::styled("文件 ", MUTED),
            Span::styled(format!("{} 个", item.files), TEXT),
        ]),
        Line::from(vec![
            Span::styled("加入 ", MUTED),
            Span::styled(item.added.clone(), TEXT),
            Span::styled("  评分 ", MUTED),
            Span::styled(
                if score > 0.0 {
                    format!("{} {:.1}", stars(score), score)
                } else {
                    "— 按 1-9 打分".to_string()
                },
                if score > 0.0 { GOLD } else { MUTED },
            ),
        ]),
    ];
    if !item.tags.is_empty() {
        lines.push(Line::from(vec![
            Span::styled("标签 ", MUTED),
            Span::styled(item.tags.join(" · "), ACCENT_DIM),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled("路径 ", MUTED),
        Span::styled(item.path.display().to_string(), Color::Gray),
    ]));
    lines.push(Line::from(""));

    match app.meta_for(item) {
        Some(meta) => {
            lines.push(section("BANGUMI", inner_w));
            lines.push(Line::from(vec![
                Span::styled(
                    meta.display_name(),
                    Style::new().fg(TEXT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(
                        "  ★{:.1}{}",
                        meta.score,
                        if meta.rank > 0 {
                            format!("  #{}", meta.rank)
                        } else {
                            String::new()
                        }
                    ),
                    GOLD,
                ),
            ]));
            let mut facts = vec![subject_type_label(meta.subject_type).to_string()];
            if !meta.date.is_empty() {
                facts.push(meta.date.clone());
            }
            if meta.total_units() > 0 {
                facts.push(format!("{} {}", meta.total_units(), meta.unit_label()));
            }
            if meta.nsfw {
                facts.push("NSFW".to_string());
            }
            lines.push(Line::from(Span::styled(facts.join(" · "), MUTED)));
            if !meta.tags.is_empty() {
                lines.push(Line::from(Span::styled(
                    fit(&meta.tags.join(" · "), inner_w),
                    ACCENT_DIM,
                )));
            }
            lines.push(Line::from(Span::styled(
                format!("bgm.tv/subject/{}", meta.bgm_id),
                MUTED,
            )));
            if !meta.summary.is_empty() {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    truncate(&meta.summary, 180),
                    Color::Gray,
                )));
            }
        }
        None if app.is_meta_pending(item) => {
            lines.push(section("BANGUMI", inner_w));
            lines.push(Line::from(Span::styled(
                format!("{} 正在查询…", spinner(app.tick)),
                ACCENT_DIM,
            )));
        }
        None => {
            lines.push(section("BANGUMI", inner_w));
            lines.push(Line::from(vec![
                Span::styled("按 m 拉取资料", ACCENT_DIM),
                Span::styled("，M 批量补齐", MUTED),
            ]));
        }
    }
    frame.render_widget(
        Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
        area,
    );
}

fn draw_stats(frame: &mut Frame, area: Rect, app: &App) {
    let rows: Vec<(Kind, usize, u64)> = Kind::ALL
        .iter()
        .map(|&kind| {
            let mut count = 0;
            let mut size = 0;
            for &index in &app.visible {
                let item = &app.items()[index];
                if item.kind == kind {
                    count += 1;
                    size += item.size_mb;
                }
            }
            (kind, count, size)
        })
        .collect();
    let max = rows.iter().map(|(_, count, _)| *count).max().unwrap_or(0);
    let bar_w = 8;
    let mut lines = Vec::with_capacity(rows.len());
    for (kind, count, size) in rows {
        let filled = if count == 0 || max == 0 {
            0
        } else {
            (count * bar_w).div_ceil(max).max(1)
        };
        lines.push(Line::from(vec![
            Span::styled(pad_cells(kind.label(), 8), Style::new().fg(kind.accent())),
            Span::styled(format!("{count:>2} 项 "), Style::new().fg(TEXT)),
            Span::styled("█".repeat(filled), Style::new().fg(kind.accent())),
            Span::styled("░".repeat(bar_w - filled), Style::new().fg(LINE)),
            Span::styled(format!(" {}", pad_left(&total_size_label(size), 7)), MUTED),
        ]));
    }
    frame.render_widget(Paragraph::new(lines).block(panel("概览", false)), area);
}

fn draw_online_list(frame: &mut Frame, area: Rect, app: &mut App) {
    let empty = if app.online_loading {
        vec![
            Line::from(""),
            Line::from(format!("{} 正在访问 Bangumi…", spinner(app.tick)).fg(ACCENT_DIM)),
        ]
    } else {
        vec![
            Line::from(""),
            Line::from(
                "在线搜索 Bangumi 条目"
                    .fg(TEXT)
                    .add_modifier(Modifier::BOLD),
            ),
            Line::from(""),
            Line::from("按 / 输入关键词，Enter 搜索".fg(MUTED)),
            Line::from("t 切换类型 · Enter 浏览排行".fg(MUTED)),
            Line::from("Tab 查看每日放送".fg(MUTED)),
        ]
    };
    draw_meta_list(
        frame,
        area,
        &format!("Bangumi · {}", subject_type_label(app.online_subject_type)),
        &app.online,
        app.online_selected,
        &mut app.online_state,
        empty,
    );
}

fn draw_calendar_list(frame: &mut Frame, area: Rect, app: &mut App) {
    let weekday = app
        .calendar_days
        .iter()
        .find(|day| day.weekday.id == app.calendar_day)
        .map_or("每日放送", |day| day.weekday.cn.as_str());
    let empty = if app.calendar_loading {
        vec![
            Line::from(""),
            Line::from(format!("{} 正在获取每日放送…", spinner(app.tick)).fg(ACCENT_DIM)),
        ]
    } else if app.calendar_days.is_empty() {
        vec![
            Line::from(""),
            Line::from("按 r 加载 Bangumi 每日放送".fg(MUTED)),
            Line::from("Tab 返回在线浏览".fg(MUTED)),
        ]
    } else {
        vec![
            Line::from(""),
            Line::from("这一天暂无放送".fg(MUTED)),
            Line::from("h/l 或 1-7 切换星期".fg(MUTED)),
        ]
    };
    let items = app
        .calendar_days
        .iter()
        .find(|day| day.weekday.id == app.calendar_day)
        .map_or(&[][..], |day| day.items.as_slice());
    if area.height >= 6 {
        let [weekdays, list] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).areas(area);
        let names = ["一", "二", "三", "四", "五", "六", "日"];
        let mut spans = Vec::new();
        for (index, name) in names.iter().enumerate() {
            let id = index as u8 + 1;
            let count = app
                .calendar_days
                .iter()
                .find(|day| day.weekday.id == id)
                .map_or(0, |day| day.items.len());
            let active = id == app.calendar_day;
            let style = if active {
                Style::new()
                    .fg(Color::Black)
                    .bg(ACCENT)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(if id >= 6 { CYAN } else { MUTED })
            };
            spans.push(Span::styled(format!(" {name}{count} "), style));
            if id < 7 {
                spans.push(Span::raw(" "));
            }
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::new().bg(PANEL_BG)),
            weekdays,
        );
        draw_meta_list(
            frame,
            list,
            &format!("每日放送 · {weekday}"),
            items,
            app.calendar_selected,
            &mut app.calendar_state,
            empty,
        );
    } else {
        draw_meta_list(
            frame,
            area,
            &format!("每日放送 · {weekday}"),
            items,
            app.calendar_selected,
            &mut app.calendar_state,
            empty,
        );
    }
}

fn draw_meta_list(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    items: &[Meta],
    selected: usize,
    state: &mut ListState,
    empty: Vec<Line<'static>>,
) {
    let block = panel(title, true)
        .title_bottom(Line::from(format!(" {} 项 ", items.len())).right_aligned());
    if items.is_empty() {
        frame.render_widget(Paragraph::new(empty).centered().block(block), area);
        return;
    }

    let inner = block.inner(area);
    let scroll = items.len() * 2 > inner.height as usize;
    let content_w = inner
        .width
        .saturating_sub(2)
        .saturating_sub(u16::from(scroll)) as usize;
    let rows: Vec<ListItem> = items
        .iter()
        .enumerate()
        .map(|(position, meta)| {
            let selected = position == selected;
            ListItem::new(vec![
                online_first_line(meta, content_w, selected),
                online_second_line(meta, content_w, selected),
            ])
        })
        .collect();
    let list = List::new(rows)
        .block(block)
        .highlight_symbol(Line::from(Span::styled("▌ ", Style::new().fg(ACCENT))))
        .highlight_style(Style::new().bg(SELECT_BG));
    frame.render_stateful_widget(list, area, state);
    if scroll && inner.width > 0 {
        let scroll_area = Rect {
            x: inner.x + inner.width - 1,
            y: inner.y,
            width: 1,
            height: inner.height,
        };
        let mut state = ScrollbarState::new(items.len()).position(selected);
        frame.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(Some("│"))
                .thumb_symbol("█")
                .style(Style::new().fg(LINE))
                .thumb_style(Style::new().fg(ACCENT)),
            scroll_area,
            &mut state,
        );
    }
}

fn online_first_line(meta: &Meta, width: usize, selected: bool) -> Line<'static> {
    let badge = format!(" {} ", subject_type_label(meta.subject_type));
    let badge_w = cell_width(&badge);
    let score = if meta.score > 0.0 {
        format!("★{:.1} ", meta.score)
    } else {
        "— ".to_string()
    };
    let score_w = cell_width(&score);
    let title = fit(
        meta.display_name(),
        width.saturating_sub(badge_w + score_w + 2),
    );
    let gap = width.saturating_sub(badge_w + 1 + cell_width(&title) + score_w);
    let badge_style = if selected {
        Style::new().fg(ACCENT)
    } else {
        Style::new().fg(Color::Black).bg(ACCENT_DIM)
    };
    Line::from(vec![
        Span::styled(badge, badge_style),
        Span::raw(" "),
        Span::styled(title, Style::new().fg(TEXT).add_modifier(Modifier::BOLD)),
        Span::raw(" ".repeat(gap)),
        Span::styled(
            score,
            Style::new().fg(if meta.score > 0.0 { GOLD } else { MUTED }),
        ),
    ])
}

fn online_second_line(meta: &Meta, width: usize, selected: bool) -> Line<'static> {
    let mut facts = Vec::new();
    if !meta.date.is_empty() {
        facts.push(meta.date.clone());
    }
    if meta.rank > 0 {
        facts.push(format!("排名 #{}", meta.rank));
    }
    if meta.total_units() > 0 {
        facts.push(format!("{} {}", meta.total_units(), meta.unit_label()));
    }
    if meta.nsfw {
        facts.push("NSFW".to_string());
    }
    if !meta.tags.is_empty() {
        facts.push(
            meta.tags
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(" · "),
        );
    }
    let text = format!(" {}", facts.join(" · "));
    Line::from(Span::styled(
        fit(&text, width),
        Style::new().fg(if selected { MUTED } else { DIM }),
    ))
}

fn draw_online_summary(frame: &mut Frame, area: Rect, app: &App) {
    let block = panel(
        if app.view == View::Calendar {
            "放送预览"
        } else {
            "条目预览"
        },
        false,
    );
    let Some(meta) = app.selected_online() else {
        frame.render_widget(
            Paragraph::new(if app.view == View::Calendar {
                "选择一天的放送条目"
            } else {
                "选择搜索结果查看条目"
            })
            .centered()
            .style(Style::new().fg(MUTED))
            .block(block),
            area,
        );
        return;
    };
    let inner_w = area.width.saturating_sub(4) as usize;
    let mut lines = vec![
        Line::from(Span::styled(
            fit(meta.display_name(), inner_w),
            Style::new().fg(TEXT).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                format!(" {} ", subject_type_label(meta.subject_type)),
                Style::new()
                    .fg(Color::Black)
                    .bg(CYAN)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!(" {} {:.1} ", stars(meta.score), meta.score), GOLD),
            if meta.rank > 0 {
                Span::styled(format!(" #{} ", meta.rank), MUTED)
            } else {
                Span::raw("")
            },
        ]),
    ];
    if !meta.date.is_empty() {
        lines.push(Line::from(vec![
            Span::styled("日期 ", MUTED),
            Span::styled(meta.date.clone(), TEXT),
        ]));
    }
    if meta.total_units() > 0 {
        lines.push(Line::from(vec![
            Span::styled("数量 ", MUTED),
            Span::styled(
                format!("{} {}", meta.total_units(), meta.unit_label()),
                TEXT,
            ),
        ]));
    }
    if !meta.tags.is_empty() {
        lines.push(Line::from(Span::styled(
            fit(&format!("标签 {}", meta.tags.join(" · ")), inner_w),
            ACCENT_DIM,
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        format!("bgm.tv/subject/{}", meta.bgm_id),
        MUTED,
    )));
    if !meta.summary.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            truncate(&meta.summary, 120),
            Color::Gray,
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        keycap("Enter"),
        Span::styled(" 详情  ", MUTED),
        keycap("l"),
        Span::styled(" 绑定本地  ", MUTED),
        keycap("o"),
        Span::styled(" 网页", MUTED),
    ]));
    frame.render_widget(
        Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
        area,
    );
}

fn draw_online_stats(frame: &mut Frame, area: Rect, app: &App) {
    let total = app.online_total;
    let shown = app.online.len();
    let start = if shown == 0 { 0 } else { app.online_offset + 1 };
    let end = app.online_offset + shown as u32;
    let rated = app.online.iter().filter(|meta| meta.score > 0.0).count();
    let avg = if rated == 0 {
        0.0
    } else {
        app.online
            .iter()
            .filter(|meta| meta.score > 0.0)
            .map(|meta| meta.score)
            .sum::<f32>()
            / rated as f32
    };
    let lines = vec![
        Line::from(vec![
            Span::styled("结果 ", MUTED),
            Span::styled(format!("{start}-{end} / {total}"), TEXT),
        ]),
        Line::from(vec![
            Span::styled("均分 ", MUTED),
            Span::styled(
                if rated > 0 {
                    format!("{avg:.2}")
                } else {
                    "—".into()
                },
                GOLD,
            ),
            Span::styled("  类型 ", MUTED),
            Span::styled(subject_type_label(app.online_subject_type), TEXT),
        ]),
        Line::from(vec![
            Span::styled("n/p ", ACCENT),
            Span::styled("翻页  ", MUTED),
            Span::styled("t ", ACCENT),
            Span::styled("类型  ", MUTED),
            Span::styled("r ", ACCENT),
            Span::styled("刷新", MUTED),
        ]),
    ];
    frame.render_widget(Paragraph::new(lines).block(panel("在线浏览", false)), area);
}

fn draw_calendar_stats(frame: &mut Frame, area: Rect, app: &App) {
    let items = app.calendar_items();
    let rated = items.iter().filter(|meta| meta.score > 0.0).count();
    let avg = if rated == 0 {
        0.0
    } else {
        items
            .iter()
            .filter(|meta| meta.score > 0.0)
            .map(|meta| meta.score)
            .sum::<f32>()
            / rated as f32
    };
    let mut week = vec![Span::raw(" ")];
    for day in 1..=7 {
        let label = match day {
            1 => "一",
            2 => "二",
            3 => "三",
            4 => "四",
            5 => "五",
            6 => "六",
            _ => "日",
        };
        week.push(Span::styled(
            format!(" {day}{label} "),
            Style::new()
                .fg(if day == app.calendar_day {
                    Color::Black
                } else {
                    MUTED
                })
                .bg(if day == app.calendar_day {
                    ACCENT
                } else {
                    Color::Reset
                }),
        ));
    }
    let lines = vec![
        Line::from(vec![
            Span::styled("日期 ", MUTED),
            Span::styled(app.calendar_date(), TEXT),
            Span::styled("  UTC+8", DIM),
        ]),
        Line::from(week),
        Line::from(vec![
            Span::styled("放送 ", MUTED),
            Span::styled(format!("{} 项", items.len()), TEXT),
            Span::styled("  均分 ", MUTED),
            Span::styled(
                if rated > 0 {
                    format!("{avg:.2}")
                } else {
                    "—".into()
                },
                GOLD,
            ),
        ]),
        Line::from(vec![
            Span::styled("h/l ", ACCENT),
            Span::styled("切换日  ", MUTED),
            Span::styled("1-7 ", ACCENT),
            Span::styled("选星期  ", MUTED),
            Span::styled("r ", ACCENT),
            Span::styled("刷新", MUTED),
        ]),
    ];
    frame.render_widget(Paragraph::new(lines).block(panel("每日放送", false)), area);
}

fn draw_online_detail(frame: &mut Frame, app: &App) {
    let area = frame.area();
    let block = panel("Bangumi 条目详情", true).title_bottom(
        Line::from(" Esc/q 返回 · j/k 滚动 · e 单集 · l 绑定 · o 网页 ").right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(meta) = &app.online_detail else {
        let (message, color) = if app.status_is_error {
            (
                app.status.clone().unwrap_or_else(|| "获取详情失败".into()),
                ERROR,
            )
        } else {
            (format!("{} 正在获取详情…", spinner(app.tick)), ACCENT_DIM)
        };
        frame.render_widget(
            Paragraph::new(message)
                .centered()
                .wrap(Wrap { trim: true })
                .style(Style::new().fg(color)),
            inner,
        );
        return;
    };

    let width = inner.width as usize;
    let watched = app.detail_watched();
    let mut lines = vec![
        Line::from(Span::styled(
            fit(meta.display_name(), width),
            Style::new().fg(TEXT).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(meta.name.clone(), MUTED)),
        Line::from(""),
        Line::from(vec![
            Span::styled("类型 ", MUTED),
            Span::styled(subject_type_label(meta.subject_type), TEXT),
            Span::styled("  ID ", MUTED),
            Span::styled(meta.bgm_id.to_string(), TEXT),
            if meta.nsfw {
                Span::styled("  NSFW", ERROR)
            } else {
                Span::raw("")
            },
        ]),
        Line::from(vec![
            Span::styled("评分 ", MUTED),
            Span::styled(format!("{} {:.1}", stars(meta.score), meta.score), GOLD),
            if meta.rank > 0 {
                Span::styled(format!("  排名 #{}", meta.rank), MUTED)
            } else {
                Span::raw("")
            },
            Span::styled("  日期 ", MUTED),
            Span::styled(
                if meta.date.is_empty() {
                    "未知"
                } else {
                    &meta.date
                },
                TEXT,
            ),
        ]),
        Line::from(vec![
            Span::styled("数量 ", MUTED),
            Span::styled(
                format!("{} {}", meta.total_units(), meta.unit_label()),
                TEXT,
            ),
            Span::styled("  链接 ", MUTED),
            Span::styled(
                format!("https://bgm.tv/subject/{}", meta.bgm_id),
                ACCENT_DIM,
            ),
        ]),
    ];
    if let Some(watched) = &watched {
        lines.push(Line::from(vec![
            Span::styled("本地进度 ", MUTED),
            Span::styled(
                format!("{} / {}", watched.len(), app.online_episodes.len()),
                TEXT,
            ),
            Span::styled("  e 管理单集", ACCENT_DIM),
            if width >= 72 && !app.online_episodes.is_empty() {
                Span::styled(
                    format!(
                        "  {}",
                        mini_bar(watched.len() as u32, app.online_episodes.len() as u32, 12,)
                    ),
                    GREEN,
                )
            } else {
                Span::raw("")
            },
        ]));
    }
    if !meta.tags.is_empty() {
        lines.push(Line::from(vec![
            Span::styled("标签 ", MUTED),
            Span::styled(meta.tags.join(" · "), ACCENT_DIM),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(section("简介", width));
    if meta.summary.is_empty() {
        lines.push(Line::from("暂无简介".fg(MUTED)));
    } else {
        lines.push(Line::from(meta.summary.clone().fg(Color::Gray)));
    }
    lines.push(Line::from(""));
    lines.push(section("章节", width));
    if app.online_episodes_loading {
        lines.push(Line::from(
            format!("{} 正在加载章节…", spinner(app.tick)).fg(ACCENT_DIM),
        ));
    } else if app.online_episodes.is_empty() {
        lines.push(Line::from("暂无章节数据".fg(MUTED)));
    } else {
        lines.extend(episode_lines(&app.online_episodes, watched.as_deref()));
    }
    frame.render_widget(
        Paragraph::new(lines)
            .scroll((app.detail_scroll, 0))
            .wrap(Wrap { trim: false }),
        inner,
    );
}

fn episode_lines(episodes: &[Episode], watched: Option<&[u32]>) -> Vec<Line<'static>> {
    let mut lines = Vec::with_capacity(episodes.len() * 2);
    for (index, episode) in episodes.iter().enumerate() {
        let mut facts = Vec::new();
        if !episode.airdate.is_empty() {
            facts.push(episode.airdate.clone());
        }
        if !episode.duration.is_empty() {
            facts.push(episode.duration.clone());
        }
        let checked = watched.is_some_and(|watched| watched.contains(&(index as u32 + 1)));
        let marker = watched.map_or("", |_| if checked { "[x] " } else { "[ ] " });
        lines.push(Line::from(vec![
            Span::styled(marker.to_string(), if checked { GREEN } else { DIM }),
            Span::styled(format!("{:>5}  ", episode.sort), CYAN),
            Span::styled(
                episode.display_name().to_string(),
                if checked { MUTED } else { TEXT },
            ),
            if facts.is_empty() {
                Span::raw("")
            } else {
                Span::styled(format!("  {}", facts.join(" · ")), MUTED)
            },
        ]));
        if !episode.desc.is_empty() {
            lines.push(Line::from(Span::styled(
                format!("       {}", episode.desc),
                DIM,
            )));
        }
    }
    lines
}

fn draw_progress(frame: &mut Frame, app: &mut App) {
    let area = centered_rect(frame.area(), 88, 24);
    frame.render_widget(Clear, area);
    let title = app.progress_item().map_or_else(
        || "单集进度".to_string(),
        |item| format!("单集进度 · {}", item.title),
    );
    let block =
        panel(&title, true).title_bottom(Line::from(" Esc/q 关闭 · 修改立即保存 ").right_aligned());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let total = app.progress_total();
    app.progress_cursor = app.progress_cursor.min(total.saturating_sub(1) as usize);
    if total == 0 {
        frame.render_widget(
            Paragraph::new("暂无可管理的集数，请先绑定 Bangumi 资料或扫描媒体文件")
                .centered()
                .fg(MUTED),
            inner,
        );
        return;
    }

    let [header, grid, footer] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(1),
        Constraint::Length(2),
    ])
    .areas(inner);
    let watched = app.progress_watched();
    let status = app
        .progress_item()
        .map_or("未知", |item| item.status.label());
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled("已看 ", MUTED),
                Span::styled(format!("{} / {total}", watched.len()), GREEN),
                Span::styled("  状态 ", MUTED),
                Span::styled(
                    status,
                    status_color(
                        app.progress_item()
                            .map_or(WatchStatus::None, |item| item.status),
                    ),
                ),
                if inner.width >= 60 {
                    Span::styled(
                        format!("  {}", mini_bar(watched.len() as u32, total, 16)),
                        Style::new().fg(status_color(
                            app.progress_item()
                                .map_or(WatchStatus::None, |item| item.status),
                        )),
                    )
                } else {
                    Span::raw("")
                },
            ]),
            Line::from("勾选状态按单集保存，支持跳跃观看".fg(DIM)),
        ]),
        header,
    );

    const ROWS: usize = 5;
    let columns = (grid.width as usize / 12).clamp(1, 6);
    app.progress_columns = columns;
    let page = app.progress_cursor / (columns * ROWS);
    let start = page * columns * ROWS;
    let end = (start + columns * ROWS).min(total as usize);
    let column_layout = Layout::horizontal(vec![Constraint::Ratio(1, columns as u32); columns]);
    let row_layout = Layout::vertical(vec![Constraint::Ratio(1, ROWS as u32); ROWS]);
    let column_areas = column_layout.split(grid);
    let rows: [Rect; ROWS] = row_layout.areas(grid);
    for (offset, episode) in (start..end).enumerate() {
        let cell = Rect {
            x: column_areas[offset % columns].x,
            y: rows[offset / columns].y,
            width: column_areas[offset % columns].width,
            height: rows[offset / columns].height,
        };
        let selected = episode == app.progress_cursor;
        let checked = watched.binary_search(&(episode as u32 + 1)).is_ok();
        let number = if app.progress_uses_online_episodes() {
            app.online_episodes.get(episode).map_or_else(
                || (episode + 1).to_string(),
                |episode| format!("{}", episode.sort),
            )
        } else {
            (episode + 1).to_string()
        };
        let label = app.progress_episode_label(episode as u32 + 1);
        let style = if selected {
            Style::new().bg(SELECT_BG).fg(TEXT)
        } else {
            Style::new().fg(TEXT)
        };
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(Span::styled(
                    format!("{} {number:>3}", if checked { "[x]" } else { "[ ]" }),
                    if checked {
                        Style::new()
                            .fg(GREEN)
                            .bg(if selected { SELECT_BG } else { Color::Reset })
                    } else {
                        style
                    },
                )),
                Line::from(Span::styled(
                    fit(&label, cell.width.saturating_sub(1) as usize),
                    style,
                )),
                Line::from(Span::styled(
                    if selected { "▸ 空格切换" } else { "" },
                    Style::new()
                        .fg(ACCENT_DIM)
                        .bg(if selected { SELECT_BG } else { Color::Reset }),
                )),
            ])
            .style(style),
            cell,
        );
    }
    frame.render_widget(
        Paragraph::new(vec![
            Line::from("Space/Enter 勾选 · 方向键移动 · g/G 首尾".fg(MUTED)),
            Line::from(vec![
                Span::styled("a ", ACCENT),
                Span::styled("全部看过  ", MUTED),
                Span::styled("c ", ACCENT),
                Span::styled("全部取消  ", MUTED),
                Span::styled("h/l ", ACCENT),
                Span::styled("左右移动", MUTED),
            ]),
        ]),
        footer,
    );
}

fn draw_help(frame: &mut Frame) {
    let area = centered_rect(frame.area(), 76, 32);
    frame.render_widget(Clear, area);
    let help = vec![
        Line::from(Span::styled(
            "Bangumi RS · 操作帮助",
            Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        section("通用", 72),
        Line::from("  Tab          在本地收藏 / Bangumi 浏览 / 每日放送间切换"),
        Line::from("  j/k, ↑/↓     移动   g/G 首尾   / 搜索   ? 帮助"),
        Line::from("  q / Ctrl+C   退出（详情页中 q 先返回）"),
        Line::from(""),
        section("本地收藏", 72),
        Line::from("  Enter        用系统默认程序打开文件或目录"),
        Line::from("  m / M        匹配当前条目 / 补齐可见条目元数据"),
        Line::from("  1-9 / 0      评分 1-9 / 10   Backspace 清除评分"),
        Line::from("  w            切换 未标记/想看/在看/看过/搁置/抛弃"),
        Line::from("  [ / ]        减少 / 增加进度，达到总数自动标记看过"),
        Line::from("  e            打开单集进度网格，Space 勾选，a 全看，c 清空"),
        Line::from("  f / s / x    类型筛选 / 排序 / 清除搜索与筛选"),
        Line::from("  r            重新扫描已配置的收藏目录"),
        Line::from(""),
        section("Bangumi 在线浏览", 72),
        Line::from("  / + Enter    搜索关键词   t 切换条目类型"),
        Line::from("  Enter        打开详情并加载章节   n/p 翻页   r 刷新"),
        Line::from("  l            把选中的在线条目绑定到进入在线页前的本地条目"),
        Line::from("  o            用浏览器打开 Bangumi 条目"),
        Line::from(""),
        section("每日放送 · UTC+8", 72),
        Line::from("  h/l / 1-7    切换星期   j/k 移动   Enter 详情   r 刷新"),
        Line::from("  详情中 e     管理已绑定本地收藏的单集进度"),
        Line::from("  l           将在线条目绑定到进入在线页前选中的本地收藏"),
        Line::from(""),
        Line::from("按 Esc、? 或 q 关闭帮助".fg(MUTED)),
    ];
    frame.render_widget(
        Paragraph::new(help)
            .block(panel("帮助", true))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

fn draw_footer(frame: &mut Frame, area: Rect, app: &App) {
    let [left, right] =
        Layout::horizontal([Constraint::Min(30), Constraint::Length(42)]).areas(area);
    let keys = match app.mode {
        Mode::Search => Line::from(vec![
            Span::styled(
                " 搜索 ",
                Style::new()
                    .fg(Color::Black)
                    .bg(ACCENT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(app.query.clone(), TEXT),
            Span::styled("▏", ACCENT),
            Span::styled("  Enter/Esc 完成 · Ctrl+U 清空", MUTED),
        ]),
        Mode::OnlineSearch => Line::from(vec![
            Span::styled(
                " Bangumi RS ",
                Style::new()
                    .fg(Color::Black)
                    .bg(ACCENT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(app.online_query.clone(), TEXT),
            Span::styled("▏", ACCENT),
            Span::styled("  Enter 搜索 · Esc 取消", MUTED),
        ]),
        Mode::Normal => match app.view {
            View::Library => Line::from(vec![
                Span::styled(" Tab ", ACCENT),
                Span::styled("在线 ", MUTED),
                Span::styled("/ ", ACCENT),
                Span::styled("搜索 ", MUTED),
                Span::styled("f/s ", ACCENT),
                Span::styled("筛选 ", MUTED),
                Span::styled("w/[]/e ", ACCENT),
                Span::styled("进度 ", MUTED),
                Span::styled("m/M ", ACCENT),
                Span::styled("资料 ", MUTED),
                Span::styled("1-9/0 ", ACCENT),
                Span::styled("评分 ", MUTED),
                Span::styled("? ", ACCENT),
                Span::styled("帮助", MUTED),
            ]),
            View::Bangumi => Line::from(vec![
                Span::styled(" Tab ", ACCENT),
                Span::styled("放送 ", MUTED),
                Span::styled("/ ", ACCENT),
                Span::styled("搜索 ", MUTED),
                Span::styled("Enter ", ACCENT),
                Span::styled("详情 ", MUTED),
                Span::styled("n/p ", ACCENT),
                Span::styled("翻页 ", MUTED),
                Span::styled("l ", ACCENT),
                Span::styled("绑定 ", MUTED),
                Span::styled("? ", ACCENT),
                Span::styled("帮助", MUTED),
            ]),
            View::Calendar => Line::from(vec![
                Span::styled(" Tab ", ACCENT),
                Span::styled("本地 ", MUTED),
                Span::styled("h/l ", ACCENT),
                Span::styled("切换日 ", MUTED),
                Span::styled("1-7 ", ACCENT),
                Span::styled("选星期 ", MUTED),
                Span::styled("Enter ", ACCENT),
                Span::styled("详情 ", MUTED),
                Span::styled("r ", ACCENT),
                Span::styled("刷新 ", MUTED),
                Span::styled("? ", ACCENT),
                Span::styled("帮助", MUTED),
            ]),
        },
    };
    frame.render_widget(Paragraph::new(keys), left);
    if let Some(status) = &app.status {
        let icon = if app.is_busy() {
            spinner(app.tick).to_string()
        } else {
            "●".to_string()
        };
        frame.render_widget(
            Paragraph::new(
                Line::from(vec![
                    Span::styled(
                        format!("{icon} "),
                        Style::new().fg(if app.status_is_error { ERROR } else { GREEN }),
                    ),
                    Span::styled(
                        status.clone(),
                        Style::new().fg(if app.status_is_error { ERROR } else { GREEN }),
                    ),
                    Span::raw(" "),
                ])
                .right_aligned(),
            ),
            right,
        );
    }
}

fn status_color(status: WatchStatus) -> Color {
    match status {
        WatchStatus::Doing => ACCENT,
        WatchStatus::Done => GREEN,
        WatchStatus::Dropped => ERROR,
        WatchStatus::Wish | WatchStatus::OnHold => GOLD,
        WatchStatus::None => MUTED,
    }
}

fn mini_bar(current: u32, total: u32, width: usize) -> String {
    let filled = if total == 0 {
        0
    } else {
        (current.min(total) as usize * width) / total as usize
    };
    format!("{}{}", "█".repeat(filled), "░".repeat(width - filled))
}

fn stars(score: f32) -> String {
    let full = (score / 2.0).round().clamp(0.0, 5.0) as usize;
    format!("{}{}", "★".repeat(full), "☆".repeat(5 - full))
}

fn section(title: &str, width: usize) -> Line<'static> {
    let rest = width.saturating_sub(cell_width(title) + 1);
    Line::from(vec![
        Span::styled(
            title.to_string(),
            Style::new().fg(ACCENT_DIM).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" {}", "─".repeat(rest)), Style::new().fg(LINE)),
    ])
}

fn spinner(tick: u64) -> char {
    const FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
    FRAMES[(tick as usize) % FRAMES.len()]
}

fn cell_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

fn total_size_label(size_mb: u64) -> String {
    if size_mb >= 1024 {
        format!("{:.1} GB", size_mb as f32 / 1024.0)
    } else {
        format!("{size_mb} MB")
    }
}

fn pad_left(text: &str, width: usize) -> String {
    format!(
        "{}{text}",
        " ".repeat(width.saturating_sub(cell_width(text)))
    )
}

fn pad_cells(text: &str, width: usize) -> String {
    format!(
        "{text}{}",
        " ".repeat(width.saturating_sub(cell_width(text)))
    )
}

fn fit(text: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if cell_width(text) <= max {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + width > max.saturating_sub(1) {
            break;
        }
        out.push(ch);
        used += width;
    }
    out.push('…');
    out
}

fn truncate(text: &str, limit: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= limit {
        return flat;
    }
    let mut out: String = flat.chars().take(limit).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{App, Mode, Sort};
    use crate::bangumi::{CalendarDay, SearchPage};
    use crate::cover::Covers;
    use crate::model::WatchStatus;
    use crossterm::event::{KeyCode, KeyEvent};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn screen(app: &mut App) -> String {
        screen_size(app, 110, 38)
    }

    fn screen_size(app: &mut App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal.draw(|frame| draw(frame, app)).expect("draw");
        let buffer = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                out.push_str(buffer[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    fn squash(text: &str) -> String {
        text.chars().filter(|char| !char.is_whitespace()).collect()
    }

    fn has(haystack: &str, needle: &str) -> bool {
        squash(haystack).contains(&squash(needle))
    }

    fn type_query(app: &mut App, query: &str) {
        app.on_key(KeyEvent::from(KeyCode::Char('/')));
        for char in query.chars() {
            app.on_key(KeyEvent::from(KeyCode::Char(char)));
        }
    }

    fn online_meta() -> Meta {
        Meta {
            bgm_id: 400_602,
            subject_type: 2,
            name: "葬送のフリーレン".into(),
            name_cn: "葬送的芙莉莲".into(),
            summary: "勇者一行打倒魔王之后，芙莉莲踏上了知晓人心的旅途。".into(),
            score: 8.5,
            rank: 10,
            date: "2023-09-29".into(),
            image: "https://lain.bgm.tv/x.jpg".into(),
            tags: vec!["奇幻".into(), "治愈".into()],
            eps: 2,
            total_episodes: 2,
            ..Meta::default()
        }
    }

    #[test]
    fn tiny_terminal_does_not_panic() {
        for (width, height) in [(24, 12), (40, 12), (1, 1)] {
            let mut app = App::demo();
            let _ = screen_size(&mut app, width, height);
            app.on_key(KeyEvent::from(KeyCode::Char('e')));
            let _ = screen_size(&mut app, width, height);
            let expected_columns = (width.saturating_sub(2) as usize / 12).clamp(1, 6);
            assert_eq!(app.progress_columns, expected_columns);
            app.on_key(KeyEvent::from(KeyCode::Right));
            assert_eq!(app.progress_cursor, 1);
            app.on_key(KeyEvent::from(KeyCode::Home));
            app.on_key(KeyEvent::from(KeyCode::Down));
            assert_eq!(app.progress_cursor, expected_columns);
            app.on_key(KeyEvent::from(KeyCode::Esc));
            app.on_key(KeyEvent::from(KeyCode::Tab));
            app.on_key(KeyEvent::from(KeyCode::Tab));
            let _ = screen_size(&mut app, width, height);
        }
    }

    #[test]
    fn detail_request_can_be_cancelled_and_shows_errors() {
        let mut app = App::demo();
        app.online = vec![online_meta()];
        app.on_key(KeyEvent::from(KeyCode::Tab));
        app.on_key(KeyEvent::from(KeyCode::Enter));
        assert!(app.detail_open);
        assert!(app.online_detail_loading);
        app.on_key(KeyEvent::from(KeyCode::Esc));
        assert!(!app.detail_open);
        assert_eq!(app.request_online_detail, None);
        assert!(!app.accepts_detail(400_602));

        app.on_key(KeyEvent::from(KeyCode::Enter));
        app.fail_online("网络连接失败".into());
        let output = screen(&mut app);
        assert!(has(&output, "网络连接失败"), "缺少详情错误:\n{output}");
        assert!(!has(&output, "正在获取详情"));
    }

    #[test]
    fn tracking_rollback_restores_search_membership() {
        let mut app = App::demo();
        let path = app.selected_item().unwrap().path.clone();
        app.on_key(KeyEvent::from(KeyCode::Char('w')));
        app.on_key(KeyEvent::from(KeyCode::Char('w')));
        type_query(&mut app, "在看");
        app.on_key(KeyEvent::from(KeyCode::Enter));
        assert_eq!(app.visible.len(), 1);

        app.on_key(KeyEvent::from(KeyCode::Char('w')));
        assert!(app.visible.is_empty());
        let change = app.take_tracking_change().unwrap();
        app.revert_tracking(&change);
        assert_eq!(app.visible.len(), 1);
        assert_eq!(app.selected_item().unwrap().path, path);
        assert_eq!(app.selected_item().unwrap().status, WatchStatus::Doing);
    }

    #[test]
    fn renders_title_list_and_detail() {
        let mut app = App::demo();
        let output = screen(&mut app);
        assert!(has(&output, "Bangumi RS"), "缺少标题栏:\n{output}");
        assert!(has(&output, "葬送的芙莉莲"), "缺少列表项:\n{output}");
        assert!(has(&output, "概览"), "缺少统计面板:\n{output}");
        for label in ["动画", "书籍", "音乐", "游戏", "表情包"] {
            assert!(has(&output, label), "缺少 {label} 分类:\n{output}");
        }
        assert!(has(&output, "奇幻"), "缺少标签行:\n{output}");
        assert!(has(&output, "12.1 GB"), "缺少体积:\n{output}");
        assert!(
            has(&output, r"D:\ACG\Anime\Frieren\S01"),
            "缺少详情:\n{output}"
        );
        assert!(has(&output, "按m获取"), "缺少封面占位:\n{output}");
        assert!(has(&output, "1-9/0评分"), "缺少评分快捷键:\n{output}");
    }

    #[test]
    fn detail_shows_bangumi_metadata() {
        let mut app = App::demo();
        let path = app.items()[0].path.clone();
        app.insert_meta(path, online_meta());
        let output = screen(&mut app);
        assert!(
            has(&output, "bgm.tv/subject/400602"),
            "缺少 Bangumi 区块:\n{output}"
        );
        assert!(has(&output, "知晓人心的旅途"), "缺少简介:\n{output}");
        assert!(has(&output, "8.5"), "缺少评分:\n{output}");
        assert!(has(&output, "封面已禁用"), "缺少封面状态:\n{output}");
    }

    #[test]
    fn cover_panel_renders_halfblocks_image() {
        let mut app = App::demo();
        let path = app.items()[0].path.clone();
        app.insert_meta(path.clone(), online_meta());
        let mut covers = Covers::for_test();
        let rgba = image::RgbaImage::from_fn(60, 90, |x, y| {
            image::Rgba([(x * 4) as u8, (y * 2) as u8, 128, 255])
        });
        covers.insert(path, image::DynamicImage::ImageRgba8(rgba));
        app.covers = Some(covers);
        let output = screen(&mut app);
        assert!(!has(&output, "封面加载") && !has(&output, "封面已禁用"));
        assert!(output.chars().any(|char| matches!(char, '▀' | '▄')));
    }

    #[test]
    fn open_rating_status_and_progress_keys() {
        let mut app = App::demo();
        app.on_key(KeyEvent::from(KeyCode::Enter));
        assert!(app.open_requested);
        app.on_key(KeyEvent::from(KeyCode::Char('8')));
        assert_eq!(app.items()[0].rating, 8.0);
        let change = app.take_rating_change().expect("应产生评分改动");
        assert_eq!(change.previous, 9.3);
        app.on_key(KeyEvent::from(KeyCode::Char('8')));
        assert!(app.take_rating_change().is_none());
        app.on_key(KeyEvent::from(KeyCode::Char('0')));
        assert_eq!(app.items()[0].rating, 10.0);
        app.on_key(KeyEvent::from(KeyCode::Backspace));
        assert_eq!(app.items()[0].rating, 0.0);
        assert!(app.take_rating_change().is_some());

        app.on_key(KeyEvent::from(KeyCode::Char('w')));
        assert_eq!(app.items()[0].status, WatchStatus::Wish);
        assert!(app.take_tracking_change().is_some());
        app.on_key(KeyEvent::from(KeyCode::Char(']')));
        assert_eq!(app.items()[0].progress, 1);
        assert!(app.take_tracking_change().is_some());
    }

    #[test]
    fn episode_grid_supports_gaps_bulk_actions_and_rollback_data() {
        let mut app = App::demo();
        app.on_key(KeyEvent::from(KeyCode::Char('e')));
        assert!(app.progress_open);
        assert_eq!(app.progress_total(), 12);
        let output = screen(&mut app);
        assert!(has(&output, "单集进度"));
        assert!(has(&output, "第1集"));

        app.on_key(KeyEvent::from(KeyCode::Char(' ')));
        assert_eq!(app.items()[0].watched_episodes, vec![1]);
        assert_eq!(app.items()[0].status, WatchStatus::Doing);
        app.on_key(KeyEvent::from(KeyCode::Right));
        app.on_key(KeyEvent::from(KeyCode::Right));
        app.on_key(KeyEvent::from(KeyCode::Char(' ')));
        assert_eq!(app.items()[0].watched_episodes, vec![1, 3]);
        let change = app.take_tracking_change().unwrap();
        assert_eq!(change.watched_episodes, vec![1, 3]);
        assert_eq!(change.previous_watched_episodes, vec![1]);

        app.on_key(KeyEvent::from(KeyCode::Char('a')));
        assert_eq!(app.items()[0].progress, 12);
        assert_eq!(app.items()[0].status, WatchStatus::Done);
        app.on_key(KeyEvent::from(KeyCode::Char('c')));
        assert_eq!(app.items()[0].progress, 0);
        assert_eq!(app.items()[0].status, WatchStatus::Doing);
        app.on_key(KeyEvent::from(KeyCode::Char('G')));
        app.on_key(KeyEvent::from(KeyCode::Char(' ')));
        assert_eq!(app.items()[0].watched_episodes, vec![12]);
        app.on_key(KeyEvent::from(KeyCode::Esc));
        assert!(!app.progress_open);
    }

    #[test]
    fn calendar_switches_weekdays_and_opens_details() {
        let mut app = App::demo();
        app.on_key(KeyEvent::from(KeyCode::Tab));
        app.on_key(KeyEvent::from(KeyCode::Tab));
        assert_eq!(app.view, View::Calendar);
        let first_request = app.request_calendar.unwrap();
        assert!(app.calendar_loading);
        app.on_key(KeyEvent::from(KeyCode::Char('r')));
        assert!(!app.accepts_calendar(first_request));
        assert!(app.accepts_calendar(app.request_calendar.unwrap()));

        app.calendar_day = 1;
        app.set_calendar(vec![
            CalendarDay {
                weekday: crate::bangumi::Weekday {
                    id: 1,
                    cn: "星期一".into(),
                },
                items: vec![],
            },
            CalendarDay {
                weekday: crate::bangumi::Weekday {
                    id: 2,
                    cn: "星期二".into(),
                },
                items: vec![
                    online_meta(),
                    Meta {
                        bgm_id: 400_603,
                        ..online_meta()
                    },
                ],
            },
        ]);
        assert!(!app.calendar_loading);
        app.on_key(KeyEvent::from(KeyCode::Char('l')));
        assert_eq!(app.calendar_day, 2);
        assert_eq!(app.selected_online().unwrap().bgm_id, 400_602);
        app.on_key(KeyEvent::from(KeyCode::Char('j')));
        assert_eq!(app.calendar_selected, 1);
        app.on_key(KeyEvent::from(KeyCode::Char('g')));
        assert_eq!(app.calendar_selected, 0);
        assert_eq!(app.calendar_state.selected(), Some(0));
        let output = screen(&mut app);
        assert!(has(&output, "每日放送"));
        assert!(has(&output, "葬送的芙莉莲"));
        assert!(has(&output, "UTC+8"));
        app.on_key(KeyEvent::from(KeyCode::Enter));
        assert!(app.detail_open);
        assert_eq!(app.request_online_detail, Some(400_602));
        app.on_key(KeyEvent::from(KeyCode::Esc));
        assert_eq!(app.view, View::Calendar);
        app.on_key(KeyEvent::from(KeyCode::Tab));
        assert_eq!(app.view, View::Library);
    }

    #[test]
    fn empty_library_shows_onboarding() {
        let mut app = App::new(Vec::new());
        let output = screen_size(&mut app, 80, 24);
        assert!(has(&output, "还没有收藏数据"));
        assert!(has(&output, "支持五类收藏"));
        assert!(has(&output, "动画/书籍/音乐"));
        assert!(has(&output, "游戏/表情包"));
        assert!(has(&output, "放入目录后按r扫描"));
        assert!(has(&output, "f可循环切换分类"));
        assert!(has(&output, "Tab浏览Bangumi"));
    }

    #[test]
    fn search_filters_and_keeps_selection_valid() {
        let mut app = App::demo();
        type_query(&mut app, "galgame");
        assert_eq!(app.mode, Mode::Search);
        assert_eq!(app.visible.len(), 1);
        assert!(app.selected < app.visible.len());
        let output = screen(&mut app);
        assert!(has(&output, "ATRI"));
        assert!(has(&output, "galgame"));
        app.on_key(KeyEvent::from(KeyCode::Esc));
        assert_eq!(app.mode, Mode::Normal);
        assert_eq!(app.visible.len(), 1);
        app.on_key(KeyEvent::from(KeyCode::Char('/')));
        app.on_key(KeyEvent::new(
            KeyCode::Char('u'),
            crossterm::event::KeyModifiers::CONTROL,
        ));
        assert!(app.query.is_empty());
        assert_eq!(app.visible.len(), app.items().len());
    }

    #[test]
    fn filter_and_sort_work_together() {
        let mut app = App::demo();
        app.on_key(KeyEvent::from(KeyCode::Char('f')));
        assert_eq!(app.visible.len(), 3);
        app.on_key(KeyEvent::from(KeyCode::Char('s')));
        assert_eq!(app.sort, Sort::Title);
        app.on_key(KeyEvent::from(KeyCode::Char('x')));
        assert_eq!(app.kind_filter, LocalFilter::All);
        assert_eq!(app.visible.len(), app.items().len());
    }

    #[test]
    fn fuzzy_search_spans_gaps_and_ranks_best_first() {
        let mut app = App::demo();
        type_query(&mut app, "friren");
        assert!(!app.visible.is_empty());
        let top = app.selected_item().expect("应选中一条");
        assert!(top.path.to_string_lossy().contains("Frieren"));
    }

    #[test]
    fn navigation_clamps_at_bounds() {
        let mut app = App::demo();
        let last = app.visible.len() - 1;
        app.on_key(KeyEvent::from(KeyCode::Char('k')));
        assert_eq!(app.selected, 0);
        app.on_key(KeyEvent::from(KeyCode::Char('G')));
        assert_eq!(app.selected, last);
        app.on_key(KeyEvent::from(KeyCode::Char('j')));
        assert_eq!(app.selected, last);
        app.on_key(KeyEvent::from(KeyCode::Char('g')));
        assert_eq!(app.selected, 0);
    }

    #[test]
    fn quit_rescan_and_help_keys() {
        let mut app = App::demo();
        app.on_key(KeyEvent::from(KeyCode::Char('r')));
        assert!(app.rescan_requested);
        app.on_key(KeyEvent::from(KeyCode::Char('?')));
        assert!(app.help_open);
        let output = screen(&mut app);
        assert!(has(&output, "操作帮助"));
        app.on_key(KeyEvent::from(KeyCode::Esc));
        assert!(!app.help_open);
        app.on_key(KeyEvent::from(KeyCode::Char('q')));
        assert!(app.should_quit);
    }

    #[test]
    fn online_search_detail_and_binding_flow() {
        let mut app = App::demo();
        let local_path = app.selected_item().unwrap().path.clone();
        app.on_key(KeyEvent::from(KeyCode::Tab));
        assert_eq!(app.view, View::Bangumi);
        assert_eq!(app.request_online_page, Some(0));
        assert!(app.online_loading);
        let first_request = app.online_request_id();
        app.on_key(KeyEvent::from(KeyCode::Char('t')));
        assert_eq!(app.request_online_page, Some(0));
        assert!(!app.accepts_page(first_request));
        assert!(app.accepts_page(app.online_request_id()));
        let listed_meta = Meta {
            bgm_id: 111_111,
            ..online_meta()
        };
        app.set_online_page(SearchPage {
            items: vec![listed_meta.clone()],
            total: 1,
            offset: 0,
            limit: 30,
        });
        let output = screen(&mut app);
        assert!(has(&output, "Bangumi"));
        assert!(has(&output, "葬送的芙莉莲"));
        app.on_key(KeyEvent::from(KeyCode::Char('l')));
        let (path, meta) = app.bind_request.take().unwrap();
        assert_eq!(path, local_path);
        assert_eq!(meta.bgm_id, 111_111);
        app.insert_meta(path, listed_meta.clone());
        app.on_key(KeyEvent::from(KeyCode::Enter));
        assert_eq!(app.request_online_detail, Some(111_111));
        assert!(app.detail_open);
        app.set_online_detail(listed_meta.clone());
        app.online = vec![online_meta()];
        app.on_key(KeyEvent::from(KeyCode::Char('l')));
        let (path, meta) = app.bind_request.take().unwrap();
        assert_eq!(path, local_path);
        assert_eq!(meta.bgm_id, 111_111);
        app.insert_meta(path, listed_meta);
        app.set_online_episodes(
            111_111,
            vec![Episode {
                id: 1,
                sort: 1.0,
                name: "The Journey's End".into(),
                name_cn: "旅途的终点".into(),
                airdate: "2023-09-29".into(),
                duration: "24m".into(),
                desc: "章节简介".into(),
            }],
        );
        let output = screen(&mut app);
        assert!(has(&output, "知晓人心的旅途"));
        assert!(has(&output, "旅途的终点"));
        assert!(has(&output, "章节简介"));
        app.on_key(KeyEvent::from(KeyCode::Char('e')));
        assert!(app.progress_open);
        app.on_key(KeyEvent::from(KeyCode::Char(' ')));
        assert_eq!(app.detail_watched().unwrap(), vec![1]);
        assert!(app.take_tracking_change().is_some());
        app.on_key(KeyEvent::from(KeyCode::Esc));
        assert!(!app.progress_open);
        assert!(app.detail_open);
        let output = screen(&mut app);
        assert!(has(&output, "[x]"));
        app.on_key(KeyEvent::from(KeyCode::Esc));
        assert!(!app.detail_open);
    }

    #[test]
    fn text_helpers_respect_cjk_width() {
        assert_eq!(cell_width("动画"), 4);
        assert_eq!(pad_cells("动画", 6), "动画  ");
        assert_eq!(cell_width(&fit("葬送的芙莉莲", 6)), 5);
        assert_eq!(fit("Frieren", 10), "Frieren");
        assert_eq!(fit("anything", 0), "");
        assert_eq!(stars(9.3), "★★★★★");
        assert_eq!(stars(8.5), "★★★★☆");
        assert_eq!(stars(0.0), "☆☆☆☆☆");
    }

    #[test]
    #[ignore = "手动看布局用"]
    fn dump_screen() {
        let mut app = App::demo();
        let local_path = app.selected_item().unwrap().path.clone();
        println!("\n=== 本地收藏 ===\n{}", screen(&mut app));
        println!(
            "\n=== 本地收藏 80x24 ===\n{}",
            screen_size(&mut app, 80, 24)
        );
        app.on_key(KeyEvent::from(KeyCode::Char('e')));
        println!("\n=== 单集进度 ===\n{}", screen(&mut app));
        app.on_key(KeyEvent::from(KeyCode::Esc));
        app.insert_meta(local_path, online_meta());
        app.on_key(KeyEvent::from(KeyCode::Tab));
        app.on_key(KeyEvent::from(KeyCode::Tab));
        app.calendar_day = 1;
        app.set_calendar(vec![CalendarDay {
            weekday: crate::bangumi::Weekday {
                id: 1,
                cn: "星期一".into(),
            },
            items: vec![online_meta()],
        }]);
        println!("\n=== 每日放送 ===\n{}", screen(&mut app));
        app.on_key(KeyEvent::from(KeyCode::Enter));
        app.set_online_detail(online_meta());
        app.set_online_episodes(
            400_602,
            vec![Episode {
                id: 1,
                sort: 1.0,
                name: "The Journey's End".into(),
                name_cn: "旅途的终点".into(),
                airdate: "2023-09-29".into(),
                duration: "24m".into(),
                desc: "章节简介".into(),
            }],
        );
        println!("\n=== 在线详情 ===\n{}", screen(&mut app));
        app.on_key(KeyEvent::from(KeyCode::Char('e')));
        println!("\n=== 在线单集进度 ===\n{}", screen(&mut app));
        println!(
            "\n=== 窄终端单集进度 ===\n{}",
            screen_size(&mut app, 40, 12)
        );
        let mut empty = App::new(Vec::new());
        println!(
            "\n=== 空收藏 80x24 ===\n{}",
            screen_size(&mut empty, 80, 24)
        );
        let mut search = App::demo();
        type_query(&mut search, "芙莉");
        println!("\n=== 搜索 ===\n{}", screen(&mut search));
        let mut help = App::demo();
        help.help_open = true;
        println!("\n=== 帮助 ===\n{}", screen(&mut help));
    }
}
