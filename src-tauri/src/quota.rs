//! Quota records + text parsing (stage 2, parser hardened in v0.12).
//!
//! Data honesty rules (design §5.3): every record carries its source and
//! update time; parsing failure yields `None` and the UI shows "unknown"
//! or the previous value with its timestamp — never a fabricated number.
//!
//! v0.12 statement-group coherence: a percent, its reset date and its
//! extra-usage fragment are taken from ONE statement group (the percent
//! line plus the reset/extra lines that follow it, or that immediately
//! precede the first percent). The old parser mixed the last percent
//! with the first reset/extra found anywhere in the text, and let an
//! old weekly-anchored group outrank a newer complete generic group.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaRecord {
    /// Weekly quota remaining, 0..=100. `None` = not read.
    pub remaining_percent: Option<f64>,
    /// Normalized reset time only (e.g. "重置：2027年1月2日 11:54").
    /// Never a raw page/chat line.
    pub reset_text: Option<String>,
    /// Normalized extra-usage fragment only (e.g. "额外额度剩余 40亿词元").
    pub extra_text: Option<String>,
    /// "auto-page" (DOM read) or "manual" (typed / pasted by the user).
    pub source: String,
    pub updated_at: u128,
}

impl QuotaRecord {
    pub fn manual(
        remaining_percent: Option<f64>,
        reset_text: Option<String>,
        extra_text: Option<String>,
        updated_at: u128,
    ) -> Result<Self, String> {
        if let Some(p) = remaining_percent {
            if !p.is_finite() || !(0.0..=100.0).contains(&p) {
                return Err("剩余百分比必须在 0–100 之间".into());
            }
        }
        // v0.12: sanitize BEFORE the all-empty check. The old order
        // accepted e.g. reset="下周重置" (no date) and then
        // record_quota's sanitize silently dropped it, storing an
        // all-empty record the user believed they had filled in.
        let mut record = Self {
            remaining_percent,
            reset_text: clean(reset_text),
            extra_text: clean(extra_text),
            source: "manual".into(),
            updated_at,
        };
        sanitize_record(&mut record);
        if record.remaining_percent.is_none()
            && record.reset_text.is_none()
            && record.extra_text.is_none()
        {
            return Err(
                "请至少填写一项可识别的配额信息（剩余百分比，或如「1月2日 11:54」的重置时间、如「剩余 40亿」的额外额度）"
                    .into(),
            );
        }
        Ok(record)
    }
}

fn clean(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().chars().take(120).collect::<String>())
        .filter(|s| !s.is_empty())
}


/// Anti-cross-account guard (v0.12.1). A page can legitimately show
/// ANOTHER account's quota text (relay messages between the user's
/// own Muses, asking one account about another). Recording that
/// under the page's account is exactly how MoMo ended up with
/// Pengu's 67% / Jan 1 18:22. Drop every line that names a different
/// account, plus quota-ish continuation lines under such a heading,
/// until a line names the page's own account again. Returns the
/// filtered text and whether anything was dropped.
pub fn filter_foreign_quota_lines(
    text: &str,
    own_name: &str,
    other_names: &[String],
) -> (String, bool) {
    let own = own_name.trim().to_lowercase();
    let others: Vec<String> = other_names
        .iter()
        .map(|n| n.trim().to_lowercase())
        .filter(|n| n.chars().count() >= 2 && *n != own)
        .collect();
    if others.is_empty() {
        return (text.to_string(), false);
    }
    let mut kept: Vec<&str> = Vec::new();
    let mut dropped = false;
    let mut foreign_context = false;
    for line in text.lines() {
        let lower = line.to_lowercase();
        let mentions_own = !own.is_empty() && lower.contains(&own);
        let mentions_other = others.iter().any(|n| lower.contains(n.as_str()));
        if mentions_other && !mentions_own {
            foreign_context = true;
            dropped = true;
            continue;
        }
        if mentions_own {
            foreign_context = false;
        }
        if foreign_context {
            // Continuation of the foreign statement: quota-ish lines
            // stay dropped; a clearly unrelated line ends the context.
            let quotaish = line.contains('%')
                || line.contains('％')
                || ["重置", "额外", "额度", "剩余", "已用", "reset", "extra", "quota"]
                    .iter()
                    .any(|k| lower.contains(k));
            if quotaish {
                dropped = true;
                continue;
            }
            foreign_context = false;
        }
        kept.push(line);
    }
    (kept.join("\n"), dropped)
}

/// Parse quota info out of free text (page snippets or a pasted report).
/// Returns `None` when no complete quota statement can be identified —
/// callers must treat that as "unknown", not as zero.
pub fn parse_quota_text(text: &str, source: &str, updated_at: u128) -> Option<QuotaRecord> {
    if let Some(group) = extract_statement_group(text, updated_at) {
        return Some(QuotaRecord {
            remaining_percent: Some(group.remaining),
            reset_text: group.reset_text,
            extra_text: group.extra_text,
            source: source.into(),
            updated_at,
        });
    }
    // JSON payloads (pasted reports; the in-page scanner no longer
    // probes guessed API endpoints, it only reads visible DOM).
    let json = extract_json_quota(text, updated_at)?;
    Some(QuotaRecord {
        remaining_percent: Some(json.remaining),
        reset_text: json.reset_text,
        extra_text: json.extra_text,
        source: source.into(),
        updated_at,
    })
}

/// Data-layer guarantee: reset/extra fields only ever hold normalized
/// fragments. Applied on load (legacy cleanup) and on every
/// record_quota, so page/chat sentences stored by older versions
/// disappear on upgrade and can never come back.
///
/// The dedicated-field variants accept a short bare value the user
/// typed into the reset/extra box ("1月2日 11:54", "剩余 40亿");
/// a long legacy sentence must still pass the free-text rules
/// (reset keyword near the date, extra clause-local fragment).
pub fn sanitize_record(record: &mut QuotaRecord) {
    let at = if record.updated_at > 0 { record.updated_at } else { now_ms() };
    record.reset_text = record.reset_text.take().and_then(|v| {
        if v.chars().count() <= 40 {
            normalize_reset_field(&v, at).or_else(|| normalize_reset_text_at(&v, at))
        } else {
            normalize_reset_text_at(&v, at)
        }
    });
    record.extra_text = record.extra_text.take().and_then(|v| {
        if v.chars().count() <= 40 {
            normalize_extra_field(&v).or_else(|| normalize_extra_text(&v))
        } else {
            normalize_extra_text(&v)
        }
    });
}

pub fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Civil date+time (CST, UTC+8) for a unix-ms timestamp.
fn civil_cst(ms: u128) -> (i64, u32, u32, u32, u32) {
    let secs = (ms / 1000) as i64 + 8 * 3600;
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if m <= 2 { y + 1 } else { y };
    (year, m, d, (tod / 3600) as u32, ((tod % 3600) / 60) as u32)
}

fn days_in_month(year: Option<i64>, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        // Year-less Feb 29 stays possible (next leap occurrence).
        2 => match year {
            Some(y) if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
            Some(_) => 28,
            None => 29,
        },
        _ => 0,
    }
}

fn valid_month_day(year: Option<i64>, month: u32, day: u32) -> bool {
    (1..=12).contains(&month) && day >= 1 && day <= days_in_month(year, month)
}

/// ASCII word search with letter boundaries: "extra" must not match
/// inside "extraordinary", "jan" must not match inside "janitor",
/// "used" must not match inside "unused". A trailing plural "s"
/// still counts ("limits", "resets" is its own keyword anyway).
/// Returns byte positions of matches in `lower` (already lowercased).
fn word_positions(lower: &str, word: &str) -> Vec<usize> {
    let bytes = lower.as_bytes();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(rel) = lower[from..].find(word) {
        let at = from + rel;
        let before_ok = at == 0 || !bytes[at - 1].is_ascii_alphabetic();
        let end = at + word.len();
        let after_ok = end >= bytes.len()
            || !bytes[end].is_ascii_alphabetic()
            || (bytes[end] == b's'
                && (end + 1 >= bytes.len() || !bytes[end + 1].is_ascii_alphabetic()));
        if before_ok && after_ok {
            out.push(at);
        }
        from = at + word.len().max(1);
    }
    out
}

fn contains_word(lower: &str, word: &str) -> bool {
    !word_positions(lower, word).is_empty()
}

/// Does `lower` mention the extra-usage pool (word-bounded)?
fn mentions_extra(lower: &str) -> bool {
    lower.contains("额外") || contains_word(lower, "extra")
}

fn mentions_weekly(lower: &str) -> bool {
    lower.contains("周额度")
        || lower.contains("每周")
        || contains_word(lower, "weekly")
}

fn digits_before(chars: &[char], end: usize, max: usize) -> Option<(String, usize)> {
    let mut start = end;
    while start > 0 && chars[start - 1].is_ascii_digit() && end - start < max {
        start -= 1;
    }
    if start == end {
        return None;
    }
    Some((chars[start..end].iter().collect(), start))
}

fn digits_after(chars: &[char], start: usize, max: usize) -> Option<(String, usize)> {
    let mut end = start;
    while end < chars.len() && chars[end].is_ascii_digit() && end - start < max {
        end += 1;
    }
    if end == start {
        return None;
    }
    Some((chars[start..end].iter().collect(), end))
}

/// Validated "上午/下午/晚上 H:MM (AM/PM)" right after a date.
/// Returns (formatted suffix, char index just past the time).
/// An invalid time (25:99, 下午13:00) yields an empty suffix — the
/// date may still be real, the bogus time is never emitted.
fn time_after(chars: &[char], mut at: usize) -> (String, usize) {
    while at < chars.len() && (chars[at] == ' ' || chars[at] == '　') {
        at += 1;
    }
    let rest: String = chars[at..].iter().collect();
    for period in ["上午", "下午", "晚上", "凌晨"] {
        if let Some(after) = rest.strip_prefix(period) {
            let ac: Vec<char> = after.chars().collect();
            if let Some((h, used)) = digits_after(&ac, 0, 2) {
                if ac.get(used) == Some(&':') || ac.get(used) == Some(&'：') {
                    if let Some((m, mend)) = digits_after(&ac, used + 1, 2) {
                        let (hv, mv) = (h.parse::<u32>().unwrap_or(99), m.parse::<u32>().unwrap_or(99));
                        if (1..=12).contains(&hv) && mv <= 59 && m.len() == 2
                            && !ac.get(mend).map(|c| c.is_ascii_digit()).unwrap_or(false)
                        {
                            return (format!(" {period}{h}:{m}"), at + period.chars().count() + mend);
                        }
                    }
                }
            }
            return (String::new(), at);
        }
    }
    if let Some((h, hend)) = digits_after(chars, at, 2) {
        if chars.get(hend) == Some(&':') || chars.get(hend) == Some(&'：') {
            if let Some((m, mend)) = digits_after(chars, hend + 1, 2) {
                if m.len() != 2 || chars.get(mend).map(|c| c.is_ascii_digit()).unwrap_or(false) {
                    return (String::new(), at);
                }
                let tail: String = chars[mend..].iter().take(8).collect::<String>().to_uppercase();
                let suffix = if tail.contains("PM") {
                    " PM"
                } else if tail.contains("AM") {
                    " AM"
                } else {
                    ""
                };
                let (hv, mv) = (h.parse::<u32>().unwrap_or(99), m.parse::<u32>().unwrap_or(99));
                let hour_ok = if suffix.is_empty() { hv <= 23 } else { (1..=12).contains(&hv) };
                if hour_ok && mv <= 59 {
                    return (format!(" {h}:{m}{suffix}"), mend);
                }
            }
        }
    }
    (String::new(), at)
}

/// A reset keyword must sit right next to the date in free text:
/// before it with only filler between ("重置时间：", "resets on "),
/// or right after the date/time ("1月2日下午1:15（CST）重置").
/// A meeting date elsewhere in the sentence never counts.
fn reset_keyword_near(text: &str, date_start: usize, date_end: usize) -> bool {
    let lower = text.to_lowercase();
    // Char-indexed view for gap checks (byte offsets differ for CJK).
    let chars: Vec<char> = lower.chars().collect();
    let char_of = |byte: usize| lower[..byte.min(lower.len())].chars().count();
    let mut spans: Vec<(usize, usize)> = Vec::new(); // char spans
    for kw in ["重置", "reset", "resets", "resetting"] {
        if kw.is_ascii() {
            for at in word_positions(&lower, kw) {
                spans.push((char_of(at), char_of(at + kw.len())));
            }
        } else {
            let mut from = 0;
            while let Some(rel) = lower[from..].find(kw) {
                let at = from + rel;
                spans.push((char_of(at), char_of(at + kw.len())));
                from = at + kw.len();
            }
        }
    }
    for (ks, ke) in spans {
        if ke <= date_start {
            // Keyword before date: short filler-only gap.
            let gap: String = chars[ke..date_start].iter().collect();
            if gap.chars().count() <= 16
                && gap.chars().all(|c| {
                    c.is_whitespace()
                        || matches!(c, '时' | '间' | '日' | '期' | ':' | '：' | '于' | '在')
                        || c.is_ascii_alphabetic()
                })
                && !gap.contains("额度")
            {
                return true;
            }
        } else if ks >= date_end {
            // Keyword after date/time: only timezone/space filler.
            let gap: String = chars[date_end..ks].iter().collect();
            if gap.chars().count() <= 10
                && gap.chars().all(|c| {
                    c.is_whitespace()
                        || matches!(c, '（' | '）' | '(' | ')' | ':' | '：')
                        || c.is_ascii_alphabetic()
                })
            {
                return true;
            }
        } else {
            return true; // keyword overlaps the date span itself
        }
    }
    false
}

/// Convenience wrapper used by tests; production paths pass an
/// explicit timestamp for cross-year resolution.
#[cfg(test)]
pub fn normalize_reset_text(text: &str) -> Option<String> {
    normalize_reset_text_at(text, now_ms())
}

/// Free-text reset extraction: validated month/day/time, English
/// month word boundaries, and a reset keyword adjacent to the date.
/// A year-less month/day resolves to its NEXT occurrence relative
/// to `at_ms` (cross-year correct).
pub fn normalize_reset_text_at(text: &str, at_ms: u128) -> Option<String> {
    normalize_reset_inner(text, at_ms, true)
}

/// Dedicated reset-field value: a bare date is fine (the user typed
/// it into the reset box), validation still applies.
fn normalize_reset_field(text: &str, at_ms: u128) -> Option<String> {
    normalize_reset_inner(text, at_ms, false)
}

fn normalize_reset_inner(text: &str, at_ms: u128, require_keyword: bool) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let near = |start: usize, end: usize| !require_keyword || reset_keyword_near(text, start, end);
    // Chinese: [YYYY年]M月D日 [time]
    for (i, c) in chars.iter().enumerate() {
        if *c != '月' {
            continue;
        }
        let Some((month, mstart)) = digits_before(&chars, i, 2) else { continue };
        // "123月" is not month 23.
        if mstart > 0 && chars[mstart - 1].is_ascii_digit() {
            continue;
        }
        let Some((day, dend)) = digits_after(&chars, i + 1, 2) else { continue };
        if chars.get(dend) != Some(&'日') {
            continue;
        }
        let (mv, dv) = (month.parse::<u32>().unwrap_or(0), day.parse::<u32>().unwrap_or(0));
        let (year_label, year_val, date_start) =
            if mstart >= 5 && chars[mstart - 1] == '年' {
                match digits_before(&chars, mstart - 1, 4).filter(|(y, ys)| {
                    y.len() == 4 && (*ys == 0 || !chars[ys - 1].is_ascii_digit())
                }) {
                    Some((y, ys)) => {
                        let yv = y.parse::<i64>().unwrap_or(0);
                        if !(2000..=2100).contains(&yv) {
                            continue;
                        }
                        (format!("{y}年"), Some(yv), ys)
                    }
                    None => {
                        let (cy, cm, cd, _, _) = civil_cst(at_ms);
                        let y = if (mv, dv) < (cm, cd) { cy + 1 } else { cy };
                        (format!("{y}年"), Some(y), mstart)
                    }
                }
            } else {
                let (cy, cm, cd, _, _) = civil_cst(at_ms);
                let y = if (mv, dv) < (cm, cd) { cy + 1 } else { cy };
                (format!("{y}年"), Some(y), mstart)
            };
        if !valid_month_day(year_val, mv, dv) {
            continue;
        }
        let (time, tend) = time_after(&chars, dend + 1);
        if near(date_start, tend.max(dend + 1)) {
            return Some(format!("重置：{year_label}{month}月{day}日{time}"));
        }
    }
    // ISO: YYYY-MM-DD [T ]HH:MM
    for i in 0..chars.len().saturating_sub(9) {
        if chars[i + 4] == '-' && chars[i + 7] == '-'
            && chars[i..i + 4].iter().all(|c| c.is_ascii_digit())
            && chars[i + 5..i + 7].iter().all(|c| c.is_ascii_digit())
            && chars[i + 8..i + 10].iter().all(|c| c.is_ascii_digit())
            && (i == 0 || !chars[i - 1].is_ascii_digit())
            && !chars.get(i + 10).map(|c| c.is_ascii_digit()).unwrap_or(false)
        {
            let year: i64 = chars[i..i + 4].iter().collect::<String>().parse().unwrap_or(0);
            let mv: u32 = chars[i + 5..i + 7].iter().collect::<String>().parse().unwrap_or(0);
            let dv: u32 = chars[i + 8..i + 10].iter().collect::<String>().parse().unwrap_or(0);
            if !(2000..=2100).contains(&year) || !valid_month_day(Some(year), mv, dv) {
                continue;
            }
            let date: String = chars[i..i + 10].iter().collect();
            let mut at = i + 10;
            if chars.get(at) == Some(&'T') || chars.get(at) == Some(&' ') {
                at += 1;
            }
            let (time, tend) = time_after(&chars, at);
            if near(i, tend.max(i + 10)) {
                return Some(format!("重置：{date}{time}"));
            }
        }
    }
    // English: Jan 2 / January 2nd / 2 Jan [at 11:54 AM]
    let lower = text.to_lowercase();
    const MONTHS: &[(&str, &str, u32)] = &[
        ("january", "Jan", 1), ("february", "Feb", 2), ("march", "Mar", 3),
        ("april", "Apr", 4), ("may", "May", 5), ("june", "Jun", 6),
        ("july", "Jul", 7), ("august", "Aug", 8), ("september", "Sep", 9),
        ("october", "Oct", 10), ("november", "Nov", 11), ("december", "Dec", 12),
        ("jan", "Jan", 1), ("feb", "Feb", 2), ("mar", "Mar", 3),
        ("apr", "Apr", 4), ("jun", "Jun", 6), ("jul", "Jul", 7),
        ("aug", "Aug", 8), ("sep", "Sep", 9), ("sept", "Sep", 9),
        ("oct", "Oct", 10), ("nov", "Nov", 11), ("dec", "Dec", 12),
    ];
    // Collect every boundary-clean month mention, earliest first, so
    // "market ... resets Jan 2" finds the real one.
    let mut mentions: Vec<(usize, usize, &str, u32)> = Vec::new(); // byte start/end
    for (name, label, mv) in MONTHS {
        for at in word_positions(&lower, name) {
            // "may" the modal verb: only counts with a day number
            // right after it (checked below), same as other months.
            mentions.push((at, at + name.len(), label, *mv));
        }
    }
    mentions.sort_by_key(|m| m.0);
    mentions.dedup_by_key(|m| m.0);
    for (mstart_b, mend_b, label, mv) in mentions {
        let after: Vec<char> = text[mend_b..].chars().collect();
        let mut at = 0;
        if after.get(at) == Some(&'.') {
            at += 1;
        }
        while at < after.len() && after[at] == ' ' {
            at += 1;
        }
        // Month-first: "Jan 2", "Jan. 2nd"
        if let Some((day, dend)) = digits_after(&after, at, 2) {
            let dv = day.parse::<u32>().unwrap_or(0);
            let digit_after = after.get(dend).map(|c| c.is_ascii_digit()).unwrap_or(false);
            if valid_month_day(None, mv, dv) && !digit_after {
                let mut tail_at = dend;
                let tail: String = after[tail_at..].iter().take(2).collect::<String>().to_lowercase();
                if ["st", "nd", "rd", "th"].contains(&tail.as_str()) {
                    tail_at += 2;
                }
                let rest: String = after[tail_at..].iter().collect();
                let (time, time_end) = english_time_tail(&rest);
                let date_start = text[..mstart_b].chars().count();
                let date_end = text[..mend_b].chars().count() + tail_at + time_end;
                if near(date_start, date_end) {
                    return Some(format!("重置：{label} {day}{time}"));
                }
                continue;
            }
        }
        // Day-first: "2 Jan", "2nd January"
        let before: Vec<char> = text[..mstart_b].chars().collect();
        let mut bend = before.len();
        while bend > 0 && before[bend - 1] == ' ' {
            bend -= 1;
        }
        let suffix: String = before[bend.saturating_sub(2)..bend]
            .iter().collect::<String>().to_lowercase();
        if ["st", "nd", "rd", "th"].contains(&suffix.as_str()) {
            bend -= 2;
        }
        if let Some((day, dstart)) = digits_before(&before, bend, 2) {
            let dv = day.parse::<u32>().unwrap_or(0);
            let digit_before = dstart > 0 && before[dstart - 1].is_ascii_digit();
            if valid_month_day(None, mv, dv) && !digit_before {
                let rest: String = text[mend_b..].chars().skip(0).collect();
                let rest = rest.trim_start_matches('.').to_string();
                let (time, time_end) = english_time_tail(&rest);
                let date_end = text[..mend_b].chars().count() + time_end;
                if near(dstart, date_end) {
                    return Some(format!("重置：{label} {day}{time}"));
                }
            }
        }
    }
    None
}

/// Optional "at 11:54 AM" / " 11:54" tail after an English date.
/// Returns (formatted suffix, chars consumed from `rest`).
fn english_time_tail(rest: &str) -> (String, usize) {
    let lower = rest.to_lowercase();
    let chars: Vec<char> = rest.chars().collect();
    let mut at = 0;
    while at < chars.len() && chars[at] == ' ' {
        at += 1;
    }
    let byte_at = rest.char_indices().nth(at).map(|(b, _)| b).unwrap_or(rest.len());
    if lower[byte_at..].starts_with("at ") {
        let (time, tend) = time_after(&chars, at + 3);
        if !time.is_empty() {
            return (time, tend);
        }
        return (String::new(), at);
    }
    // Bare time right after the day ("Jan 2 11:54") — but not a year.
    let (time, tend) = time_after(&chars, at);
    let consumed = if time.is_empty() { 0 } else { tend };
    (time, consumed)
}

/// Format a number without trailing zeros ("1.50" -> "1.5", "40.0" -> "40").
fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        format!("{:.0}", v.round())
    } else {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

const USED_MARKERS: &[&str] = &["已使用", "已用", "used", "usage", "of free"];
const REMAINING_MARKERS: &[&str] = &["剩余", "还剩", "剩", "remaining", "left"];

/// Marker spans (char indices, is_used) in a lowercased clause.
/// English markers are word-bounded ("unused" is not "used").
fn marker_spans(lower: &str) -> Vec<(usize, usize, bool)> {
    let mut markers = Vec::new();
    for (list, is_used) in [(USED_MARKERS, true), (REMAINING_MARKERS, false)] {
        for m in list {
            if m.is_ascii() {
                for at in word_positions(lower, m) {
                    let start = lower[..at].chars().count();
                    markers.push((start, start + m.chars().count(), is_used));
                }
            } else {
                let mut from = 0;
                while let Some(rel) = lower[from..].find(m) {
                    let at = from + rel;
                    let start = lower[..at].chars().count();
                    markers.push((start, start + m.chars().count(), is_used));
                    from = at + m.len();
                }
            }
        }
    }
    markers
}

/// Direction of the marker nearest before `pos` (char index), if any
/// marker ends at or before it. Later markers win over earlier ones,
/// so "已用 0%，剩余 40亿" reads the amount as remaining.
fn direction_before(lower: &str, pos: usize) -> Option<bool> {
    marker_spans(lower)
        .into_iter()
        .filter(|(_, end, _)| *end <= pos)
        .max_by_key(|(_, end, _)| *end)
        .map(|(_, _, is_used)| is_used)
}

/// Extra-usage fragment from one line/clause. The search starts at
/// the extra keyword, so a weekly percent earlier in the same line
/// ("周额度剩余 88%，额外额度已用 0%") is never taken as the extra
/// value, and 已用/剩余 direction is read inside the extra segment.
/// `assume_extra` is for a line under an "Extra usage" heading or a
/// dedicated extra field, where the keyword itself may be absent.
fn extra_fragment(text: &str, assume_extra: bool) -> Option<String> {
    let lower = text.to_lowercase();
    let segment: &str = if let Some(at) = lower.find("额外") {
        &text[at..]
    } else if let Some(at) = word_positions(&lower, "extra").first() {
        &text[*at..]
    } else if assume_extra || text.contains('亿') || text.contains('万') {
        text
    } else {
        return None;
    };
    let seg_lower = segment.to_lowercase();
    let chars: Vec<char> = segment.chars().collect();
    // Amount: [decimal] 亿/万 [个]词元 — "1.5亿" is 1.5, not 5.
    for (i, c) in chars.iter().enumerate() {
        if *c != '亿' && *c != '万' {
            continue;
        }
        let mut end = i;
        while end > 0 && chars[end - 1] == ' ' {
            end -= 1;
        }
        // Walk back over digits and at most one decimal point.
        let mut start = end;
        let mut seen_digit = false;
        let mut seen_dot = false;
        while start > 0 {
            let p = chars[start - 1];
            if p.is_ascii_digit() {
                seen_digit = true;
                start -= 1;
            } else if p == '.' && seen_digit && !seen_dot
                && start >= 2 && chars[start - 2].is_ascii_digit()
            {
                seen_dot = true;
                start -= 1;
            } else {
                break;
            }
        }
        if !seen_digit || (start > 0 && (chars[start - 1] == '.' || chars[start - 1].is_ascii_digit())) {
            continue;
        }
        let num: String = chars[start..end].iter().collect();
        let Ok(value) = num.parse::<f64>() else { continue };
        if !value.is_finite() || value < 0.0 {
            continue;
        }
        // Explicit 已用 before the amount means used; the concise
        // "额外40亿" form (no marker) means remaining by convention.
        let is_used = direction_before(&seg_lower, start).unwrap_or(false);
        let label = if is_used { "已用" } else { "剩余" };
        return Some(format!("额外额度{label} {}{c}词元", fmt_num(value)));
    }
    // Percent inside the extra segment only.
    let pcts = line_percents(&chars);
    for (value, digit_start, pct_at) in &pcts {
        // Nearest marker on either side: "已用 0%", "0% remaining",
        // and "Extra usage: 25% remaining" (remaining is nearer
        // than the "usage" before the number).
        let spans = marker_spans(&seg_lower);
        let before = spans.iter()
            .filter(|(_, end, _)| *end <= *digit_start)
            .map(|(_, end, is_used)| (digit_start - end, *is_used))
            .min_by_key(|(gap, _)| *gap);
        let after = spans.iter()
            .filter(|(s, _, _)| *s > *pct_at && *s - pct_at <= 3)
            .map(|(s, _, is_used)| (s - pct_at - 1, *is_used))
            .min_by_key(|(gap, _)| *gap);
        let nearest = match (before, after) {
            (Some(b), Some(a)) => Some(if a.0 <= b.0 { a.1 } else { b.1 }),
            (Some(b), None) => Some(b.1),
            (None, Some(a)) => Some(a.1),
            (None, None) => None,
        };
        if let Some(is_used) = nearest {
            let label = if is_used { "已用" } else { "剩余" };
            return Some(format!("额外额度{label} {}%", fmt_num(*value)));
        }
    }
    // A bare percent in an extra segment: direction unknown, say so
    // neutrally instead of guessing 已用.
    if let Some((value, _, _)) = pcts.first() {
        return Some(format!("额外额度 {}%", fmt_num(*value)));
    }
    None
}

/// Extract ONLY an extra-usage amount/percent fragment from free
/// text. Heading-aware ("Extra usage" / "0% remaining") and the
/// LAST fragment wins, matching chronological page order.
pub fn normalize_extra_text(text: &str) -> Option<String> {
    let mut found: Option<String> = None;
    let mut under_extra_heading = false;
    for line in text.lines() {
        let lower = line.to_lowercase();
        if let Some(fragment) = extra_fragment(line, under_extra_heading) {
            found = Some(fragment);
            under_extra_heading = false;
            continue;
        }
        if mentions_extra(&lower) && !lower.contains('%') && !lower.contains('％') {
            under_extra_heading = true;
        } else if !line.trim().is_empty() {
            under_extra_heading = false;
        }
    }
    found
}

/// Dedicated extra-field value: "剩余 40亿", "已用 0%", "40亿词元".
fn normalize_extra_field(text: &str) -> Option<String> {
    extra_fragment(text, true)
}

/// Percents on one line: (value, digit start char idx, '%' char idx).
fn line_percents(chars: &[char]) -> Vec<(f64, usize, usize)> {
    let mut out = Vec::new();
    for (i, c) in chars.iter().enumerate() {
        if *c != '%' && *c != '％' {
            continue;
        }
        let mut j = i;
        let mut seen_digit = false;
        while j > 0 {
            let p = chars[j - 1];
            if p.is_ascii_digit() {
                seen_digit = true;
                j -= 1;
            } else if p == '.' && seen_digit && j >= 2 && chars[j - 2].is_ascii_digit() {
                j -= 1;
            } else {
                break;
            }
        }
        if !seen_digit {
            continue;
        }
        // Reject things like "1.2.3%": a dot/digit right before the
        // number means this is a fragment of a longer token.
        if j > 0 && (chars[j - 1] == '.' || chars[j - 1].is_ascii_digit()) {
            continue;
        }
        let num: String = chars[j..i].iter().collect();
        if let Ok(v) = num.parse::<f64>() {
            if v.is_finite() && (0.0..=100.0).contains(&v) {
                out.push((v, j, i));
            }
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    Generic = 1,
    Weekly = 2,
}

fn clause_tier(lower: &str) -> Option<Tier> {
    if mentions_extra(lower) {
        return None; // separate pool; captured as extra_text only
    }
    if mentions_weekly(lower) {
        return Some(Tier::Weekly);
    }
    if lower.contains("额度")
        || lower.contains("剩余")
        || lower.contains("还剩")
        || lower.contains("剩")
        || lower.contains("已用")
        || lower.contains("已使用")
        || ["usage", "quota", "limit", "remaining", "used"]
            .iter()
            .any(|k| contains_word(lower, k))
    {
        return Some(Tier::Generic);
    }
    None
}

/// Split a line into clauses. Separators: ，,。 、；; and a keyword
/// boundary where an extra/weekly statement starts right after a
/// previous percent/amount with only a space (or nothing) between:
/// "剩33% 额外40亿", "额外40亿 周额度剩余88%", "已用0%额外…" style
/// concise reports used to lose the whole line to the extra-pool
/// exclusion. A 剩余/已用 clause after an extra segment also splits
/// ("额外已用0% 剩余88%").
fn split_clauses(line: &str) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let lower = line.to_lowercase();
    let lower_chars: Vec<char> = lower.chars().collect();
    let starts_with_at = |at: usize, kw: &str| -> bool {
        let kw_chars: Vec<char> = kw.chars().collect();
        lower_chars.len() >= at + kw_chars.len()
            && lower_chars[at..at + kw_chars.len()] == kw_chars[..]
    };
    let mut clauses: Vec<String> = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if matches!(c, '，' | ',' | '。' | '、' | '；' | ';') {
            if i > start {
                clauses.push(chars[start..i].iter().collect());
            }
            start = i + 1;
            i += 1;
            continue;
        }
        if i > start {
            let segment: String = lower_chars[start..i].iter().collect();
            let prev_non_space = chars[start..i].iter().rev().find(|c| **c != ' ');
            let boundary_prev = matches!(prev_non_space, Some('%') | Some('％'))
                || prev_non_space.map(|c| c.is_ascii_digit()).unwrap_or(false)
                || prev_non_space.map(|c| matches!(c, '亿' | '万' | '元')).unwrap_or(false);
            if boundary_prev {
                let keyword_here = starts_with_at(i, "额外")
                    || starts_with_at(i, "周额度")
                    || (starts_with_at(i, "extra")
                        && !lower_chars.get(i + 5).map(|c| c.is_ascii_alphabetic()).unwrap_or(false))
                    || (starts_with_at(i, "weekly")
                        && !lower_chars.get(i + 6).map(|c| c.is_ascii_alphabetic()).unwrap_or(false))
                    || (mentions_extra(&segment)
                        && (starts_with_at(i, "剩余")
                            || starts_with_at(i, "还剩")
                            || starts_with_at(i, "已用")
                            || (starts_with_at(i, "remaining")
                                && !lower_chars.get(i + 9).map(|c| c.is_ascii_alphabetic()).unwrap_or(false))));
                if keyword_here {
                    clauses.push(chars[start..i].iter().collect());
                    start = i;
                    continue;
                }
            }
        }
        i += 1;
    }
    if start < chars.len() {
        clauses.push(chars[start..].iter().collect());
    }
    clauses.into_iter().filter(|c| !c.trim().is_empty()).collect()
}

/// A percent that describes a CHANGE ("usage increased by 20%",
/// "已用增加了20%") is a delta, not a level — never a reading.
fn is_delta_percent(lower: &str, digit_start: usize) -> bool {
    let before: String = lower.chars().take(digit_start).collect();
    let trimmed = before.trim_end();
    for verb in [
        "increased", "decreased", "rose", "risen", "fell", "fallen",
        "grew", "dropped", "climbed", "jumped", "went up", "went down",
    ] {
        if let Some(at) = word_positions(trimmed, verb).last() {
            let between = &trimmed[at + verb.len()..];
            if between.trim() == "by" || between.trim().is_empty() {
                return true;
            }
        }
    }
    for verb in ["增加了", "减少了", "上升了", "下降了", "增长了", "增加了约", "上升", "下降", "增加", "减少"] {
        if trimmed.ends_with(verb) {
            return true;
        }
    }
    false
}

/// Implied remaining percent for one clause, if direction is
/// decidable. Direction markers bind to a percent only when adjacent
/// to it: before ("已用 2%", "剩余 98%") or after ("6% used",
/// "98% remaining"). A percent whose nearest markers disagree at
/// equal distance is skipped, not guessed. A weekly clause with a
/// single percent and no marker ("Weekly limit 46%") reads as
/// remaining — except "Weekly usage is currently at 6%", where the
/// usage-at phrasing means 6% USED (remaining 94).
fn clause_implied_remaining(clause: &str, tier: Tier) -> Option<f64> {
    let lower = clause.to_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    let pcts: Vec<(f64, usize, usize)> = line_percents(&chars)
        .into_iter()
        .filter(|(_, digit_start, _)| !is_delta_percent(&lower, *digit_start))
        .collect();
    if pcts.is_empty() {
        return None;
    }
    let markers = marker_spans(&lower);
    let mut implied: Vec<f64> = Vec::new();
    let mut ambiguous: Vec<f64> = Vec::new();
    for (value, digit_start, pct_at) in &pcts {
        let mut best: Option<(usize, bool)> = None;
        let mut tied_opposite = false;
        for (m_start, m_end, is_used) in &markers {
            let gap = if *m_end <= *digit_start {
                digit_start - m_end
            } else if *m_start > *pct_at {
                m_start - pct_at - 1
            } else {
                continue;
            };
            if gap > 6 {
                continue;
            }
            match best {
                None => best = Some((gap, *is_used)),
                Some((g, _)) if gap < g => {
                    best = Some((gap, *is_used));
                    tied_opposite = false;
                }
                Some((g, u)) if gap == g && u != *is_used => tied_opposite = true,
                _ => {}
            }
        }
        if tied_opposite {
            ambiguous.push(*value);
            continue;
        }
        if let Some((_, is_used)) = best {
            implied.push(if is_used { 100.0 - value } else { *value });
        }
    }
    if implied.is_empty() {
        if tier == Tier::Weekly && pcts.len() == 1 {
            // "Weekly usage is currently at 6%" / "usage at 6%":
            // the level of usage, i.e. used — not remaining.
            let before: String = lower.chars().take(pcts[0].1).collect();
            let usage_at = (contains_word(&before, "usage") || contains_word(&before, "used"))
                && (before.trim_end().ends_with("at")
                    || before.contains("currently"));
            if usage_at {
                return Some(100.0 - pcts[0].0);
            }
            return Some(pcts[0].0);
        }
        return None;
    }
    let first = implied[0];
    if ambiguous.iter().any(|v| (v - first).abs() > 1.5 && (100.0 - v - first).abs() > 1.5) {
        return None;
    }
    if implied.iter().any(|v| (v - first).abs() > 1.5) {
        return None;
    }
    Some(first.clamp(0.0, 100.0))
}

struct StatementGroup {
    tier: Tier,
    remaining: f64,
    /// Line carried both used+remaining markers (complete alone).
    pair: bool,
    reset_text: Option<String>,
    extra_text: Option<String>,
}

impl StatementGroup {
    fn complete(&self) -> bool {
        self.tier == Tier::Weekly
            || self.pair
            || self.reset_text.is_some()
            || self.extra_text.is_some()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Heading {
    Weekly,
    Extra,
}

/// Group-coherent extraction. Each accepted percent line anchors a
/// group; following reset/extra lines attach to that group (a
/// reset/extra seen before the first percent attaches forward).
/// The LAST complete group wins — a newer complete generic
/// statement beats an older weekly one, while a bare incomplete
/// generic mention never displaces a weekly reading.
fn extract_statement_group(text: &str, at_ms: u128) -> Option<StatementGroup> {
    let normalized = text.replace(['；', ';'], "\n");
    let mut groups: Vec<StatementGroup> = Vec::new();
    let mut pending_reset: Option<String> = None;
    let mut pending_extra: Option<String> = None;
    let mut heading: Option<Heading> = None;

    // Attach a reset/extra fragment to the current (last) group, or
    // hold it for the first percent still to come.
    macro_rules! attach {
        (reset, $v:expr) => {
            if let Some(v) = $v {
                if let Some(g) = groups.last_mut() {
                    g.reset_text = Some(v);
                } else {
                    pending_reset = Some(v);
                }
            }
        };
        (extra, $v:expr) => {
            if let Some(v) = $v {
                if let Some(g) = groups.last_mut() {
                    g.extra_text = Some(v);
                } else {
                    pending_extra = Some(v);
                }
            }
        };
    }

    for raw_line in normalized.lines() {
        // A pasted mega-line must not make clause splitting quadratic;
        // quota statements are short, keep the tail.
        let line_owned: String;
        let line: &str = if raw_line.chars().count() > 2000 {
            line_owned = raw_line.chars().skip(raw_line.chars().count() - 2000).collect();
            &line_owned
        } else {
            raw_line
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            // Blank lines do not break a heading ("Weekly limit",
            // blank, "6% used" is still one statement).
            continue;
        }
        let lower = line.to_lowercase();
        let has_percent = lower.contains('%') || lower.contains('％');
        if !has_percent {
            let reset = normalize_reset_text_at(line, at_ms);
            let extra = extra_fragment(line, heading == Some(Heading::Extra));
            let had_fragment = reset.is_some() || extra.is_some();
            attach!(reset, reset);
            attach!(extra, extra);
            if mentions_extra(&lower) && extra_fragment(line, false).is_none() {
                heading = Some(Heading::Extra);
            } else if mentions_weekly(&lower) {
                heading = Some(Heading::Weekly);
            } else if !had_fragment {
                heading = None;
            }
            continue;
        }
        // Percent line: evaluate clause by clause.
        let clauses = split_clauses(line);
        // A used+remaining pair is a weekly statement even when it
        // happens to follow an extra heading.
        let line_is_pair = {
            let non_extra: Vec<String> = clauses.iter()
                .map(|c| c.to_lowercase())
                .filter(|c| !mentions_extra(c))
                .collect();
            let used = non_extra.iter().any(|c| {
                c.contains("已用") || c.contains("已使用") || contains_word(c, "used")
            });
            let remaining = non_extra.iter().any(|c| {
                c.contains("剩余") || contains_word(c, "remaining")
            });
            used && remaining
        };
        let mut candidates: Vec<(Tier, f64)> = Vec::new();
        let mut line_extra: Option<String> = None;
        let mut saw_used = false;
        let mut saw_remaining = false;
        for (idx, clause) in clauses.iter().enumerate() {
            let cl = clause.to_lowercase();
            if !cl.contains('%') && !cl.contains('％') {
                continue;
            }
            if mentions_extra(&cl) {
                if let Some(f) = extra_fragment(clause, false) {
                    line_extra = Some(f);
                }
                continue;
            }
            if cl.contains("已用") || cl.contains("已使用") || contains_word(&cl, "used") {
                saw_used = true;
            }
            if cl.contains("剩余") || contains_word(&cl, "remaining") {
                saw_remaining = true;
            }
            let own_tier = clause_tier(&cl);
            // An extra heading only claims a percent line that has
            // no quota identity of its own; it must not swallow the
            // weekly line that happens to follow it.
            if own_tier != Some(Tier::Weekly) && !line_is_pair
                && heading == Some(Heading::Extra) && idx == 0 {
                if let Some(f) = extra_fragment(clause, true) {
                    line_extra = Some(f);
                }
                continue;
            }
            let tier = match (own_tier, heading) {
                (Some(t), Some(Heading::Weekly)) if idx == 0 => t.max(Tier::Weekly),
                (Some(t), _) => t,
                (None, Some(Heading::Weekly)) if idx == 0 => Tier::Weekly,
                (None, _) => continue,
            };
            if let Some(v) = clause_implied_remaining(clause, tier) {
                candidates.push((tier, v));
            }
        }
        let line_heading = heading.take();
        let _ = line_heading;
        if candidates.is_empty() {
            // Extra-pool percent or unrelated percent line.
            line_extra = extra_fragment(line, false).or(line_extra);
            attach!(extra, line_extra);
            attach!(reset, normalize_reset_text_at(line, at_ms));
            continue;
        }
        // Clauses of one line disagreeing = conflict, skip the line
        // whole ("周额度已用 2%，剩余 50%") including its reset/extra.
        let first_v = candidates[0].1;
        if candidates.iter().any(|(_, v)| (v - first_v).abs() > 1.5) {
            continue;
        }
        let tier = candidates.iter().map(|(t, _)| *t).max().unwrap_or(Tier::Generic);
        let mut group = StatementGroup {
            tier,
            remaining: first_v,
            pair: saw_used && saw_remaining,
            reset_text: pending_reset.take(),
            extra_text: pending_extra.take(),
        };
        // Same-line reset/extra belong to this group.
        if let Some(r) = normalize_reset_text_at(line, at_ms) {
            group.reset_text = Some(r);
        }
        if let Some(e) = extra_fragment(line, false).or(line_extra) {
            group.extra_text = Some(e);
        }
        groups.push(group);
    }
    groups.into_iter().rev().find(|g| g.complete())
}

struct JsonQuota {
    remaining: f64,
    reset_text: Option<String>,
    extra_text: Option<String>,
}

/// Normalize a JSON key for exact matching: lowercase, drop _/-.
/// Exact match only — "unusedPercent" must not read as usedPercent,
/// and a key merely CONTAINING a known name is not that field.
fn normalize_json_key(key: &str) -> String {
    key.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// (is_used, is_fraction) for a percent key, if it is one. A
/// weekly/quota/limit/free prefix is allowed ("weeklyUsedPercent");
/// any other prefix ("un…", "extra…") is not the weekly field.
fn json_percent_kind(normalized: &str) -> Option<(bool, bool)> {
    const KINDS: &[(&str, bool, bool)] = &[
        ("remainingpercent", false, false),
        ("percentremaining", false, false),
        ("usedpercent", true, false),
        ("percentused", true, false),
        ("usagepercent", true, false),
        ("utilizationpercent", true, false),
        ("usedfraction", true, true),
        ("usagefraction", true, true),
        ("remainingfraction", false, true),
    ];
    for (name, is_used, is_fraction) in KINDS {
        if normalized == *name {
            return Some((*is_used, *is_fraction));
        }
        if let Some(prefix) = normalized.strip_suffix(name) {
            if ["weekly", "quota", "limit", "free"].contains(&prefix) {
                return Some((*is_used, *is_fraction));
            }
        }
    }
    None
}

fn json_reset_value(value: &serde_json::Value, at_ms: u128) -> Option<String> {
    match value {
        serde_json::Value::String(s) => normalize_reset_field(s, at_ms),
        serde_json::Value::Number(n) => {
            // Epoch seconds or milliseconds.
            let v = n.as_f64()?;
            if !v.is_finite() || v <= 0.0 {
                return None;
            }
            let ms = if v > 1e12 { v as u128 } else if v > 1e9 { (v * 1000.0) as u128 } else {
                return None;
            };
            let (y, m, d, hh, mm) = civil_cst(ms);
            if !(2000..=2100).contains(&y) {
                return None;
            }
            Some(format!("重置：{y}-{m:02}-{d:02} {hh:02}:{mm:02}"))
        }
        _ => None,
    }
}

/// Real JSON parsing with serde_json (v0.12): null values are
/// ignored instead of stealing the next number, scientific notation
/// works, an "extra" object appearing BEFORE the weekly object does
/// not poison it, and key names match exactly, not by substring.
/// Conflicting weekly values yield `None`, never first-wins.
fn extract_json_quota(text: &str, at_ms: u128) -> Option<JsonQuota> {
    // Find JSON values embedded in the text (pure JSON or a snippet).
    let mut roots: Vec<serde_json::Value> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' || bytes[i] == b'[' {
            let mut stream = serde_json::Deserializer::from_str(&text[i..])
                .into_iter::<serde_json::Value>();
            match stream.next() {
                Some(Ok(value)) => {
                    // Skip past the whole value: rescanning inside it
                    // would re-add nested objects (e.g. the "extra"
                    // pool) as independent roots.
                    i += stream.byte_offset().max(1);
                    roots.push(value);
                }
                _ => i += 1,
            }
            if roots.len() >= 8 {
                break;
            }
        } else {
            i += 1;
        }
    }
    if roots.is_empty() {
        return None;
    }
    let mut implied: Vec<f64> = Vec::new();
    let mut reset_text: Option<String> = None;
    let mut extra_text: Option<String> = None;
    fn walk(
        value: &serde_json::Value,
        in_extra: bool,
        at_ms: u128,
        implied: &mut Vec<f64>,
        reset_text: &mut Option<String>,
        extra_text: &mut Option<String>,
        depth: usize,
    ) {
        if depth > 12 {
            return;
        }
        match value {
            serde_json::Value::Object(map) => {
                for (key, val) in map {
                    let normalized = normalize_json_key(key);
                    let key_is_extra = normalized.contains("extra");
                    if let Some((is_used, is_fraction)) = json_percent_kind(&normalized) {
                        // Numbers only: null/bool/object never parse,
                        // and never steal a neighbouring value.
                        let number = match val {
                            serde_json::Value::Number(n) => n.as_f64(),
                            serde_json::Value::String(s) => s.trim().parse::<f64>().ok(),
                            _ => None,
                        };
                        if let Some(v) = number {
                            let pct = if is_fraction { v * 100.0 } else { v };
                            if v.is_finite()
                                && pct.is_finite()
                                && (0.0..=100.0).contains(&pct)
                                && (!is_fraction || (0.0..=1.0).contains(&v))
                            {
                                if in_extra || key_is_extra {
                                    if extra_text.is_none() {
                                        let label = if is_used { "已用" } else { "剩余" };
                                        *extra_text = Some(format!(
                                            "额外额度{label} {}%",
                                            fmt_num(pct)
                                        ));
                                    }
                                } else {
                                    implied.push(if is_used { 100.0 - pct } else { pct });
                                }
                            }
                        }
                        continue;
                    }
                    if !in_extra
                        && !key_is_extra
                        && ["resetsat", "resetat", "nextreset", "resettime", "resetdate", "resets", "reset"]
                            .contains(&normalized.as_str())
                    {
                        if reset_text.is_none() {
                            *reset_text = json_reset_value(val, at_ms);
                        }
                        continue;
                    }
                    walk(val, in_extra || key_is_extra, at_ms, implied, reset_text, extra_text, depth + 1);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    walk(item, in_extra, at_ms, implied, reset_text, extra_text, depth + 1);
                }
            }
            _ => {}
        }
    }
    for root in &roots {
        walk(root, false, at_ms, &mut implied, &mut reset_text, &mut extra_text, 0);
    }
    let first = *implied.first()?;
    if implied.iter().any(|v| (v - first).abs() > 1.5) {
        return None;
    }
    Some(JsonQuota { remaining: first, reset_text, extra_text })
}

/// A held suspect auto reading (v0.12): value + reset + when it was
/// held. Confirmation must agree on value AND reset (normalized),
/// and arrive within the TTL — a stale suspect from hours ago must
/// not bless a later unrelated reading, and manual entry clears it.
#[derive(Debug, Clone)]
pub struct Suspect {
    pub remaining_percent: f64,
    pub reset_text: Option<String>,
    pub held_at_ms: u128,
}

pub const SUSPECT_TTL_MS: u128 = 2 * 60 * 60 * 1000;

/// Canonical (month, day, hour, minute, year-if-known) of a reset
/// fragment, for format-insensitive comparison:
/// "重置：2027年1月2日 11:54" == "重置：2027-01-02 11:54".
fn reset_canonical(text: &str) -> Option<(u32, u32, Option<u32>, Option<u32>, Option<i64>)> {
    let normalized = normalize_reset_field(text, now_ms())?;
    let chars: Vec<char> = normalized.chars().collect();
    // English "重置：Jan 2 11:54 AM"
    let lower = normalized.to_lowercase();
    for (name, mv) in [
        ("jan", 1), ("feb", 2), ("mar", 3), ("apr", 4), ("may", 5), ("jun", 6),
        ("jul", 7), ("aug", 8), ("sep", 9), ("oct", 10), ("nov", 11), ("dec", 12),
    ] {
        if let Some(at) = word_positions(&lower, name).first() {
            let after: Vec<char> = normalized[at + name.len()..].chars().collect();
            let mut i = 0;
            while i < after.len() && after[i] == ' ' {
                i += 1;
            }
            if let Some((day, dend)) = digits_after(&after, i, 2) {
                let (time, _) = english_time_tail(&after[dend..].iter().collect::<String>());
                let (hh, mm) = parse_time_suffix(&time);
                return Some((mv, day.parse().ok()?, hh, mm, None));
            }
        }
    }
    // Chinese / ISO: collect numbers in order.
    let mut nums: Vec<(i64, usize)> = Vec::new(); // value, digit count
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let s: String = chars[start..i].iter().collect();
            nums.push((s.parse().unwrap_or(0), s.len()));
        } else {
            i += 1;
        }
    }
    // Period markers adjust the hour.
    let period = if normalized.contains("下午") || normalized.contains("晚上") || normalized.contains(" PM") {
        Some(12)
    } else if normalized.contains("上午") || normalized.contains("凌晨") || normalized.contains(" AM") {
        Some(0)
    } else {
        None
    };
    let adjust = |h: i64| -> u32 {
        match period {
            Some(12) if h < 12 => (h + 12) as u32,
            Some(0) if h == 12 => 0,
            _ => h as u32,
        }
    };
    match nums.as_slice() {
        [(y, 4), (m, _), (d, _), (h, _), (min, _)] => {
            Some((*m as u32, *d as u32, Some(adjust(*h)), Some(*min as u32), Some(*y)))
        }
        [(y, 4), (m, _), (d, _)] => Some((*m as u32, *d as u32, None, None, Some(*y))),
        [(m, _), (d, _), (h, _), (min, _)] => {
            Some((*m as u32, *d as u32, Some(adjust(*h)), Some(*min as u32), None))
        }
        [(m, _), (d, _)] => Some((*m as u32, *d as u32, None, None, None)),
        _ => None,
    }
}

fn parse_time_suffix(time: &str) -> (Option<u32>, Option<u32>) {
    // time like " 11:54 AM" / " 下午1:15" / ""
    let chars: Vec<char> = time.chars().collect();
    let mut nums: Vec<i64> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            nums.push(chars[start..i].iter().collect::<String>().parse().unwrap_or(0));
        } else {
            i += 1;
        }
    }
    if nums.len() < 2 {
        return (None, None);
    }
    let mut h = nums[0] as u32;
    if (time.contains("PM") || time.contains("下午") || time.contains("晚上")) && h < 12 {
        h += 12;
    }
    if (time.contains("AM") || time.contains("上午") || time.contains("凌晨")) && h == 12 {
        h = 0;
    }
    (Some(h), Some(nums[1] as u32))
}

/// Two reset fragments describe the same reset moment. Unknown
/// components (year/time on one side) do not contradict.
pub fn resets_equal(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            if x.trim() == y.trim() {
                return true;
            }
            match (reset_canonical(x), reset_canonical(y)) {
                (Some(p), Some(q)) => {
                    p.0 == q.0
                        && p.1 == q.1
                        && (p.2.is_none() || q.2.is_none() || p.2 == q.2)
                        && (p.3.is_none() || q.3.is_none() || p.3 == q.3)
                        && (p.4.is_none() || q.4.is_none() || p.4 == q.4)
                }
                _ => false,
            }
        }
        _ => false,
    }
}

/// Plausibility guard for *automatic* readings. A sudden huge drop
/// minutes after a trusted reading, or a rise with no new reset
/// date, is held for one confirmation: the caller keeps the old
/// value and only accepts the new level when a second reading
/// agrees with the held suspect (value + reset, within TTL).
/// Manual entry is never guarded — the user typed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoDecision {
    Accept,
    HoldForConfirmation,
}

pub fn decide_auto_reading(
    previous: Option<&QuotaRecord>,
    pending_suspect: Option<&Suspect>,
    new_remaining: f64,
    new_reset_text: Option<&str>,
    now_ms: u128,
) -> AutoDecision {
    if !new_remaining.is_finite() {
        return AutoDecision::HoldForConfirmation;
    }
    // A second reading agreeing with the held suspect (same value,
    // same reset, still fresh) confirms it.
    if let Some(suspect) = pending_suspect {
        let fresh = now_ms.saturating_sub(suspect.held_at_ms) <= SUSPECT_TTL_MS;
        if fresh
            && (suspect.remaining_percent - new_remaining).abs() <= 1.5
            && resets_equal(suspect.reset_text.as_deref(), new_reset_text)
        {
            return AutoDecision::Accept;
        }
    }
    let Some(prev) = previous else { return AutoDecision::Accept };
    let Some(prev_pct) = prev.remaining_percent else { return AutoDecision::Accept };
    if !prev_pct.is_finite() {
        return AutoDecision::Accept;
    }
    let age_ms = now_ms.saturating_sub(prev.updated_at);
    let drop = prev_pct - new_remaining;
    // >60 points gone within 15 minutes of a trusted reading: hold.
    if drop > 60.0 && age_ms < 15 * 60 * 1000 {
        return AutoDecision::HoldForConfirmation;
    }
    // Remaining quota only goes UP at a reset. An auto reading
    // higher than the trusted value with no new reset date is held
    // instead of overwriting — especially a manual value.
    let rise = new_remaining - prev_pct;
    let reset_changed = match (prev.reset_text.as_deref(), new_reset_text) {
        (Some(old), Some(new)) => !resets_equal(Some(old), Some(new)),
        _ => false,
    };
    if rise > 0.5 && !reset_changed && age_ms < 24 * 60 * 60 * 1000 {
        return AutoDecision::HoldForConfirmation;
    }
    AutoDecision::Accept
}

/// Low-quota judgement: known remaining strictly below threshold.
/// Unknown quota is never low — we do not guess.
pub fn is_low(record: &QuotaRecord, threshold: f64) -> bool {
    matches!(record.remaining_percent, Some(p) if p.is_finite() && p < threshold)
}

/// Identity of the current quota cycle for de-duplication: the reset
/// text as reported. A new reset text means a new cycle.
pub fn cycle_key(record: &QuotaRecord) -> String {
    record.reset_text.clone().unwrap_or_else(|| "no-reset-text".into())
}

/// Should a system notification fire now? True only when
/// notifications are enabled, the quota is low, and we have not
/// already notified for this account in this cycle.
pub fn should_notify(
    last_notified_cycle: Option<&str>,
    record: &QuotaRecord,
    threshold: f64,
    notify_enabled: bool,
) -> bool {
    notify_enabled
        && is_low(record, threshold)
        && last_notified_cycle != Some(cycle_key(record).as_str())
}

#[cfg(test)]
mod tests {

    #[test]
    fn foreign_account_quota_text_is_dropped() {
        // The exact cross-record: Pengu's concise statement visible
        // in MoMo's page must not parse as MoMo's quota.
        let others = vec!["Pengu".to_string(), "Sunny".to_string()];
        let (filtered, dropped) = filter_foreign_quota_lines(
            "Pengu剩33%，1月1日18:22重置，额外40亿。",
            "MoMo",
            &others,
        );
        assert!(dropped);
        assert!(parse_quota_text(&filtered, "auto-page", now_ms()).is_none());
        // Own statement survives, foreign line in same page dropped.
        let (filtered, dropped) = filter_foreign_quota_lines(
            "Pengu剩33%，1月1日18:22重置\nMoMo 本周免费额度已用 20%、剩余 80%，1月2日 11:54 重置",
            "MoMo",
            &others,
        );
        assert!(dropped);
        let rec = parse_quota_text(&filtered, "auto-page", now_ms()).unwrap();
        assert_eq!(rec.remaining_percent, Some(80.0));
        // Heading + continuation lines.
        let (filtered, _) = filter_foreign_quota_lines(
            "Pengu 的额度：\n已用 67%，剩余 33%\n1月1日 18:22 重置",
            "MoMo",
            &others,
        );
        assert!(parse_quota_text(&filtered, "auto-page", now_ms()).is_none());
        // Unnamed own statement untouched.
        let (filtered, dropped) = filter_foreign_quota_lines(
            "本周免费额度已用 20%、剩余 80%，1月2日 11:54 重置",
            "MoMo",
            &others,
        );
        assert!(!dropped);
        assert_eq!(
            parse_quota_text(&filtered, "auto-page", now_ms())
                .unwrap()
                .remaining_percent,
            Some(80.0)
        );
    }
    use super::*;

    fn rec(percent: Option<f64>, reset: Option<&str>) -> QuotaRecord {
        QuotaRecord {
            remaining_percent: percent,
            reset_text: reset.map(|s| s.to_string()),
            extra_text: None,
            source: "auto".into(),
            updated_at: 1,
        }
    }

    #[test]
    fn parses_chinese_report() {
        let text = "周额度已用 2%、剩余 98%，重置时间 1月2日 11:54 CST；额外额度已用 0%、剩余 30 亿个词元";
        let q = parse_quota_text(text, "manual", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(98.0));
        assert!(q.reset_text.unwrap().contains("重置"));
        assert!(q.extra_text.unwrap().contains("额外"));
    }

    #[test]
    fn parses_english_usage() {
        let text = "Usage: 2% of free weekly limit.\nWeekly limit resets Jan 2 at 11:54 AM CST\n额外的使用额度: 已使用 0%（剩余 30 亿个词元）";
        let q = parse_quota_text(text, "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(98.0));
    }

    #[test]
    fn parses_remaining_only() {
        let q = parse_quota_text("Weekly quota: 46% remaining", "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(46.0));
    }

    #[test]
    fn parses_settings_usage_and_json() {
        let q = parse_quota_text("Usage\nWeekly limit\n6% used\nWeekly limit resets on Jan 2", "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(94.0));
        let q = parse_quota_text("{\"usedPercent\": 6, \"weekly\": true}", "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(94.0));
        let q = parse_quota_text("{\"remainingPercent\": 88}", "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(88.0));
    }

    #[test]
    fn unknown_when_no_percentage() {
        assert!(parse_quota_text("Welcome back! Start a new chat.", "auto", 1).is_none());
        assert!(parse_quota_text("额度信息暂时不可用", "auto", 1).is_none());
        assert!(parse_quota_text("battery 80%", "auto", 1).is_none());
    }

    #[test]
    fn low_quota_notification_decision() {
        let low = rec(Some(12.0), Some("重置时间 1月2日"));
        assert!(is_low(&low, 20.0));
        assert!(!is_low(&rec(Some(20.0), None), 20.0), "等于阈值不算低量");
        assert!(!is_low(&rec(None, None), 20.0), "未知不猜");
        assert!(should_notify(None, &low, 20.0, true));
        assert!(!should_notify(Some(&cycle_key(&low)), &low, 20.0, true));
        let next_cycle = rec(Some(8.0), Some("重置时间 1月9日"));
        assert!(should_notify(Some(&cycle_key(&low)), &next_cycle, 20.0, true));
        assert!(!should_notify(None, &low, 20.0, false));
        assert!(!should_notify(None, &rec(Some(90.0), None), 20.0, true));
        assert!(should_notify(None, &rec(Some(30.0), None), 50.0, true));
    }

    #[test]
    fn manual_validation_and_sanitize_all_empty() {
        assert!(QuotaRecord::manual(Some(101.0), None, None, 1).is_err());
        assert!(QuotaRecord::manual(None, None, None, 1).is_err());
        assert!(QuotaRecord::manual(Some(50.0), None, None, 1).is_ok());
        assert!(QuotaRecord::manual(Some(f64::NAN), None, None, 1).is_err());
        assert!(QuotaRecord::manual(Some(f64::INFINITY), None, None, 1).is_err());
        // v0.12: sanitize-after-empty must error, not store a blank.
        assert!(QuotaRecord::manual(None, Some("下周重置".into()), None, 1).is_err());
        assert!(QuotaRecord::manual(None, None, Some("很多".into()), 1).is_err());
        assert!(QuotaRecord::manual(None, Some("13月40日".into()), None, 1).is_err());
        // Bare dedicated-field values still work.
        let q = QuotaRecord::manual(None, Some("1月2日 11:54".into()), None, 1).unwrap();
        assert!(q.reset_text.unwrap().contains("1月2日"));
        let q = QuotaRecord::manual(None, None, Some("剩余 40亿".into()), 1).unwrap();
        assert_eq!(q.extra_text.as_deref(), Some("额外额度剩余 40亿词元"));
        // Garbage reset next to a real percent: dropped, not fatal.
        let q = QuotaRecord::manual(Some(50.0), Some("下周重置".into()), None, 1).unwrap();
        assert_eq!(q.reset_text, None);
    }

    #[test]
    fn no_cross_line_or_extra_pool_contamination() {
        let text = "Usage\nWeekly limit\n6% used\nExtra usage\n0% remaining";
        let q = parse_quota_text(text, "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(94.0));
        assert_eq!(q.extra_text.as_deref(), Some("额外额度剩余 0%"));
        assert!(parse_quota_text("Extra usage: 100% used", "auto", 1).is_none());
        assert!(parse_quota_text("额外的使用额度: 已使用 100%", "auto", 1).is_none());
        assert!(parse_quota_text("进度 100%\nWeekly limit resets Jan 2", "auto", 1).is_none());
        assert!(parse_quota_text("battery 80%\nusage settings", "auto", 1).is_none());
        let text = "Usage 50% used\nWeekly limit 6% used";
        assert_eq!(parse_quota_text(text, "auto", 1).unwrap().remaining_percent, Some(94.0));
    }

    #[test]
    fn conflicts_and_garbage_are_unknown() {
        // Two complete weekly groups: latest wins.
        assert_eq!(parse_quota_text("Weekly limit 6% used\nWeekly limit 100% used", "auto", 1)
            .unwrap().remaining_percent, Some(0.0));
        assert!(parse_quota_text("周额度已用 2%，剩余 50%", "auto", 1).is_none());
        assert!(parse_quota_text("Weekly limit 150% used", "auto", 1).is_none());
        assert!(parse_quota_text("Weekly limit 1.2.3% used", "auto", 1).is_none());
        assert!(parse_quota_text("Weekly limit NaN% used", "auto", 1).is_none());
        assert!(parse_quota_text("", "auto", 1).is_none());
        assert!(parse_quota_text("{\"usedPercent\":6,\"remainingPercent\":10}", "auto", 1).is_none());
        assert!(parse_quota_text("{\"extra\":{\"usedPercent\":100}}", "auto", 1).is_none());
        let q = parse_quota_text("{\"weekly\":{\"usedPercent\":6},\"extra\":{\"usedPercent\":100}}", "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(94.0));
        let q = parse_quota_text("Weekly limit 6.5% used", "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(93.5));
    }

    #[test]
    fn user_measured_formats() {
        let q = parse_quota_text(
            "周额度：已用 12%，剩余 88%\n重置时间：2027年1月2日 11:54\n额外额度：已用 0%，剩余 40亿词元",
            "auto-page", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(88.0));
        assert!(q.reset_text.unwrap().contains("2027"));
        assert!(q.extra_text.unwrap().contains("40亿"));

        let q = parse_quota_text(
            "已用 1% · 当前没有订阅；本周免费额度已用 1%，剩余 99%，2027年1月2日下午1:15（CST）重置。额外使用额度已用 0%，剩余 10 亿个词元。",
            "auto-page", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(99.0));

        let q = parse_quota_text("已用 0% · · 重置：2027年1月2日 12:21 PM CST", "auto-page", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(100.0));
        assert!(!is_low(&q, 20.0));

        let q = parse_quota_text(
            "Usage: 12% of free weekly limit. Weekly limit resets Jan 2 at 11:54 AM CST",
            "auto-page", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(88.0));

        let q = parse_quota_text("Usage\nWeekly limit\n12% used", "auto-page", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(88.0));
    }

    #[test]
    fn no_raw_chat_text_stored() {
        let molo = "助手消息：Pengu 说要做一个三个账号的额度页、每小时自动更新，想让我回传这个账号的周额度已用/剩余百分比、重置时间、额外额度和查询时间。";
        assert!(parse_quota_text(molo, "auto-page", 1).is_none());
        assert_eq!(normalize_reset_text(molo), None);
        assert_eq!(normalize_extra_text(molo), None);
        let sunny = "助手消息：好，我会把额度回传给 Pengu：本周免费额度已用 0%、剩余 100%，1月2日下午1:15（CST）重置；额外使用额度已用 0%，剩余 10 亿个词元。";
        let q = parse_quota_text(sunny, "auto-page", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(100.0));
        assert_eq!(q.reset_text.as_deref(), Some("重置：1970年1月2日 下午1:15"));
        assert_eq!(q.extra_text.as_deref(), Some("额外额度剩余 10亿词元"));
        let mut legacy = QuotaRecord {
            remaining_percent: Some(100.0),
            reset_text: Some(molo.to_string()),
            extra_text: Some(sunny.to_string()),
            source: "auto-page".into(),
            updated_at: 1,
        };
        sanitize_record(&mut legacy);
        assert_eq!(legacy.reset_text, None);
        assert_eq!(legacy.extra_text.as_deref(), Some("额外额度剩余 10亿词元"));
    }

    #[test]
    fn concise_pengu_format() {
        let at = 1_798_272_000_000u128; // 2026-12-26 18:00 CST
        let q = parse_quota_text("Pengu剩33%，1月1日18:22重置，额外40亿。", "auto-page", at).unwrap();
        assert_eq!(q.remaining_percent, Some(33.0));
        assert_eq!(q.reset_text.as_deref(), Some("重置：2027年1月1日 18:22"));
        assert_eq!(q.extra_text.as_deref(), Some("额外额度剩余 40亿词元"));
        for (text, remaining) in [
            ("剩余33%，1月1日18:22重置", 33.0),
            ("还剩33%，额外40亿", 33.0),
            ("剩 33%，1月1日下午6:22重置，额外额度40亿", 33.0),
            ("已用67%，1月1日18:22重置，额外40亿", 33.0),
            ("剩33%，额外额度40亿", 33.0),
            // v0.12: space-separated extra clause (no comma).
            ("剩33% 额外40亿", 33.0),
            ("剩33%额外40亿", 33.0),
            ("额外40亿 周额度剩余33%", 33.0),
            ("周额度已用67% 额外额度已用0%", 33.0),
            ("额外已用0% 剩余33%，1月1日18:22重置", 33.0),
        ] {
            let q = parse_quota_text(text, "auto-page", at)
                .unwrap_or_else(|| panic!("should parse {text}"));
            assert_eq!(q.remaining_percent, Some(remaining), "{text}");
        }
        assert!(parse_quota_text("剩33%", "auto-page", at).is_none());
        assert!(parse_quota_text("还剩33%", "auto-page", at).is_none());
        assert!(parse_quota_text("已用67%", "auto-page", at).is_none());
        let text = "Pengu剩33%，1月1日18:22重置，额外40亿。\n周额度：已用 70%，剩余 30%";
        assert_eq!(parse_quota_text(text, "auto-page", at).unwrap().remaining_percent, Some(30.0));
    }

    #[test]
    fn v012_group_coherence() {
        let at = 1_798_272_000_000u128;
        // Percent/reset/extra all from the NEW group, not mixed.
        let text = "周额度：已用 12%，剩余 88%\n重置时间：2027年1月2日 11:54\n额外额度：剩余 40亿词元\n\
                    周额度：已用 70%，剩余 30%\n重置时间：2027年1月9日 11:54\n额外额度：剩余 10亿词元";
        let q = parse_quota_text(text, "auto-page", at).unwrap();
        assert_eq!(q.remaining_percent, Some(30.0));
        assert!(q.reset_text.as_deref().unwrap().contains("1月9日"), "{:?}", q.reset_text);
        assert_eq!(q.extra_text.as_deref(), Some("额外额度剩余 10亿词元"));
        // New group without reset/extra does not inherit the old ones.
        let text = "周额度：已用 12%，剩余 88%，2027年1月2日重置，额外40亿\n周额度：已用 70%，剩余 30%";
        let q = parse_quota_text(text, "auto-page", at).unwrap();
        assert_eq!(q.remaining_percent, Some(30.0));
        assert_eq!(q.reset_text, None);
        assert_eq!(q.extra_text, None);
        // Newer complete GENERIC group beats older weekly group.
        let text = "Weekly limit 6% used\n已用 20%，剩余 80%，1月9日重置";
        let q = parse_quota_text(text, "auto-page", at).unwrap();
        assert_eq!(q.remaining_percent, Some(80.0));
        assert!(q.reset_text.as_deref().unwrap().contains("1月9日"));
        // Bare incomplete generic mention does not displace weekly.
        let text = "Weekly limit 6% used\n已用 20%";
        assert_eq!(parse_quota_text(text, "auto-page", at).unwrap().remaining_percent, Some(94.0));
        // Reset before the percent attaches forward to its group.
        let text = "重置时间：2027年1月2日 11:54\n周额度：已用 12%，剩余 88%";
        let q = parse_quota_text(text, "auto-page", at).unwrap();
        assert!(q.reset_text.as_deref().unwrap().contains("2027"));
    }

    #[test]
    fn v012_heading_blank_lines_and_extra_pending() {
        // Heading tolerates blank lines.
        let q = parse_quota_text("Weekly limit\n\n\n6% used", "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(94.0));
        let q = parse_quota_text("周额度\n\n已用 12%", "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(88.0));
        // Extra heading must not swallow the following weekly line.
        let text = "Extra usage\nWeekly limit 6% used";
        assert_eq!(parse_quota_text(text, "auto", 1).unwrap().remaining_percent, Some(94.0));
        let text = "额外额度\n周额度已用 12%，剩余 88%";
        assert_eq!(parse_quota_text(text, "auto", 1).unwrap().remaining_percent, Some(88.0));
        // Extra heading still claims its own bare percent line.
        let text = "Weekly limit\n6% used\nExtra usage\n\n100% used";
        let q = parse_quota_text(text, "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(94.0));
        assert_eq!(q.extra_text.as_deref(), Some("额外额度已用 100%"));
    }

    #[test]
    fn v012_extra_direction_decimal_and_clause_local() {
        // Decimal amount.
        assert_eq!(normalize_extra_text("额外额度剩余 1.5亿词元").as_deref(),
            Some("额外额度剩余 1.5亿词元"));
        assert_eq!(normalize_extra_text("额外额度剩余 1.50亿词元").as_deref(),
            Some("额外额度剩余 1.5亿词元"));
        // Used vs remaining amount.
        assert_eq!(normalize_extra_text("额外额度已用 10亿词元").as_deref(),
            Some("额外额度已用 10亿词元"));
        assert_eq!(normalize_extra_text("额外额度：已用 0%，剩余 40亿词元").as_deref(),
            Some("额外额度剩余 40亿词元"));
        // Percent direction, clause-local (weekly percent not taken).
        assert_eq!(normalize_extra_text("周额度剩余 88%，额外额度已用 0%").as_deref(),
            Some("额外额度已用 0%"));
        assert_eq!(normalize_extra_text("额外额度剩余 100%").as_deref(),
            Some("额外额度剩余 100%"));
        assert_eq!(normalize_extra_text("Extra usage: 25% remaining").as_deref(),
            Some("额外额度剩余 25%"));
        assert_eq!(normalize_extra_text("Extra usage\n0% remaining").as_deref(),
            Some("额外额度剩余 0%"));
        // Word boundary: "extraordinary" is not the extra pool.
        assert_eq!(normalize_extra_text("extraordinary 50% used"), None);
        let q = parse_quota_text(
            "周额度：已用 12%，剩余 88%，额外额度剩余 1.5亿词元", "auto", 1).unwrap();
        assert_eq!(q.extra_text.as_deref(), Some("额外额度剩余 1.5亿词元"));
    }

    #[test]
    fn v012_reset_validation_and_keyword_proximity() {
        // Invalid month/day/time never emitted.
        assert_eq!(normalize_reset_text("重置时间：13月2日 11:54"), None);
        assert_eq!(normalize_reset_text("重置时间：1月40日"), None);
        assert_eq!(normalize_reset_text("重置时间：2月30日"), None);
        assert_eq!(normalize_reset_text("重置时间：2027-13-02"), None);
        let r = normalize_reset_text("重置时间：1月2日 25:99").unwrap();
        assert!(!r.contains("25:99"), "{r}");
        let r = normalize_reset_text("重置时间：1月2日下午13:00").unwrap();
        assert!(!r.contains("13:00"), "{r}");
        // Month word boundaries.
        assert_eq!(normalize_reset_text("the janitor resets the room 5 times"), None);
        assert_eq!(normalize_reset_text("market reset 2 times"), None);
        assert_eq!(normalize_reset_text("maybe reset 5 things"), None);
        assert!(normalize_reset_text("Weekly limit resets January 2 at 11:54 AM")
            .unwrap().contains("Jan 2"));
        assert!(normalize_reset_text("resets 2 Jan at 11:54").unwrap().contains("Jan 2"));
        assert!(normalize_reset_text("resets Jan. 2nd").unwrap().contains("Jan 2"));
        // Date must be near a reset keyword in free text.
        assert_eq!(normalize_reset_text("会议定于1月2日举行，周额度剩余88%"), None);
        assert_eq!(normalize_reset_text("1月2日是假期，重置另行通知"), None);
        assert!(normalize_reset_text("1月2日11:54重置").is_some());
        assert!(normalize_reset_text("重置：2027年1月2日 11:54").is_some());
        assert!(normalize_reset_text("Weekly limit resets on Jan 2").is_some());
        // A stray date in a quota statement is not its reset.
        let q = parse_quota_text(
            "会议1月2日，周额度：已用 12%，剩余 88%", "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(88.0));
        assert_eq!(q.reset_text, None);
    }

    #[test]
    fn v012_json_real_parsing() {
        for (json, expected) in [
            ("{\"usedPercent\":12,\"resetsAt\":\"2027-01-02T11:54:00+08:00\"}", 88.0),
            ("{\"used_percent\":12}", 88.0),
            ("{\"percent_used\":12}", 88.0),
            ("{\"remainingPercent\":88}", 88.0),
            ("{\"remaining_percent\":88}", 88.0),
            ("{\"usedFraction\":0.12}", 88.0),
            ("{\"weekly\":{\"usage_percent\":12},\"extra\":{\"usedPercent\":100}}", 88.0),
            // extra object BEFORE weekly must not poison it.
            ("{\"extra\":{\"usedPercent\":100},\"weekly\":{\"usedPercent\":6}}", 94.0),
            // Scientific notation is a real number.
            ("{\"usedPercent\":1.2e1}", 88.0),
            ("{\"usedFraction\":1.2e-1}", 88.0),
            ("{\"weeklyUsedPercent\":12}", 88.0),
        ] {
            let q = parse_quota_text(json, "auto", 1)
                .unwrap_or_else(|| panic!("should parse {json}"));
            assert_eq!(q.remaining_percent, Some(expected), "{json}");
        }
        let q = parse_quota_text(
            "{\"usedPercent\":12,\"resetsAt\":\"2027-01-02T11:54:00+08:00\"}", "auto", 1).unwrap();
        assert!(q.reset_text.unwrap().contains("2027-01-02"));
        // null never steals the next number.
        assert!(parse_quota_text("{\"usedPercent\":null,\"other\":50}", "auto", 1).is_none());
        assert!(parse_quota_text("{\"usedPercent\":null,\"remainingPercent\":88}", "auto", 1)
            .unwrap().remaining_percent == Some(88.0));
        // Key-name substrings are not fields.
        assert!(parse_quota_text("{\"unusedPercent\":5}", "auto", 1).is_none());
        assert!(parse_quota_text("{\"usedPercentExtra\":5}", "auto", 1).is_none());
        assert!(parse_quota_text("{\"batteryPercent\":80}", "auto", 1).is_none());
        assert!(parse_quota_text("{\"progress\":50}", "auto", 1).is_none());
        assert!(parse_quota_text("{\"usedPercent\":true}", "auto", 1).is_none());
        // Epoch reset timestamps.
        let q = parse_quota_text("{\"usedPercent\":12,\"resetsAt\":1798769640}", "auto", 1).unwrap();
        assert!(q.reset_text.unwrap().starts_with("重置：202"), "epoch reset");
        // Extra-pool JSON percent becomes extra_text, not weekly.
        let q = parse_quota_text(
            "{\"usedPercent\":12,\"extra\":{\"usedPercent\":30}}", "auto", 1).unwrap();
        assert_eq!(q.extra_text.as_deref(), Some("额外额度已用 30%"));
    }

    #[test]
    fn v012_lone_weekly_direction() {
        // Usage-at phrasing means USED.
        let q = parse_quota_text("Weekly usage is currently at 6%", "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(94.0));
        let q = parse_quota_text("Weekly usage currently at 6%.", "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(94.0));
        // Delta percents are rejected, never a level.
        assert!(parse_quota_text("Weekly usage increased by 20%", "auto", 1).is_none());
        assert!(parse_quota_text("Weekly limit usage rose by 5%", "auto", 1).is_none());
        assert!(parse_quota_text("周额度已用增加了20%，1月2日重置", "auto", 1).is_none());
        // Plain lone weekly still reads as remaining.
        let q = parse_quota_text("Weekly limit 46%", "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(46.0));
        // "unused" is not "used".
        let q = parse_quota_text("Weekly quota unused 46%, resets Jan 2", "auto", 1).unwrap();
        assert_eq!(q.remaining_percent, Some(46.0));
    }

    #[test]
    fn v012_auto_reading_guard_and_suspect() {
        let mut prev = rec(Some(94.0), None);
        prev.updated_at = 1_000_000;
        assert_eq!(
            decide_auto_reading(Some(&prev), None, 0.0, None, 1_000_000 + 5 * 60 * 1000),
            AutoDecision::HoldForConfirmation
        );
        let suspect = Suspect { remaining_percent: 0.0, reset_text: None, held_at_ms: 1_000_000 };
        assert_eq!(
            decide_auto_reading(Some(&prev), Some(&suspect), 0.5, None, 1_000_000 + 6 * 60 * 1000),
            AutoDecision::Accept
        );
        // Suspect TTL: 2h later it no longer confirms (the trusted
        // reading here is still recent, so the drop itself is held).
        let mut prev_recent = prev.clone();
        prev_recent.updated_at = 1_000_000 + SUSPECT_TTL_MS;
        assert_eq!(
            decide_auto_reading(Some(&prev_recent), Some(&suspect), 0.5, None,
                1_000_000 + SUSPECT_TTL_MS + 60_000),
            AutoDecision::HoldForConfirmation
        );
        // Reset mismatch does not confirm.
        let suspect_r = Suspect {
            remaining_percent: 0.0,
            reset_text: Some("重置：2027年1月2日 11:54".into()),
            held_at_ms: 1_000_000,
        };
        assert_eq!(
            decide_auto_reading(Some(&prev), Some(&suspect_r), 0.5,
                Some("重置：2027年1月9日 11:54"), 1_000_000 + 60_000),
            AutoDecision::HoldForConfirmation
        );
        // Same reset in another format confirms (normalized compare).
        assert_eq!(
            decide_auto_reading(Some(&prev), Some(&suspect_r), 0.5,
                Some("重置：2027-01-02 11:54"), 1_000_000 + 60_000),
            AutoDecision::Accept
        );
        assert_eq!(
            decide_auto_reading(Some(&prev), None, 90.0, None, 1_000_000 + 5 * 60 * 1000),
            AutoDecision::Accept
        );
        assert_eq!(
            decide_auto_reading(Some(&prev), None, 0.0, None, 1_000_000 + 60 * 60 * 1000),
            AutoDecision::Accept
        );
        assert_eq!(decide_auto_reading(None, None, 0.0, None, 1), AutoDecision::Accept);
        assert_eq!(
            decide_auto_reading(Some(&prev), None, f64::NAN, None, 1_000_000),
            AutoDecision::HoldForConfirmation
        );
        // Rise without a new reset is held; format-only reset
        // difference is NOT a new reset.
        let mut manual = rec(Some(99.0), Some("重置：2027年1月2日 下午1:15"));
        manual.source = "manual".into();
        manual.updated_at = 1_000_000;
        assert_eq!(
            decide_auto_reading(Some(&manual), None, 100.0,
                Some("重置：2027-01-02 13:15"), 1_000_000 + 60_000),
            AutoDecision::HoldForConfirmation);
        assert_eq!(
            decide_auto_reading(Some(&manual), None, 100.0,
                Some("重置：2027年1月9日 下午1:15"), 1_000_000 + 60_000),
            AutoDecision::Accept);
        assert_eq!(
            decide_auto_reading(Some(&manual), None, 98.0,
                Some("重置：2027年1月2日 下午1:15"), 1_000_000 + 60_000),
            AutoDecision::Accept);
        assert!(!is_low(&rec(Some(f64::NAN), None), 20.0));
    }

    #[test]
    fn latest_group_wins() {
        let text = "周额度：已用 0%，剩余 100%\n周额度：已用 12%，剩余 88%";
        assert_eq!(parse_quota_text(text, "auto-page", 1).unwrap().remaining_percent, Some(88.0));
        assert!(parse_quota_text("已用 0%", "auto-page", 1).is_none());
    }
}
