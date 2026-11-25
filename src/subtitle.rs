#[cfg(test)]
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};

const MAX_INPUT_BYTES: usize = 8 * 1024 * 1024;
const MAX_CUES: usize = 100_000;
const MAX_ASS_FORMAT_FIELDS: usize = 64;
const LRC_DEFAULT_DURATION: f64 = 5.0;

/// A timed subtitle cue, with times expressed in seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// A parsed subtitle track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subtitle {
    pub cues: Vec<Cue>,
    pub language: Option<String>,
}

impl Subtitle {
    /// Parses VTT, SRT, LRC, ASS, or SSA content selected by the filename extension.
    pub fn parse(content: &str, filename: &str) -> Result<Self> {
        ensure!(
            content.len() <= MAX_INPUT_BYTES,
            "subtitle input exceeds the {MAX_INPUT_BYTES}-byte limit"
        );

        let extension = Path::new(filename)
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        let content = content
            .strip_prefix('\u{feff}')
            .unwrap_or(content)
            .replace("\r\n", "\n")
            .replace('\r', "\n");

        let mut cues = match extension.as_deref() {
            Some("vtt") => parse_timed_blocks(&content, true)?,
            Some("srt") => parse_timed_blocks(&content, false)?,
            Some("lrc") => parse_lrc(&content)?,
            Some("ass" | "ssa") => parse_ass(&content)?,
            _ => bail!("unsupported subtitle extension in {filename:?}"),
        };
        normalize_cues(&mut cues);
        let language = detect_language(filename, &cues);

        Ok(Self { cues, language })
    }
}

fn push_cue(cues: &mut Vec<Cue>, cue: Cue) -> Result<()> {
    ensure!(
        cues.len() < MAX_CUES,
        "subtitle exceeds the {MAX_CUES}-cue limit"
    );
    cues.push(cue);
    Ok(())
}

fn normalize_cues(cues: &mut Vec<Cue>) {
    cues.retain_mut(|cue| {
        if !cue.start.is_finite() || !cue.end.is_finite() {
            return false;
        }
        cue.start = cue.start.max(0.0);
        cue.end = cue.end.max(0.0);
        cue.end > cue.start
    });
    sort_and_dedup_cues(cues);
}

fn sort_and_dedup_cues(cues: &mut Vec<Cue>) {
    cues.sort_by(|a, b| {
        a.start
            .total_cmp(&b.start)
            .then_with(|| a.end.total_cmp(&b.end))
            .then_with(|| a.text.cmp(&b.text))
    });
    cues.dedup_by(|a, b| a.start == b.start && a.end == b.end && a.text == b.text);
}

fn parse_timed_blocks(content: &str, webvtt: bool) -> Result<Vec<Cue>> {
    let mut lines = content.lines();
    if webvtt {
        let header = lines
            .next()
            .ok_or_else(|| anyhow::anyhow!("missing WEBVTT header"))?;
        ensure!(
            header == "WEBVTT"
                || header
                    .strip_prefix("WEBVTT")
                    .is_some_and(|suffix| suffix.starts_with(char::is_whitespace)),
            "missing WEBVTT header"
        );
    }

    let mut cues = Vec::new();
    let mut block = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            if let Some(cue) = parse_timed_block(&block, webvtt) {
                push_cue(&mut cues, cue)?;
            }
            block.clear();
        } else {
            block.push(line);
        }
    }
    if let Some(cue) = parse_timed_block(&block, webvtt) {
        push_cue(&mut cues, cue)?;
    }
    Ok(cues)
}

fn parse_timed_block(block: &[&str], webvtt: bool) -> Option<Cue> {
    let first = (*block.first()?).trim();
    if webvtt {
        match first.split_whitespace().next()? {
            "NOTE" | "STYLE" | "REGION" => return None,
            _ => {}
        }
    }

    let timing_index = usize::from(!first.is_empty() && first.bytes().all(|b| b.is_ascii_digit()));
    let timing = parse_timing_line(block.get(timing_index)?.trim(), webvtt)?;
    let text = block[timing_index + 1..].join("\n");
    let text = clean_web_text(&text);
    (!text.is_empty()).then_some(Cue {
        start: timing.0,
        end: timing.1,
        text,
    })
}

fn parse_timing_line(line: &str, webvtt: bool) -> Option<(f64, f64)> {
    let (start, end) = line.split_once("-->")?;
    let start = parse_timing_clock(start.trim(), webvtt)?;
    let end = parse_timing_clock(end.split_whitespace().next()?, webvtt)?;
    Some((start, end))
}

fn parse_timing_clock(value: &str, webvtt: bool) -> Option<f64> {
    let components = value.bytes().filter(|byte| *byte == b':').count() + 1;
    if !webvtt && components != 3 {
        return None;
    }
    if webvtt && !matches!(components, 2 | 3) {
        return None;
    }
    parse_clock(value, components, 3, 3, false)
}

fn parse_digits(value: &str) -> Option<u64> {
    (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
}

fn parse_clock(
    value: &str,
    components: usize,
    min_fraction_digits: usize,
    max_fraction_digits: usize,
    allow_long_minutes: bool,
) -> Option<f64> {
    let mut parts = value.split(':');
    let first = parts.next()?;
    let second = parts.next()?;
    let (hours, minutes, seconds) = if components == 2 {
        (0, parse_digits(first)?, second)
    } else {
        (parse_digits(first)?, parse_digits(second)?, parts.next()?)
    };
    if parts.next().is_some() || (!allow_long_minutes && minutes >= 60) {
        return None;
    }

    let mut seconds_parts = seconds.split(['.', ',']);
    let seconds = parse_digits(seconds_parts.next()?)?;
    let fraction = seconds_parts.next()?;
    if seconds_parts.next().is_some()
        || seconds >= 60
        || fraction.len() < min_fraction_digits
        || fraction.len() > max_fraction_digits
    {
        return None;
    }
    let milliseconds = parse_digits(fraction)? * 10_u64.pow(3 - fraction.len() as u32);
    let seconds = hours as f64 * 3600.0
        + minutes as f64 * 60.0
        + seconds as f64
        + milliseconds as f64 / 1000.0;
    seconds.is_finite().then_some(seconds)
}

fn clean_web_text(text: &str) -> String {
    decode_entities(&strip_simple_html(text)).trim().to_owned()
}

fn strip_simple_html(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut remaining = text;
    while let Some(relative) = remaining.find('<') {
        output.push_str(&remaining[..relative]);
        let tail = &remaining[relative + 1..];
        if let Some(comment) = tail.strip_prefix("!--") {
            if let Some(end) = comment.find("-->") {
                remaining = &comment[end + 3..];
                continue;
            }
            output.push_str(remaining);
            break;
        }
        if let Some(end) = tail.find(['<', '>']) {
            if tail.as_bytes()[end] == b'>' && is_html_tag(&tail[..end]) {
                remaining = &tail[end + 1..];
                continue;
            }
        }
        output.push('<');
        remaining = tail;
    }
    output.push_str(remaining);
    output
}

fn is_html_tag(tag: &str) -> bool {
    let tag = tag.strip_prefix('/').unwrap_or(tag);
    tag.chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
}

fn decode_entities(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut remaining = text;
    while let Some(relative) = remaining.find('&') {
        output.push_str(&remaining[..relative]);
        let tail = &remaining[relative + 1..];
        let end = tail
            .char_indices()
            .take(33)
            .find_map(|(index, character)| (character == ';').then_some(index));
        if let Some(end) = end {
            if end <= 32 {
                let entity = &tail[..end];
                let decoded = match entity {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some(' '),
                    _ => decode_numeric_entity(entity),
                };
                if let Some(decoded) = decoded {
                    output.push(decoded);
                    remaining = &tail[end + 1..];
                    continue;
                }
            }
        }
        output.push('&');
        remaining = tail;
    }
    output.push_str(remaining);
    output
}

fn decode_numeric_entity(entity: &str) -> Option<char> {
    let digits = if let Some(digits) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        u32::from_str_radix(digits, 16).ok()?
    } else {
        entity.strip_prefix('#')?.parse().ok()?
    };
    char::from_u32(digits)
}

fn parse_lrc(content: &str) -> Result<Vec<Cue>> {
    let offset_ms = content.lines().filter_map(lrc_offset).last().unwrap_or(0);
    let offset = offset_ms as f64 / 1000.0;
    let mut cues = Vec::new();

    for line in content.lines() {
        let Some((timestamps, text)) = parse_lrc_line(line) else {
            continue;
        };
        for timestamp in timestamps {
            push_cue(
                &mut cues,
                Cue {
                    start: timestamp + offset,
                    end: timestamp + offset,
                    text: text.clone(),
                },
            )?;
        }
    }

    cues.iter_mut()
        .for_each(|cue| cue.start = cue.start.max(0.0));
    sort_and_dedup_cues(&mut cues);
    estimate_lrc_ends(&mut cues);
    Ok(cues)
}

fn lrc_offset(line: &str) -> Option<i64> {
    let line = line.trim();
    let tag = line.strip_prefix('[')?.strip_suffix(']')?;
    let (key, value) = tag.split_once(':')?;
    key.eq_ignore_ascii_case("offset")
        .then(|| value.trim().parse().ok())
        .flatten()
}

fn parse_lrc_line(line: &str) -> Option<(Vec<f64>, String)> {
    let mut remaining = line.trim_start();
    let mut timestamps = Vec::new();
    while let Some(tail) = remaining.strip_prefix('[') {
        let close = tail.find(']')?;
        let timestamp = parse_clock(&tail[..close], 2, 2, 3, true)?;
        timestamps.push(timestamp);
        remaining = tail[close + 1..].trim_start();
    }
    let text = remaining.trim();
    (!timestamps.is_empty() && !text.is_empty()).then(|| (timestamps, text.to_owned()))
}

fn estimate_lrc_ends(cues: &mut [Cue]) {
    let mut next_distinct = 0;
    for index in 0..cues.len() {
        let start = cues[index].start;
        while next_distinct < cues.len() && cues[next_distinct].start <= start {
            next_distinct += 1;
        }
        cues[index].end = if let Some(next) = cues.get(next_distinct) {
            next.start
        } else {
            let end = start + LRC_DEFAULT_DURATION;
            if end > start {
                end
            } else {
                f64::from_bits(start.to_bits() + 1)
            }
        };
    }
}

fn parse_ass(content: &str) -> Result<Vec<Cue>> {
    let default_format = "Layer,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text";
    let mut format: Vec<String> = default_format.split(',').map(str::to_owned).collect();
    let mut in_events = false;
    let mut cues = Vec::new();

    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            if line
                .strip_prefix('[')
                .and_then(|line| line.strip_suffix(']'))
                .is_some_and(|section| section.eq_ignore_ascii_case("Events"))
            {
                in_events = true;
            } else if in_events {
                break;
            }
            continue;
        }
        if !in_events {
            continue;
        }

        if let Some(value) = strip_keyword(line, "Format:") {
            let fields: Vec<String> = value
                .split(',')
                .take(MAX_ASS_FORMAT_FIELDS + 1)
                .map(str::trim)
                .map(str::to_owned)
                .collect();
            ensure!(
                fields.len() <= MAX_ASS_FORMAT_FIELDS,
                "ASS format exceeds the {MAX_ASS_FORMAT_FIELDS}-field limit"
            );
            if ass_column_indices(&fields).is_some() {
                format = fields;
            }
            continue;
        }

        let Some(value) = strip_keyword(line, "Dialogue:") else {
            continue;
        };
        let Some((start_index, end_index, text_index)) = ass_column_indices(&format) else {
            continue;
        };
        let fields: Vec<&str> = value.splitn(format.len(), ',').collect();
        if fields.len() < format.len() {
            continue;
        }
        let Some(start) = parse_ass_timestamp(fields[start_index].trim()) else {
            continue;
        };
        let Some(end) = parse_ass_timestamp(fields[end_index].trim()) else {
            continue;
        };
        let text = clean_ass_text(fields[text_index]);
        if !text.is_empty() {
            push_cue(&mut cues, Cue { start, end, text })?;
        }
    }
    Ok(cues)
}

fn strip_keyword<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let prefix = line.get(..keyword.len())?;
    prefix
        .eq_ignore_ascii_case(keyword)
        .then(|| line[keyword.len()..].trim_start())
}

fn ass_column_indices(fields: &[String]) -> Option<(usize, usize, usize)> {
    let column = |name: &str| {
        fields
            .iter()
            .position(|field| field.eq_ignore_ascii_case(name))
    };
    Some((column("Start")?, column("End")?, column("Text")?))
}

fn parse_ass_timestamp(value: &str) -> Option<f64> {
    if value.contains(',') {
        return None;
    }
    let fraction = value.rsplit_once(':')?.1.split_once('.')?.1;
    (fraction.len() == 2)
        .then(|| parse_clock(value, 3, 2, 2, false))
        .flatten()
}

fn clean_ass_text(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut override_depth = 0;
    for character in text.chars() {
        match character {
            '{' => override_depth += 1,
            '}' if override_depth > 0 => override_depth -= 1,
            _ if override_depth == 0 => output.push(character),
            _ => {}
        }
    }
    output
        .replace("\\N", "\n")
        .replace("\\n", "\n")
        .trim()
        .to_owned()
}

fn detect_language(filename: &str, cues: &[Cue]) -> Option<String> {
    if let Some(language) = language_from_filename(filename) {
        return Some(language);
    }

    let mut counts = LanguageCounts::default();
    for cue in cues {
        for character in cue.text.chars() {
            counts.add(character);
        }
    }
    counts.dominant()
}

#[derive(Default)]
struct LanguageCounts {
    han: usize,
    japanese: usize,
    hangul: usize,
    cyrillic: usize,
    greek: usize,
    hebrew: usize,
    arabic: usize,
    thai: usize,
    devanagari: usize,
}

impl LanguageCounts {
    fn add(&mut self, character: char) {
        let code = character as u32;
        match code {
            0x3040..=0x309F | 0x30A0..=0x30FF | 0xFF66..=0xFF9D => self.japanese += 1,
            0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => self.hangul += 1,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3134F => {
                self.han += 1;
            }
            0x0400..=0x052F => self.cyrillic += 1,
            0x0370..=0x03FF => self.greek += 1,
            0x0590..=0x05FF => self.hebrew += 1,
            0x0600..=0x06FF | 0x0750..=0x077F => self.arabic += 1,
            0x0E00..=0x0E7F => self.thai += 1,
            0x0900..=0x097F => self.devanagari += 1,
            _ => {}
        }
    }

    fn dominant(self) -> Option<String> {
        let scripts = [
            (self.japanese, "ja"),
            (self.hangul, "ko"),
            (self.han, "zh"),
            (self.cyrillic, "ru"),
            (self.greek, "el"),
            (self.hebrew, "he"),
            (self.arabic, "ar"),
            (self.thai, "th"),
            (self.devanagari, "hi"),
        ];
        scripts
            .into_iter()
            .max_by_key(|(count, _)| *count)
            .filter(|(count, _)| *count > 0)
            .map(|(_, language)| language.to_owned())
    }
}

fn language_from_filename(filename: &str) -> Option<String> {
    let stem = Path::new(filename)
        .file_stem()?
        .to_str()?
        .to_ascii_lowercase();
    stem.split(|character: char| !character.is_ascii_alphanumeric())
        .find_map(|token| match token {
            "zh" | "chs" | "chi" => Some("zh".to_owned()),
            "zht" | "cht" => Some("zh-Hant".to_owned()),
            "en" | "eng" => Some("en".to_owned()),
            "ja" | "jp" | "jpn" => Some("ja".to_owned()),
            "ko" | "kr" | "kor" => Some("ko".to_owned()),
            "es" | "spa" => Some("es".to_owned()),
            "fr" | "fra" | "fre" => Some("fr".to_owned()),
            "de" | "ger" | "deu" => Some("de".to_owned()),
            "ru" | "rus" => Some("ru".to_owned()),
            "pt" | "por" => Some("pt".to_owned()),
            "it" | "ita" => Some("it".to_owned()),
            "ar" | "ara" => Some("ar".to_owned()),
            "th" | "tha" => Some("th".to_owned()),
            "vi" | "vie" => Some("vi".to_owned()),
            "id" | "ind" => Some("id".to_owned()),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(start: f64, end: f64, text: &str) -> Cue {
        Cue {
            start,
            end,
            text: text.to_owned(),
        }
    }

    #[test]
    fn serde_uses_camel_case_and_round_trips() {
        let subtitle = Subtitle {
            cues: vec![cue(1.0, 2.0, "hello")],
            language: Some("en".to_owned()),
        };
        let json = serde_json::to_string(&subtitle).unwrap();
        assert_eq!(
            json,
            r#"{"cues":[{"start":1.0,"end":2.0,"text":"hello"}],"language":"en"}"#
        );
        assert_eq!(serde_json::from_str::<Subtitle>(&json).unwrap(), subtitle);
    }

    #[test]
    fn extensions_are_case_insensitive_and_unknown_extensions_fail() {
        assert_eq!(
            Subtitle::parse("00:00:01,000 --> 00:00:02,000\nHi", "track.SrT")
                .unwrap()
                .cues,
            vec![cue(1.0, 2.0, "Hi")]
        );
        assert!(Subtitle::parse("", "track.txt").is_err());
        assert!(Subtitle::parse("", "track").is_err());
    }

    #[test]
    fn input_size_is_capped() {
        let content = "x".repeat(MAX_INPUT_BYTES + 1);
        let error = Subtitle::parse(&content, "track.vtt").unwrap_err();
        assert!(error.to_string().contains("byte limit"));
    }

    #[test]
    fn cue_count_is_capped_before_unbounded_growth() {
        let mut content = String::new();
        for index in 0..=MAX_CUES {
            writeln!(content, "[{:02}:{:02}.00]x", index / 60, index % 60).unwrap();
        }
        assert!(content.len() < MAX_INPUT_BYTES);
        let error = Subtitle::parse(&content, "many.lrc").unwrap_err();
        assert!(error.to_string().contains("cue limit"));
    }

    #[test]
    fn parses_vtt_headers_ignored_blocks_and_markup() {
        let content = "\u{feff}WEBVTT kind: captions\r\n\r\nNOTE ignored\r\n00:00.000 --> 00:01.000\r\nnot a cue\r\n\r\nSTYLE\r\n::cue { color: red }\r\n\r\nREGION\r\nid:fred\r\n\r\n7\r\n00:02.500 --> 00:04.000 align:start\r\n<v Alice>Hello &amp; <b>world</b></v>\r\nSecond &#x1F600; &lt;3\r\n\r\n00:00,000 --> 00:01.000\r\nFirst\r\n";
        let subtitle = Subtitle::parse(content, "track.VTT").unwrap();
        assert_eq!(
            subtitle.cues,
            vec![
                cue(0.0, 1.0, "First"),
                cue(2.5, 4.0, "Hello & world\nSecond 😀 <3"),
            ]
        );
    }

    #[test]
    fn vtt_accepts_hour_minute_second_clocks() {
        let content = "WEBVTT\n\n1\n00:00:06.106 --> 00:00:10.859\nFirst\n\n2\n01:02:03.004 --> 01:02:05.006\nSecond\n";
        let subtitle = Subtitle::parse(content, "track.vtt").unwrap();
        assert_eq!(
            subtitle.cues,
            vec![
                cue(6.106, 10.859, "First"),
                cue(3723.004, 3725.006, "Second")
            ]
        );
    }

    #[test]
    fn vtt_requires_a_header_and_skips_invalid_cues() {
        assert!(Subtitle::parse("00:00.000 --> 00:01.000\nHi", "x.vtt").is_err());
        let content = "WEBVTTX\n\n00:00.000 --> 00:01.000\nHi\n";
        assert!(Subtitle::parse(content, "x.vtt").is_err());

        let content = "WEBVTT\n\nnot a timestamp\nBad\n\n00:00.000 --> 00:00.000\nEmpty duration\n\n00:61.000 --> 00:62.000\nBad minutes\n\n00:01.000 --> 00:02.000\nGood &unknown; <!-- gone -->\n";
        assert_eq!(
            Subtitle::parse(content, "x.vtt").unwrap().cues,
            vec![cue(1.0, 2.0, "Good &unknown;")]
        );
    }

    #[test]
    fn parses_srt_with_or_without_indexes_and_sorts_deduplicates() {
        let content = "3\n00:00:03,000 --> 00:00:04,000\nThird\n\n1\n00:00:01.000 --> 00:00:02,000\n<i>First</i>\nline\n\n1\n00:00:01,000 --> 00:00:02.000\n<i>First</i>\nline\n\n00:00:05.000 --> 00:00:05.000\nSkipped\n\nbroken\n";
        assert_eq!(
            Subtitle::parse(content, "x.srt").unwrap().cues,
            vec![cue(1.0, 2.0, "First\nline"), cue(3.0, 4.0, "Third")]
        );
    }

    #[test]
    fn lrc_supports_multiple_timestamps_metadata_offset_and_estimated_ends() {
        let content = "[ar:Artist]\n[ti:Title]\n[al:Album]\n[offset:-500]\n[00:10.00][00:05.50]Same\n[00:04.00]Earlier\n[bad]ignored\n[00:04]missing fraction\n";
        assert_eq!(
            Subtitle::parse(content, "x.lrc").unwrap().cues,
            vec![
                cue(3.5, 5.0, "Earlier"),
                cue(5.0, 9.5, "Same"),
                cue(9.5, 14.5, "Same"),
            ]
        );
    }

    #[test]
    fn lrc_equal_timestamps_keep_distinct_lyrics_and_negative_times_clamp() {
        let content = "[00:01.00]One\n[00:01.00]Two\n[00:03.00]Three\n[00:01.00]One\n";
        assert_eq!(
            Subtitle::parse(content, "x.lrc").unwrap().cues,
            vec![
                cue(1.0, 3.0, "One"),
                cue(1.0, 3.0, "Two"),
                cue(3.0, 8.0, "Three"),
            ]
        );

        let content = "[offset:-2000]\n[00:01.00]A\n[00:02.00]B\n";
        assert_eq!(
            Subtitle::parse(content, "x.lrc").unwrap().cues,
            vec![cue(0.0, 5.0, "A"), cue(0.0, 5.0, "B")]
        );
    }

    #[test]
    fn lrc_offset_applies_to_the_whole_track() {
        let content = "[00:02.00]B\n[offset:1000]\n[00:01.00]A\n";
        assert_eq!(
            Subtitle::parse(content, "x.lrc").unwrap().cues,
            vec![cue(2.0, 3.0, "A"), cue(3.0, 8.0, "B")]
        );
    }

    #[test]
    fn ass_and_ssa_parse_dialogue_text_with_commas_and_override_tags() {
        let content = "[Script Info]\nTitle: ignored\n\n[Events]\nFormat: Layer,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text\nComment: 0,0:00:00.00,0:00:01.00,,,0,0,0,,ignored\nDialogue: 0,0:00:02.00,0:00:04.50,Default,,0,0,0,,{\\an8}Hello,{\\i1}world\\Nnext\\nline\nDialogue: malformed\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\b1}First{\\b0}\nDialogue: 0,0:00:05.00,0:00:04.00,Default,,0,0,0,,Backwards\n";
        for filename in ["x.ass", "x.SSA"] {
            assert_eq!(
                Subtitle::parse(content, filename).unwrap().cues,
                vec![
                    cue(1.0, 2.0, "First"),
                    cue(2.0, 4.5, "Hello,world\nnext\nline"),
                ]
            );
        }
    }

    #[test]
    fn ass_uses_declared_column_order_and_stops_at_the_next_section() {
        let content = "[Events]\nFormat: Layer,End,Start,Text\nDialogue: 0,0:00:02.00,0:00:01.00,{\\b1}Text, with comma\n[Other]\nDialogue: Ignored,0:00:04.00,0:00:03.00,ignored\n";
        assert_eq!(
            Subtitle::parse(content, "x.ass").unwrap().cues,
            vec![cue(1.0, 2.0, "Text, with comma")]
        );
    }

    #[test]
    fn ass_tolerates_missing_format_and_rejects_malformed_timestamps() {
        let content = "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Good\nDialogue: 0,bad,0:00:02.00,Default,,0,0,0,,Bad start\nDialogue: 0,0:00:01,0:00:02.00,Default,,0,0,0,,Bad fraction\nDialogue: 0,0:00:01.00,0:00:02.00\n";
        assert_eq!(
            Subtitle::parse(content, "x.ass").unwrap().cues,
            vec![cue(1.0, 2.0, "Good")]
        );
    }

    #[test]
    fn language_uses_filename_hints_then_script_detection() {
        let srt = "00:00:01,000 --> 00:00:02,000\nHello\n";
        assert_eq!(
            Subtitle::parse(srt, "movie.zh-CN.srt")
                .unwrap()
                .language
                .as_deref(),
            Some("zh")
        );
        assert_eq!(
            Subtitle::parse(srt, "movie.en.srt")
                .unwrap()
                .language
                .as_deref(),
            Some("en")
        );

        for (text, expected) in [
            ("こんにちは", "ja"),
            ("안녕하세요", "ko"),
            ("你好", "zh"),
            ("Привет", "ru"),
            ("Γειά", "el"),
            ("שלום", "he"),
            ("مرحبا", "ar"),
            ("สวัสดี", "th"),
            ("नमस्ते", "hi"),
        ] {
            let content = format!("00:00:01,000 --> 00:00:02,000\n{text}\n");
            assert_eq!(
                Subtitle::parse(&content, "unknown.srt")
                    .unwrap()
                    .language
                    .as_deref(),
                Some(expected)
            );
        }
        assert!(
            Subtitle::parse(srt, "unknown.srt")
                .unwrap()
                .language
                .is_none()
        );
    }

    #[test]
    fn empty_tracks_and_lone_carriage_returns_are_supported() {
        assert!(Subtitle::parse("", "x.srt").unwrap().cues.is_empty());
        assert!(
            Subtitle::parse("[Script Info]\nTitle: none", "x.ass")
                .unwrap()
                .cues
                .is_empty()
        );
        let content = "1\r00:00:01,000 --> 00:00:02,000\rHello\r";
        assert_eq!(
            Subtitle::parse(content, "x.srt").unwrap().cues,
            vec![cue(1.0, 2.0, "Hello")]
        );
    }
}
