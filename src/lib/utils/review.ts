import type { DailyReview, PeakWindow, TimeBuckets, WeeklyReview } from '$lib/types';
import { money } from './money';

export type BucketKey = 'morning' | 'afternoon' | 'evening' | 'late_night';

export interface BucketSummary {
  key: BucketKey;
  focus_secs: number;
  rounds: number;
  share: number;
}

export interface ComparisonDelta {
  direction: 'up' | 'down' | 'flat' | 'new';
  diffSecs: number;
  pct: number | null;
}

export function formatFocusSecs(secs: number, isZh: boolean): string {
  const mins = Math.round(secs / 60);
  if (mins <= 0) return isZh ? '0 分钟' : '0m';
  const h = Math.floor(mins / 60);
  const m = mins % 60;
  if (isZh) {
    if (h === 0) return `${m} 分钟`;
    return m === 0 ? `${h} 小时` : `${h} 小时 ${m} 分钟`;
  }
  if (h === 0) return `${m}m`;
  return m === 0 ? `${h}h` : `${h}h ${m}m`;
}

export function formatCompactFocus(secs: number): string {
  const mins = Math.round(secs / 60);
  if (mins < 60) return `${mins}m`;
  const h = Math.floor(mins / 60);
  const m = mins % 60;
  return m === 0 ? `${h}h` : `${h}h ${m}m`;
}

export function formatHourRange(peak: PeakWindow): string {
  const pad = (h: number) => `${String(h).padStart(2, '0')}:00`;
  return `${pad(peak.start_hour)}–${pad(peak.end_hour)}`;
}

export function formatRate(rate: number | null): string {
  if (rate === null) return '—';
  return `${Math.round(rate * 100)}%`;
}

export function computeDelta(current: number, previous: number): ComparisonDelta {
  const diffSecs = current - previous;
  if (previous <= 0) {
    return current > 0
      ? { direction: 'new', diffSecs, pct: null }
      : { direction: 'flat', diffSecs: 0, pct: null };
  }
  if (diffSecs === 0) {
    return { direction: 'flat', diffSecs: 0, pct: 0 };
  }
  return {
    direction: diffSecs > 0 ? 'up' : 'down',
    diffSecs,
    pct: (Math.abs(diffSecs) / previous) * 100,
  };
}

export function formatDeltaText(delta: ComparisonDelta, isZh: boolean): string {
  if (delta.direction === 'new') return isZh ? '新增专注' : 'New focus';
  if (delta.direction === 'flat') return isZh ? '持平' : 'No change';
  const arrow = delta.direction === 'up' ? '↑' : '↓';
  const pct = delta.pct !== null ? `${delta.pct.toFixed(1)}%` : '';
  const diff = formatCompactFocus(Math.abs(delta.diffSecs));
  return `${arrow} ${pct} (${delta.direction === 'up' ? '+' : '-'}${diff})`;
}

export function getBucketSummaries(buckets: TimeBuckets): BucketSummary[] {
  const keys: BucketKey[] = ['morning', 'afternoon', 'evening', 'late_night'];
  const total = keys.reduce((acc, k) => acc + buckets[k].focus_secs, 0);
  return keys.map((key) => ({
    key,
    focus_secs: buckets[key].focus_secs,
    rounds: buckets[key].rounds,
    share: total > 0 ? buckets[key].focus_secs / total : 0,
  }));
}

export function bucketLabel(key: BucketKey, isZh: boolean): string {
  if (isZh) {
    switch (key) {
      case 'morning':
        return '上午 (05–12)';
      case 'afternoon':
        return '下午 (12–18)';
      case 'evening':
        return '晚间 (18–24)';
      case 'late_night':
        return '深夜 (00–05)';
    }
  }
  switch (key) {
    case 'morning':
      return 'Morning (05–12)';
    case 'afternoon':
      return 'Afternoon (12–18)';
    case 'evening':
      return 'Evening (18–24)';
    case 'late_night':
      return 'Late night (00–05)';
  }
}

export function shiftDate(dateStr: string, days: number): string {
  const [y, m, d] = dateStr.split('-').map(Number);
  const dt = new Date(y, m - 1, d + days, 12);
  return [
    dt.getFullYear(),
    String(dt.getMonth() + 1).padStart(2, '0'),
    String(dt.getDate()).padStart(2, '0'),
  ].join('-');
}

export function shortDate(dateStr: string, locale: string): string {
  const [y, m, d] = dateStr.split('-').map(Number);
  return new Date(y, m - 1, d, 12).toLocaleDateString(locale, {
    month: 'numeric',
    day: 'numeric',
  });
}

export function weekdayShort(dateStr: string, locale: string): string {
  const [y, m, d] = dateStr.split('-').map(Number);
  return new Date(y, m - 1, d, 12).toLocaleDateString(locale, { weekday: 'short' });
}

export function buildDailyInsights(review: DailyReview, isZh: boolean): string[] {
  if (review.completed_rounds === 0) {
    if (review.interrupted_rounds > 0) {
      return [
        isZh
          ? `当天启动了 ${review.interrupted_rounds} 轮专注但均未完成，建议下次缩短单轮时长或先排除打断源。`
          : `${review.interrupted_rounds} focus round(s) were interrupted before finishing. Try a shorter round or fewer distractions.`,
      ];
    }
    return [
      isZh
        ? '当天暂无已完成的专注记录；开启一轮专注后，这里会自动生成节律与复盘摘要。'
        : 'No completed focus rounds recorded for this day yet.',
    ];
  }

  const lines: string[] = [];

  // 1. Baseline comparison
  if (review.baseline_7d_avg_focus_secs > 0) {
    const delta = computeDelta(review.focus_secs, review.baseline_7d_avg_focus_secs);
    const avgStr = formatFocusSecs(review.baseline_7d_avg_focus_secs, isZh);
    if (delta.direction === 'up' && (delta.pct ?? 0) >= 10) {
      lines.push(
        isZh
          ? `专注节奏高于近 7 日均值（${avgStr}），多出 ${formatCompactFocus(delta.diffSecs)}，整体状态积极。`
          : `Above your 7-day average (${avgStr}) by ${formatCompactFocus(delta.diffSecs)}.`
      );
    } else if (delta.direction === 'down' && (delta.pct ?? 0) >= 20) {
      lines.push(
        isZh
          ? `专注时长低于近 7 日均值（${avgStr}）约 ${delta.pct?.toFixed(0)}%，若非休息/外出安排，可复盘今天主要打断因素。`
          : `About ${delta.pct?.toFixed(0)}% below your 7-day average (${avgStr}). Worth checking what broke your flow.`
      );
    } else {
      lines.push(
        isZh
          ? `专注输出与近 7 日均值（${avgStr}）基本持平，节奏稳定。`
          : `In line with your 7-day average (${avgStr}), keeping a steady rhythm.`
      );
    }
  } else if (review.prev_day_focus_secs > 0) {
    const delta = computeDelta(review.focus_secs, review.prev_day_focus_secs);
    lines.push(
      isZh
        ? `较前一日（${formatFocusSecs(review.prev_day_focus_secs, true)}）${formatDeltaText(delta, true)}。`
        : `Compared to the previous day (${formatFocusSecs(review.prev_day_focus_secs, false)}): ${formatDeltaText(delta, false)}.`
    );
  }

  // 2. Peak window & dominant bucket
  const topBucket = [...getBucketSummaries(review.time_buckets)].sort(
    (a, b) => b.focus_secs - a.focus_secs
  )[0];
  if (review.peak_window && topBucket && topBucket.focus_secs > 0) {
    const sharePct = Math.round(topBucket.share * 100);
    lines.push(
      isZh
        ? `高效黄金窗口在 ${formatHourRange(review.peak_window)}（${review.peak_window.rounds} 轮 / ${formatCompactFocus(review.peak_window.focus_secs)}），主产出集中在${bucketLabel(topBucket.key, true)}（占 ${sharePct}%）。`
        : `Peak window: ${formatHourRange(review.peak_window)} (${review.peak_window.rounds} rounds / ${formatCompactFocus(review.peak_window.focus_secs)}), led by ${bucketLabel(topBucket.key, false)} (${sharePct}%).`
    );
  }

  // 3. Continuity & active span
  if (review.first_start_time && review.last_end_time) {
    lines.push(
      isZh
        ? `专注跨度 ${review.first_start_time}–${review.last_end_time}，最长连续专注 ${review.longest_chain_rounds} 轮。`
        : `Active focus span ${review.first_start_time}–${review.last_end_time}, longest streak ${review.longest_chain_rounds} consecutive round(s).`
    );
  }

  // 4. Completion quality
  if (review.completion_rate !== null) {
    const ratePct = Math.round(review.completion_rate * 100);
    if (review.interrupted_rounds === 0) {
      lines.push(
        isZh
          ? `完成率 100%（零中途放弃），每轮收尾干净。`
          : `100% completion rate with zero interrupted rounds.`
      );
    } else if (ratePct < 75) {
      lines.push(
        isZh
          ? `完成率 ${ratePct}%（中断 ${review.interrupted_rounds} 轮），建议把大任务拆细或切换为较短的专注预设。`
          : `Completion rate is ${ratePct}% (${review.interrupted_rounds} interrupted). Consider shorter focus intervals or fewer context switches.`
      );
    } else {
      lines.push(
        isZh
          ? `完成率 ${ratePct}%（中断 ${review.interrupted_rounds} 轮），整体可控。`
          : `Completion rate is ${ratePct}% (${review.interrupted_rounds} interrupted).`
      );
    }
  }

  return lines;
}

export function buildWeeklyInsights(review: WeeklyReview, locale: string, isZh: boolean): string[] {
  if (review.completed_rounds === 0) {
    return [
      isZh
        ? '本周暂无已完成的专注记录；完成首轮专注后会自动汇总周趋势与黄金时段。'
        : 'No completed focus rounds recorded in this week yet.',
    ];
  }

  const lines: string[] = [];

  // 1. Week-over-week delta
  const delta = computeDelta(review.focus_secs, review.prev_week_focus_secs);
  if (review.prev_week_focus_secs > 0) {
    lines.push(
      isZh
        ? `本周累计专注 ${formatFocusSecs(review.focus_secs, true)}（${review.completed_rounds} 轮），较上周 ${formatDeltaText(delta, true)}。`
        : `Total focus ${formatFocusSecs(review.focus_secs, false)} (${review.completed_rounds} rounds), ${formatDeltaText(delta, false)} vs last week.`
    );
  } else {
    lines.push(
      isZh
        ? `本周累计专注 ${formatFocusSecs(review.focus_secs, true)}，共完成 ${review.completed_rounds} 轮专注。`
        : `Total focus ${formatFocusSecs(review.focus_secs, false)} across ${review.completed_rounds} completed rounds.`
    );
  }

  // 2. Consistency & best day
  const best = review.best_day;
  if (best) {
    const bestLabel = `${shortDate(best.date, locale)}（${weekdayShort(best.date, locale)}）`;
    lines.push(
      isZh
        ? `活跃 ${review.active_days}/7 天（活跃日均 ${formatCompactFocus(review.avg_active_day_focus_secs)}），最高产日为 ${bestLabel}（${formatCompactFocus(best.focus_secs)} / ${best.rounds} 轮）。`
        : `Active ${review.active_days}/7 days (avg ${formatCompactFocus(review.avg_active_day_focus_secs)}/active day). Best day: ${shortDate(best.date, locale)} (${formatCompactFocus(best.focus_secs)} / ${best.rounds} rounds).`
    );
  }

  // 3. Peak time-of-day pattern
  const topBucket = [...getBucketSummaries(review.time_buckets)].sort(
    (a, b) => b.focus_secs - a.focus_secs
  )[0];
  if (review.peak_window && topBucket && topBucket.focus_secs > 0) {
    const sharePct = Math.round(topBucket.share * 100);
    lines.push(
      isZh
        ? `全周最稳定的深度工作窗口是 ${formatHourRange(review.peak_window)}，${bucketLabel(topBucket.key, true)}贡献了 ${sharePct}% 的专注时长，适合把最难的科研/写作任务排在该时段。`
        : `Strongest focus window: ${formatHourRange(review.peak_window)}; ${bucketLabel(topBucket.key, false)} accounted for ${sharePct}% of total focus time.`
    );
  }

  // 4. Completion & reward fund summary
  const rateText = formatRate(review.completion_rate);
  if (review.income_minor > 0 || review.expense_minor > 0) {
    const netSign = review.net_minor > 0 ? '+' : review.net_minor < 0 ? '-' : '';
    const netStr = `${netSign}${money(Math.abs(review.net_minor))}`;
    lines.push(
      isZh
        ? `周完成率 ${rateText}；奖励基金入账 ${money(review.income_minor)}、支出 ${money(review.expense_minor)}、净结余 ${netStr}。`
        : `Completion rate ${rateText}; reward income ${money(review.income_minor)}, spent ${money(review.expense_minor)}, net ${netStr}.`
    );
  } else if (review.completion_rate !== null) {
    lines.push(
      isZh
        ? `本周专注完成率 ${rateText}（中断 ${review.interrupted_rounds} 轮）。`
        : `Weekly completion rate ${rateText} (${review.interrupted_rounds} interrupted).`
    );
  }

  return lines;
}

export function formatDailyReviewMarkdown(review: DailyReview, isZh: boolean): string {
  const insights = buildDailyInsights(review, isZh);
  const delta = computeDelta(review.focus_secs, review.prev_day_focus_secs);
  const span =
    review.first_start_time && review.last_end_time
      ? `${review.first_start_time}–${review.last_end_time}`
      : '—';
  const peak = review.peak_window
    ? `${formatHourRange(review.peak_window)}（${formatCompactFocus(review.peak_window.focus_secs)} / ${review.peak_window.rounds} 轮）`
    : '—';

  if (!isZh) {
    return [
      `### Focus Daily Review (${review.date})`,
      `- **Focus Time**: ${formatFocusSecs(review.focus_secs, false)} (${review.completed_rounds} rounds, ${formatDeltaText(delta, false)} vs previous day)`,
      `- **Completion Rate**: ${formatRate(review.completion_rate)} (interrupted: ${review.interrupted_rounds})`,
      `- **Focus Rhythm**: span ${span}, longest streak ${review.longest_chain_rounds} round(s), peak ${review.peak_window ? formatHourRange(review.peak_window) : '—'}`,
      `- **Reward Fund**: income ${money(review.income_minor)}, expense ${money(review.expense_minor)}`,
      '',
      '**Summary**:',
      ...insights.map((line) => `- ${line}`),
    ].join('\n');
  }

  return [
    `### 专注日报复盘（${review.date}）`,
    `- **专注时长**：${formatFocusSecs(review.focus_secs, true)}（完成 ${review.completed_rounds} 轮，较前日 ${formatDeltaText(delta, true)}）`,
    `- **完成质量**：完成率 ${formatRate(review.completion_rate)}（中途放弃 ${review.interrupted_rounds} 轮）`,
    `- **专注节律**：跨度 ${span} ｜ 最长连续 ${review.longest_chain_rounds} 轮 ｜ 黄金窗口 ${peak}`,
    `- **奖励基金**：今日入账 ${money(review.income_minor)} ｜ 支出 ${money(review.expense_minor)}`,
    '',
    '**复盘分析**：',
    ...insights.map((line) => `- ${line}`),
  ].join('\n');
}

export function formatWeeklyReviewMarkdown(
  review: WeeklyReview,
  locale: string,
  isZh: boolean
): string {
  const insights = buildWeeklyInsights(review, locale, isZh);
  const delta = computeDelta(review.focus_secs, review.prev_week_focus_secs);
  const netSign = review.net_minor > 0 ? '+' : review.net_minor < 0 ? '-' : '';
  const netStr = `${netSign}${money(Math.abs(review.net_minor))}`;

  if (!isZh) {
    const dayRows = review.days.map(
      (d) =>
        `| ${d.date} (${weekdayShort(d.date, locale)}) | ${formatCompactFocus(d.focus_secs)} | ${d.rounds} | ${money(d.income_minor)} |`
    );
    return [
      `### Focus Weekly Review (${review.week_label}, ${review.start_date} ~ ${review.end_date})`,
      `- **Total Focus**: ${formatFocusSecs(review.focus_secs, false)} (${review.completed_rounds} rounds, ${formatDeltaText(delta, false)} vs last week)`,
      `- **Consistency**: ${review.active_days}/7 active days, avg ${formatCompactFocus(review.avg_active_day_focus_secs)}/active day, completion ${formatRate(review.completion_rate)}`,
      `- **Reward Fund**: income ${money(review.income_minor)}, expense ${money(review.expense_minor)}, net ${netStr}`,
      '',
      '| Date | Focus | Rounds | Reward |',
      '| :--- | :---: | :---: | :---: |',
      ...dayRows,
      '',
      '**Insights**:',
      ...insights.map((line) => `- ${line}`),
    ].join('\n');
  }

  const dayRows = review.days.map(
    (d) =>
      `| ${d.date}（${weekdayShort(d.date, locale)}） | ${formatCompactFocus(d.focus_secs)} | ${d.rounds} | ${money(d.income_minor)} |`
  );
  return [
    `### 专注周报复盘（${review.week_label}，${review.start_date} 至 ${review.end_date}）`,
    `- **累计专注**：${formatFocusSecs(review.focus_secs, true)}（完成 ${review.completed_rounds} 轮，较上周 ${formatDeltaText(delta, true)}）`,
    `- **稳定度**：活跃 ${review.active_days}/7 天 ｜ 活跃日均 ${formatCompactFocus(review.avg_active_day_focus_secs)} ｜ 完成率 ${formatRate(review.completion_rate)}`,
    `- **奖励基金**：入账 ${money(review.income_minor)} ｜ 支出 ${money(review.expense_minor)} ｜ 净结余 ${netStr}`,
    '',
    '| 日期 | 专注时长 | 完成轮数 | 奖励入账 |',
    '| :--- | :---: | :---: | :---: |',
    ...dayRows,
    '',
    '**周度洞察**：',
    ...insights.map((line) => `- ${line}`),
  ].join('\n');
}
