use rusqlite::{params, Connection};
use serde::Serialize;

use super::queries::unix_now;

const CHAIN_GAP_MAX_SECS: i64 = 25 * 60;
const MIN_WEEK_OFFSET: i32 = -520;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TimeBucket {
    pub focus_secs: u32,
    pub rounds: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TimeBuckets {
    pub morning: TimeBucket,    // 05:00 - 11:59
    pub afternoon: TimeBucket,  // 12:00 - 17:59
    pub evening: TimeBucket,    // 18:00 - 23:59
    pub late_night: TimeBucket, // 00:00 - 04:59
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PeakWindow {
    pub start_hour: u8,
    pub end_hour: u8,
    pub focus_secs: u32,
    pub rounds: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DailyReview {
    pub date: String,
    pub is_today: bool,
    pub completed_rounds: u32,
    pub started_rounds: u32,
    pub interrupted_rounds: u32,
    pub focus_secs: u32,
    pub completion_rate: Option<f32>,
    pub income_minor: i64,
    pub expense_minor: i64,
    pub first_start_time: Option<String>,
    pub last_end_time: Option<String>,
    pub longest_chain_rounds: u32,
    pub peak_window: Option<PeakWindow>,
    pub time_buckets: TimeBuckets,
    pub prev_day_focus_secs: u32,
    pub prev_day_rounds: u32,
    pub baseline_7d_avg_focus_secs: u32,
    pub by_hour_secs: Vec<u32>,
    pub by_hour_rounds: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct WeeklyReviewDay {
    pub date: String,
    pub rounds: u32,
    pub focus_secs: u32,
    pub income_minor: i64,
    pub completion_rate: Option<f32>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct WeeklyReview {
    pub week_label: String,
    pub start_date: String,
    pub end_date: String,
    pub is_current_week: bool,
    pub completed_rounds: u32,
    pub started_rounds: u32,
    pub interrupted_rounds: u32,
    pub focus_secs: u32,
    pub active_days: u32,
    pub avg_active_day_focus_secs: u32,
    pub completion_rate: Option<f32>,
    pub income_minor: i64,
    pub expense_minor: i64,
    pub net_minor: i64,
    pub prev_week_focus_secs: u32,
    pub prev_week_rounds: u32,
    pub prev_week_income_minor: i64,
    pub days: Vec<WeeklyReviewDay>,
    pub best_day: Option<WeeklyReviewDay>,
    pub peak_window: Option<PeakWindow>,
    pub time_buckets: TimeBuckets,
}

fn db_err(error: rusqlite::Error) -> String {
    format!("review_database: {error}")
}

fn local_date_for(conn: &Connection, ts: i64) -> Result<String, String> {
    conn.query_row("SELECT date(?1, 'unixepoch', 'localtime')", [ts], |r| r.get(0))
        .map_err(db_err)
}

fn validate_date(conn: &Connection, date: &str, today: &str) -> Result<String, String> {
    if date.len() != 10 {
        return Err("review_invalid_date".into());
    }
    let normalized: Option<String> = conn
        .query_row("SELECT date(?1)", [date], |r| r.get(0))
        .map_err(db_err)?;
    let Some(normalized) = normalized else {
        return Err("review_invalid_date".into());
    };
    if normalized != date || normalized.as_str() > today {
        return Err("review_invalid_date".into());
    }
    Ok(normalized)
}

fn compute_peak_window(by_hour_secs: &[u32; 24], by_hour_rounds: &[u32; 24]) -> Option<PeakWindow> {
    let mut best: Option<PeakWindow> = None;
    for start in 0..=22usize {
        let secs = by_hour_secs[start].saturating_add(by_hour_secs[start + 1]);
        let rounds = by_hour_rounds[start].saturating_add(by_hour_rounds[start + 1]);
        if secs == 0 {
            continue;
        }
        let better = match &best {
            None => true,
            Some(curr) => secs > curr.focus_secs || (secs == curr.focus_secs && rounds > curr.rounds),
        };
        if better {
            best = Some(PeakWindow {
                start_hour: start as u8,
                end_hour: (start + 2) as u8,
                focus_secs: secs,
                rounds,
            });
        }
    }
    best
}

fn compute_time_buckets(by_hour_secs: &[u32; 24], by_hour_rounds: &[u32; 24]) -> TimeBuckets {
    let sum = |range: std::ops::Range<usize>| TimeBucket {
        focus_secs: range.clone().map(|h| by_hour_secs[h]).sum(),
        rounds: range.map(|h| by_hour_rounds[h]).sum(),
    };
    TimeBuckets {
        morning: sum(5..12),
        afternoon: sum(12..18),
        evening: sum(18..24),
        late_night: sum(0..5),
    }
}

fn compute_longest_chain(intervals: &[(i64, i64)]) -> u32 {
    if intervals.is_empty() {
        return 0;
    }
    let mut best = 1u32;
    let mut current = 1u32;
    for pair in intervals.windows(2) {
        let prev_end = pair[0].1;
        let next_start = pair[1].0;
        let gap = next_start - prev_end;
        if gap <= CHAIN_GAP_MAX_SECS {
            current += 1;
            if current > best {
                best = current;
            }
        } else {
            current = 1;
        }
    }
    best
}

fn compute_completion_rate(completed: u32, interrupted: u32) -> Option<f32> {
    let finalized = completed + interrupted;
    if finalized == 0 {
        None
    } else {
        Some(completed as f32 / finalized as f32)
    }
}

/// Convert a Gregorian calendar date (YYYY-MM-DD) to an ISO-8601 week string (`YYYY-Www`).
fn iso_week_label(date: &str) -> String {
    let mut parts = date.splitn(3, '-');
    let Some(y) = parts.next().and_then(|s| s.parse::<i32>().ok()) else {
        return date.to_string();
    };
    let Some(m) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return date.to_string();
    };
    let Some(d) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return date.to_string();
    };

    let jdn = gregorian_to_jdn(y, m, d);
    // ISO weekday: Monday = 1 .. Sunday = 7. JDN 0 was a Monday.
    let weekday = jdn.rem_euclid(7) + 1;
    // Thursday of the same ISO week determines the ISO week-numbering year.
    let thu_jdn = jdn + (4 - weekday);
    let (iso_year, _, _) = jdn_to_gregorian(thu_jdn);
    let jan4_jdn = gregorian_to_jdn(iso_year, 1, 4);
    let jan4_weekday = jan4_jdn.rem_euclid(7) + 1;
    let week1_mon = jan4_jdn - (jan4_weekday - 1);
    let week = (thu_jdn - week1_mon) / 7 + 1;
    format!("{iso_year:04}-W{week:02}")
}

fn gregorian_to_jdn(y: i32, m: u32, d: u32) -> i32 {
    let a = (14 - m as i32) / 12;
    let yr = y + 4800 - a;
    let mo = m as i32 + 12 * a - 3;
    d as i32 + (153 * mo + 2) / 5 + 365 * yr + yr / 4 - yr / 100 + yr / 400 - 32045
}

fn jdn_to_gregorian(jdn: i32) -> (i32, u32, u32) {
    let a = jdn + 32044;
    let b = (4 * a + 3) / 146097;
    let c = a - (146097 * b) / 4;
    let d = (4 * c + 3) / 1461;
    let e = c - (1461 * d) / 4;
    let m = (5 * e + 2) / 153;
    let day = e - (153 * m + 2) / 5 + 1;
    let month = m + 3 - 12 * (m / 10);
    let year = 100 * b + d - 4800 + m / 10;
    (year, month as u32, day as u32)
}

fn wallet_totals_in_range(conn: &Connection, start_date: &str, end_date: &str) -> Result<(i64, i64), String> {
    conn.query_row(
        "SELECT
            COALESCE(SUM(CASE WHEN kind = 'income' THEN amount_minor ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN kind = 'expense' THEN -amount_minor ELSE 0 END), 0)
         FROM reward_ledger
         WHERE date(created_at, 'unixepoch', 'localtime') BETWEEN ?1 AND ?2",
        params![start_date, end_date],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .map_err(db_err)
}

fn focus_totals_in_range(conn: &Connection, start_date: &str, end_date: &str) -> Result<(u32, u32), String> {
    conn.query_row(
        "SELECT
            COUNT(*),
            COALESCE(SUM(duration_secs), 0)
         FROM sessions
         WHERE round_type = 'work'
           AND completed = 1
           AND date(started_at, 'unixepoch', 'localtime') BETWEEN ?1 AND ?2",
        params![start_date, end_date],
        |r| Ok((r.get::<_, i64>(0)? as u32, r.get::<_, i64>(1)? as u32)),
    )
    .map_err(db_err)
}

pub fn get_daily_review(conn: &Connection, date: Option<&str>) -> Result<DailyReview, String> {
    get_daily_review_at(conn, date, unix_now())
}

fn get_daily_review_at(conn: &Connection, date: Option<&str>, now: i64) -> Result<DailyReview, String> {
    let today = local_date_for(conn, now)?;
    let target = match date {
        Some(d) => validate_date(conn, d, &today)?,
        None => today.clone(),
    };
    let is_today = target == today;

    let mut stmt = conn
        .prepare(
            "SELECT
                started_at,
                ended_at,
                duration_secs,
                completed,
                CAST(strftime('%H', datetime(started_at, 'unixepoch', 'localtime')) AS INTEGER),
                strftime('%H:%M', datetime(started_at, 'unixepoch', 'localtime')),
                strftime('%H:%M', datetime(COALESCE(ended_at, started_at + duration_secs), 'unixepoch', 'localtime'))
             FROM sessions
             WHERE round_type = 'work'
               AND date(started_at, 'unixepoch', 'localtime') = ?1
             ORDER BY started_at ASC, id ASC",
        )
        .map_err(db_err)?;

    let rows = stmt
        .query_map([&target], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, u32>(2)?,
                r.get::<_, i64>(3)? != 0,
                r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
            ))
        })
        .map_err(db_err)?;

    let mut started_rounds = 0u32;
    let mut completed_rounds = 0u32;
    let mut interrupted_rounds = 0u32;
    let mut focus_secs = 0u32;
    let mut by_hour_secs = [0u32; 24];
    let mut by_hour_rounds = [0u32; 24];
    let mut first_start_time: Option<String> = None;
    let mut last_end_time: Option<String> = None;
    let mut completed_intervals: Vec<(i64, i64)> = Vec::new();

    for row in rows {
        let (started_at, ended_at, duration_secs, completed, hour, start_hm, end_hm) =
            row.map_err(db_err)?;
        started_rounds += 1;
        if completed {
            completed_rounds += 1;
            focus_secs = focus_secs.saturating_add(duration_secs);
            if (0..24).contains(&hour) {
                let idx = hour as usize;
                by_hour_secs[idx] = by_hour_secs[idx].saturating_add(duration_secs);
                by_hour_rounds[idx] = by_hour_rounds[idx].saturating_add(1);
            }
            if first_start_time.is_none() {
                first_start_time = Some(start_hm);
            }
            last_end_time = Some(end_hm);
            let effective_end = ended_at.unwrap_or(started_at + i64::from(duration_secs));
            completed_intervals.push((started_at, effective_end));
        } else if ended_at.is_some() {
            interrupted_rounds += 1;
        }
    }

    let (income_minor, expense_minor) = wallet_totals_in_range(conn, &target, &target)?;

    let prev_date: String = conn
        .query_row("SELECT date(?1, '-1 day')", [&target], |r| r.get(0))
        .map_err(db_err)?;
    let (prev_day_rounds, prev_day_focus_secs) = focus_totals_in_range(conn, &prev_date, &prev_date)?;

    let baseline_start: String = conn
        .query_row("SELECT date(?1, '-7 days')", [&target], |r| r.get(0))
        .map_err(db_err)?;
    let (_, baseline_total_secs) = focus_totals_in_range(conn, &baseline_start, &prev_date)?;
    let baseline_7d_avg_focus_secs = (u64::from(baseline_total_secs) + 3) / 7;

    let longest_chain_rounds = compute_longest_chain(&completed_intervals);
    let peak_window = compute_peak_window(&by_hour_secs, &by_hour_rounds);
    let time_buckets = compute_time_buckets(&by_hour_secs, &by_hour_rounds);

    Ok(DailyReview {
        date: target,
        is_today,
        completed_rounds,
        started_rounds,
        interrupted_rounds,
        focus_secs,
        completion_rate: compute_completion_rate(completed_rounds, interrupted_rounds),
        income_minor,
        expense_minor,
        first_start_time,
        last_end_time,
        longest_chain_rounds,
        peak_window,
        time_buckets,
        prev_day_focus_secs,
        prev_day_rounds,
        baseline_7d_avg_focus_secs: baseline_7d_avg_focus_secs as u32,
        by_hour_secs: by_hour_secs.to_vec(),
        by_hour_rounds: by_hour_rounds.to_vec(),
    })
}

pub fn get_weekly_review(conn: &Connection, week_offset: i32) -> Result<WeeklyReview, String> {
    get_weekly_review_at(conn, week_offset, unix_now())
}

fn get_weekly_review_at(conn: &Connection, week_offset: i32, now: i64) -> Result<WeeklyReview, String> {
    if !(MIN_WEEK_OFFSET..=0).contains(&week_offset) {
        return Err("review_invalid_week_offset".into());
    }
    let today = local_date_for(conn, now)?;
    let days_since_monday: i64 = conn
        .query_row(
            "SELECT (CAST(strftime('%w', ?1) AS INTEGER) + 6) % 7",
            [&today],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    let start_shift = -days_since_monday + i64::from(week_offset) * 7;
    let start_date: String = conn
        .query_row(
            "SELECT date(?1, printf('%+d days', ?2))",
            params![today, start_shift],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    let end_date: String = conn
        .query_row("SELECT date(?1, '+6 days')", [&start_date], |r| r.get(0))
        .map_err(db_err)?;
    let prev_start: String = conn
        .query_row("SELECT date(?1, '-7 days')", [&start_date], |r| r.get(0))
        .map_err(db_err)?;
    let prev_end: String = conn
        .query_row("SELECT date(?1, '-1 day')", [&start_date], |r| r.get(0))
        .map_err(db_err)?;

    let mut day_dates: Vec<String> = Vec::with_capacity(7);
    for i in 0..7 {
        let d: String = conn
            .query_row(
                "SELECT date(?1, printf('+%d days', ?2))",
                params![start_date, i],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        day_dates.push(d);
    }

    let mut day_completed = [0u32; 7];
    let mut day_interrupted = [0u32; 7];
    let mut day_focus_secs = [0u32; 7];
    let mut day_income = [0i64; 7];
    let mut by_hour_secs = [0u32; 24];
    let mut by_hour_rounds = [0u32; 24];
    let mut started_rounds = 0u32;

    {
        let mut stmt = conn
            .prepare(
                "SELECT
                    date(started_at, 'unixepoch', 'localtime'),
                    ended_at,
                    duration_secs,
                    completed,
                    CAST(strftime('%H', datetime(started_at, 'unixepoch', 'localtime')) AS INTEGER)
                 FROM sessions
                 WHERE round_type = 'work'
                   AND date(started_at, 'unixepoch', 'localtime') BETWEEN ?1 AND ?2",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![start_date, end_date], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, u32>(2)?,
                    r.get::<_, i64>(3)? != 0,
                    r.get::<_, i64>(4)?,
                ))
            })
            .map_err(db_err)?;
        for row in rows {
            let (day, ended_at, duration_secs, completed, hour) = row.map_err(db_err)?;
            let Some(idx) = day_dates.iter().position(|d| d == &day) else {
                continue;
            };
            started_rounds += 1;
            if completed {
                day_completed[idx] += 1;
                day_focus_secs[idx] = day_focus_secs[idx].saturating_add(duration_secs);
                if (0..24).contains(&hour) {
                    let h = hour as usize;
                    by_hour_secs[h] = by_hour_secs[h].saturating_add(duration_secs);
                    by_hour_rounds[h] = by_hour_rounds[h].saturating_add(1);
                }
            } else if ended_at.is_some() {
                day_interrupted[idx] += 1;
            }
        }
    }

    {
        let mut stmt = conn
            .prepare(
                "SELECT
                    date(created_at, 'unixepoch', 'localtime') AS day,
                    COALESCE(SUM(amount_minor), 0)
                 FROM reward_ledger
                 WHERE kind = 'income'
                   AND date(created_at, 'unixepoch', 'localtime') BETWEEN ?1 AND ?2
                 GROUP BY day",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![start_date, end_date], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(db_err)?;
        for row in rows {
            let (day, amount) = row.map_err(db_err)?;
            if let Some(idx) = day_dates.iter().position(|d| d == &day) {
                day_income[idx] = amount;
            }
        }
    }

    let mut days = Vec::with_capacity(7);
    let mut completed_rounds = 0u32;
    let mut interrupted_rounds = 0u32;
    let mut focus_secs = 0u32;
    let mut active_days = 0u32;
    let mut best_day: Option<WeeklyReviewDay> = None;

    for i in 0..7 {
        let d = WeeklyReviewDay {
            date: day_dates[i].clone(),
            rounds: day_completed[i],
            focus_secs: day_focus_secs[i],
            income_minor: day_income[i],
            completion_rate: compute_completion_rate(day_completed[i], day_interrupted[i]),
        };
        completed_rounds += d.rounds;
        interrupted_rounds += day_interrupted[i];
        focus_secs = focus_secs.saturating_add(d.focus_secs);
        if d.rounds > 0 {
            active_days += 1;
            let better = match &best_day {
                None => true,
                Some(curr) => {
                    d.focus_secs > curr.focus_secs
                        || (d.focus_secs == curr.focus_secs && d.rounds > curr.rounds)
                }
            };
            if better {
                best_day = Some(d.clone());
            }
        }
        days.push(d);
    }

    let avg_active_day_focus_secs = if active_days > 0 {
        ((u64::from(focus_secs) + u64::from(active_days) / 2) / u64::from(active_days)) as u32
    } else {
        0
    };

    let (income_minor, expense_minor) = wallet_totals_in_range(conn, &start_date, &end_date)?;
    let (prev_week_rounds, prev_week_focus_secs) = focus_totals_in_range(conn, &prev_start, &prev_end)?;
    let (prev_week_income_minor, _) = wallet_totals_in_range(conn, &prev_start, &prev_end)?;

    Ok(WeeklyReview {
        week_label: iso_week_label(&start_date),
        start_date,
        end_date,
        is_current_week: week_offset == 0,
        completed_rounds,
        started_rounds,
        interrupted_rounds,
        focus_secs,
        active_days,
        avg_active_day_focus_secs,
        completion_rate: compute_completion_rate(completed_rounds, interrupted_rounds),
        income_minor,
        expense_minor,
        net_minor: income_minor - expense_minor,
        prev_week_focus_secs,
        prev_week_rounds,
        prev_week_income_minor,
        days,
        best_day,
        peak_window: compute_peak_window(&by_hour_secs, &by_hour_rounds),
        time_buckets: compute_time_buckets(&by_hour_secs, &by_hour_rounds),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::migrations;

    fn setup() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        migrations::run(&conn).unwrap();
        conn
    }

    fn local_ts(conn: &Connection, dt: &str) -> i64 {
        conn.query_row("SELECT unixepoch(?1, 'utc')", [dt], |r| r.get(0))
            .unwrap()
    }

    fn insert_work(
        conn: &Connection,
        started_at: i64,
        ended_at: Option<i64>,
        duration_secs: u32,
        completed: bool,
    ) {
        conn.execute(
            "INSERT INTO sessions (started_at, ended_at, round_type, duration_secs, completed)
             VALUES (?1, ?2, 'work', ?3, ?4)",
            params![started_at, ended_at, duration_secs, completed],
        )
        .unwrap();
    }

    fn insert_ledger(conn: &Connection, kind: &str, amount_minor: i64, created_at: i64) {
        conn.execute(
            "INSERT INTO reward_ledger (kind, amount_minor, created_at, note)
             VALUES (?1, ?2, ?3, 'test')",
            params![kind, amount_minor, created_at],
        )
        .unwrap();
    }

    #[test]
    fn iso_week_label_handles_normal_and_boundary_dates() {
        assert_eq!(iso_week_label("2026-12-14"), "2026-W51");
        assert_eq!(iso_week_label("2026-12-20"), "2026-W51");
        assert_eq!(iso_week_label("2026-01-01"), "2026-W01");
        assert_eq!(iso_week_label("2025-12-29"), "2026-W01");
    }

    #[test]
    fn daily_review_computes_metrics_chains_peak_and_baselines() {
        let conn = setup();
        // Fixed reference: 2026-12-17 20:00:00 local time.
        let now = local_ts(&conn, "2026-12-17 20:00:00");

        // Today: 2 consecutive morning sessions + 1 afternoon session + 1 interrupted + 1 active.
        let s1 = local_ts(&conn, "2026-12-17 09:00:00");
        insert_work(&conn, s1, Some(s1 + 1500), 1500, true);
        let s2 = local_ts(&conn, "2026-12-17 09:30:00");
        insert_work(&conn, s2, Some(s2 + 1500), 1500, true);
        let s3 = local_ts(&conn, "2026-12-17 14:15:00");
        insert_work(&conn, s3, Some(s3 + 2700), 2700, true);
        let s4 = local_ts(&conn, "2026-12-17 15:10:00");
        insert_work(&conn, s4, Some(s4 + 600), 1500, false); // interrupted
        let s5 = local_ts(&conn, "2026-12-17 19:55:00");
        insert_work(&conn, s5, None, 1500, false); // in-progress should not count as interrupted

        // Yesterday: 1 session of 1800s.
        let y1 = local_ts(&conn, "2026-12-16 10:00:00");
        insert_work(&conn, y1, Some(y1 + 1800), 1800, true);

        // 3 days ago: 1 session of 2400s.
        let d3 = local_ts(&conn, "2026-12-14 10:00:00");
        insert_work(&conn, d3, Some(d3 + 2400), 2400, true);

        // Today ledger: +1200 fen income, -500 fen expense.
        insert_ledger(&conn, "income", 1200, local_ts(&conn, "2026-12-17 10:00:00"));
        insert_ledger(&conn, "expense", -500, local_ts(&conn, "2026-12-17 18:00:00"));

        let review = get_daily_review_at(&conn, None, now).unwrap();
        assert_eq!(review.date, "2026-12-17");
        assert!(review.is_today);
        assert_eq!(review.completed_rounds, 3);
        assert_eq!(review.started_rounds, 5);
        assert_eq!(review.interrupted_rounds, 1);
        assert_eq!(review.focus_secs, 5700);
        assert_eq!(review.completion_rate, Some(0.75));
        assert_eq!(review.longest_chain_rounds, 2);
        assert_eq!(review.income_minor, 1200);
        assert_eq!(review.expense_minor, 500);
        assert_eq!(review.prev_day_rounds, 1);
        assert_eq!(review.prev_day_focus_secs, 1800);
        // (1800 + 2400) / 7 = 600
        assert_eq!(review.baseline_7d_avg_focus_secs, 600);
        assert_eq!(review.first_start_time.as_deref(), Some("09:00"));
        assert_eq!(review.last_end_time.as_deref(), Some("15:00"));
        assert_eq!(review.time_buckets.morning.focus_secs, 3000);
        assert_eq!(review.time_buckets.afternoon.focus_secs, 2700);
        assert!(review.peak_window.is_some());
    }

    #[test]
    fn daily_review_rejects_future_and_invalid_dates() {
        let conn = setup();
        let now = local_ts(&conn, "2026-12-17 12:00:00");
        assert!(get_daily_review_at(&conn, Some("2026-12-18"), now).is_err());
        assert!(get_daily_review_at(&conn, Some("not-a-date"), now).is_err());
        assert!(get_daily_review_at(&conn, Some("2026-12-16"), now).is_ok());
    }

    #[test]
    fn weekly_review_aligns_monday_to_sunday_and_previous_week() {
        let conn = setup();
        // 2026-12-17 is Thursday -> Mon 2026-12-14 .. Sun 2026-12-20.
        let now = local_ts(&conn, "2026-12-17 20:00:00");

        let mon = local_ts(&conn, "2026-12-14 10:00:00");
        insert_work(&conn, mon, Some(mon + 1500), 1500, true);
        let thu1 = local_ts(&conn, "2026-12-17 14:00:00");
        insert_work(&conn, thu1, Some(thu1 + 2700), 2700, true);
        let thu2 = local_ts(&conn, "2026-12-17 15:00:00");
        insert_work(&conn, thu2, Some(thu2 + 2700), 2700, true);

        // Previous week: 2026-12-09 (Wed)
        let prev = local_ts(&conn, "2026-12-09 11:00:00");
        insert_work(&conn, prev, Some(prev + 3000), 3000, true);
        insert_ledger(&conn, "income", 1000, prev);

        insert_ledger(&conn, "income", 2500, thu1);
        insert_ledger(&conn, "expense", -800, thu2);

        let weekly = get_weekly_review_at(&conn, 0, now).unwrap();
        assert_eq!(weekly.week_label, "2026-W51");
        assert_eq!(weekly.start_date, "2026-12-14");
        assert_eq!(weekly.end_date, "2026-12-20");
        assert!(weekly.is_current_week);
        assert_eq!(weekly.days.len(), 7);
        assert_eq!(weekly.completed_rounds, 3);
        assert_eq!(weekly.focus_secs, 6900);
        assert_eq!(weekly.active_days, 2);
        assert_eq!(weekly.avg_active_day_focus_secs, 3450);
        assert_eq!(weekly.income_minor, 2500);
        assert_eq!(weekly.expense_minor, 800);
        assert_eq!(weekly.net_minor, 1700);
        assert_eq!(weekly.prev_week_rounds, 1);
        assert_eq!(weekly.prev_week_focus_secs, 3000);
        assert_eq!(weekly.prev_week_income_minor, 1000);
        assert_eq!(weekly.best_day.as_ref().map(|d| d.date.as_str()), Some("2026-12-17"));

        let last_week = get_weekly_review_at(&conn, -1, now).unwrap();
        assert_eq!(last_week.week_label, "2026-W50");
        assert_eq!(last_week.completed_rounds, 1);
        assert_eq!(last_week.focus_secs, 3000);
        assert!(get_weekly_review_at(&conn, 1, now).is_err());
    }
}
