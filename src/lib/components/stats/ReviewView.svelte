<script lang="ts">
  import { onMount } from 'svelte';
  import { statsGetDailyReview, statsGetWeeklyReview } from '$lib/ipc';
  import type { DailyReview, WeeklyReview } from '$lib/types';
  import { money } from '$lib/utils/money';
  import {
    bucketLabel,
    buildDailyInsights,
    buildWeeklyInsights,
    computeDelta,
    formatCompactFocus,
    formatDeltaText,
    formatFocusSecs,
    formatHourRange,
    formatRate,
    formatDailyReviewMarkdown,
    formatWeeklyReviewMarkdown,
    getBucketSummaries,
    shiftDate,
    shortDate,
    weekdayShort,
  } from '$lib/utils/review';
  import { getLocale } from '$paraglide/runtime.js';
  import * as m from '$paraglide/messages.js';

  let { refreshToken = 0 }: { refreshToken?: number } = $props();

  type Mode = 'daily' | 'weekly';
  type WeekMetric = 'time' | 'rounds';

  let mode = $state<Mode>('daily');
  let selectedDate = $state<string | undefined>(undefined);
  let weekOffset = $state(0);
  let weekMetric = $state<WeekMetric>('time');

  let daily = $state<DailyReview | null>(null);
  let weekly = $state<WeeklyReview | null>(null);
  let loading = $state(true);
  let error = $state('');
  let copyState = $state<'idle' | 'copied' | 'failed'>('idle');

  let generation = 0;
  let disposed = false;
  let copyTimer: ReturnType<typeof setTimeout> | null = null;

  const locale = $derived(getLocale());
  const isZh = $derived(locale.startsWith('zh'));

  async function loadCurrent() {
    const req = ++generation;
    loading = true;
    error = '';
    try {
      if (mode === 'daily') {
        const result = await statsGetDailyReview(selectedDate);
        if (disposed || req !== generation) return;
        daily = result;
        if (result.is_today) selectedDate = undefined;
      } else {
        const result = await statsGetWeeklyReview(weekOffset);
        if (disposed || req !== generation) return;
        weekly = result;
      }
    } catch {
      if (!disposed && req === generation) error = m.review_load_failed();
    } finally {
      if (!disposed && req === generation) loading = false;
    }
  }

  function switchMode(next: Mode) {
    if (mode === next) return;
    mode = next;
    copyState = 'idle';
    void loadCurrent();
  }

  function stepDaily(deltaDays: number) {
    if (!daily) return;
    if (deltaDays > 0 && daily.is_today) return;
    selectedDate = shiftDate(daily.date, deltaDays);
    void loadCurrent();
  }

  function stepWeekly(deltaWeeks: number) {
    const next = weekOffset + deltaWeeks;
    if (next > 0) return;
    weekOffset = next;
    void loadCurrent();
  }

  function jumpToLatest() {
    if (mode === 'daily') {
      if (daily?.is_today && !selectedDate) return;
      selectedDate = undefined;
    } else {
      if (weekOffset === 0) return;
      weekOffset = 0;
    }
    void loadCurrent();
  }

  async function copyMarkdown() {
    let text = '';
    if (mode === 'daily' && daily) {
      text = formatDailyReviewMarkdown(daily, isZh);
    } else if (mode === 'weekly' && weekly) {
      text = formatWeeklyReviewMarkdown(weekly, locale, isZh);
    } else {
      return;
    }

    if (copyTimer) clearTimeout(copyTimer);
    try {
      await navigator.clipboard.writeText(text);
      copyState = 'copied';
    } catch {
      copyState = 'failed';
    }
    copyTimer = setTimeout(() => {
      copyState = 'idle';
    }, 2200);
  }

  const dailyDelta = $derived(
    daily ? computeDelta(daily.focus_secs, daily.prev_day_focus_secs) : null
  );
  const weeklyDelta = $derived(
    weekly ? computeDelta(weekly.focus_secs, weekly.prev_week_focus_secs) : null
  );
  const dailyInsights = $derived(daily ? buildDailyInsights(daily, isZh) : []);
  const weeklyInsights = $derived(weekly ? buildWeeklyInsights(weekly, locale, isZh) : []);
  const dailyBuckets = $derived(daily ? getBucketSummaries(daily.time_buckets) : []);
  const weeklyBuckets = $derived(weekly ? getBucketSummaries(weekly.time_buckets) : []);

  const maxHourSecs = $derived(daily ? Math.max(1, ...daily.by_hour_secs) : 1);
  const maxWeekVal = $derived(
    weekly
      ? Math.max(1, ...weekly.days.map((d) => (weekMetric === 'time' ? d.focus_secs : d.rounds)))
      : 1
  );

  const hourTicks = [0, 6, 12, 18];

  let initialized = false;
  onMount(() => {
    initialized = true;
    void loadCurrent();
    return () => {
      disposed = true;
      if (copyTimer) clearTimeout(copyTimer);
    };
  });

  $effect(() => {
    void refreshToken;
    if (!initialized) return;
    void loadCurrent();
  });
</script>

<div class="review" aria-busy={loading}>
  <!-- Toolbar -->
  <div class="toolbar">
    <div class="toolbar-left">
      <div class="segmented" role="group" aria-label={m.stats_tab_review()}>
        <button
          class:active={mode === 'daily'}
          aria-pressed={mode === 'daily'}
          onclick={() => switchMode('daily')}>{m.review_mode_daily()}</button
        >
        <button
          class:active={mode === 'weekly'}
          aria-pressed={mode === 'weekly'}
          onclick={() => switchMode('weekly')}>{m.review_mode_weekly()}</button
        >
      </div>

      <div class="period-nav">
        <button
          class="nav-btn"
          aria-label={m.review_prev_period()}
          onclick={() => (mode === 'daily' ? stepDaily(-1) : stepWeekly(-1))}
        >
          ‹
        </button>
        <span class="period-label">
          {#if mode === 'daily' && daily}
            {daily.date}{daily.is_today ? ` · ${m.stats_tab_today()}` : ''}
          {:else if mode === 'weekly' && weekly}
            {weekly.week_label} ({shortDate(weekly.start_date, locale)}–{shortDate(
              weekly.end_date,
              locale
            )})
          {:else}
            —
          {/if}
        </span>
        <button
          class="nav-btn"
          aria-label={m.review_next_period()}
          disabled={mode === 'daily' ? (daily?.is_today ?? true) : weekOffset >= 0}
          onclick={() => (mode === 'daily' ? stepDaily(1) : stepWeekly(1))}
        >
          ›
        </button>
        {#if (mode === 'daily' && daily && !daily.is_today) || (mode === 'weekly' && weekOffset < 0)}
          <button class="today-btn" onclick={jumpToLatest}>
            {mode === 'daily' ? m.stats_tab_today() : m.stats_tab_week()}
          </button>
        {/if}
      </div>
    </div>

    <button
      class="copy-btn"
      class:copied={copyState === 'copied'}
      disabled={loading || (mode === 'daily' ? !daily : !weekly)}
      onclick={copyMarkdown}
    >
      {#if copyState === 'copied'}
        {m.review_copied()}
      {:else if copyState === 'failed'}
        {m.review_copy_failed()}
      {:else}
        {m.review_copy_markdown()}
      {/if}
    </button>
  </div>

  <!-- Body -->
  <div class="body">
    {#if error}
      <div class="state-box" role="alert">
        <span>{error}</span>
        <button class="ui-button" onclick={() => void loadCurrent()}>{m.ui_retry()}</button>
      </div>
    {:else if mode === 'daily' && daily}
      <!-- Daily KPI row -->
      <div class="kpi-grid">
        <div class="kpi">
          <span class="kpi-label">{m.stats_focus_time()}</span>
          <strong class="kpi-value">{formatCompactFocus(daily.focus_secs)}</strong>
          {#if dailyDelta}
            <span
              class="kpi-sub"
              class:up={dailyDelta.direction === 'up' || dailyDelta.direction === 'new'}
              class:down={dailyDelta.direction === 'down'}
            >
              {m.review_vs_prev_day()}: {formatDeltaText(dailyDelta, isZh)}
            </span>
          {/if}
        </div>
        <div class="kpi">
          <span class="kpi-label">{m.stats_rounds()} / {m.stats_completion()}</span>
          <strong class="kpi-value">
            {daily.completed_rounds}
            <span class="kpi-inline-sub">{formatRate(daily.completion_rate)}</span>
          </strong>
          <span class="kpi-sub">
            {m.review_interrupted_count({ count: daily.interrupted_rounds })}
          </span>
        </div>
        <div class="kpi">
          <span class="kpi-label">{m.review_rhythm()}</span>
          <strong class="kpi-value">
            {daily.first_start_time && daily.last_end_time
              ? `${daily.first_start_time}–${daily.last_end_time}`
              : '—'}
          </strong>
          <span class="kpi-sub">
            {m.review_longest_chain({ count: daily.longest_chain_rounds })}
          </span>
        </div>
        <div class="kpi">
          <span class="kpi-label">{m.review_reward()}</span>
          <strong class="kpi-value income">{money(daily.income_minor)}</strong>
          <span class="kpi-sub">
            {daily.peak_window
              ? `${m.review_peak_window()}: ${formatHourRange(daily.peak_window)}`
              : m.review_no_peak()}
          </span>
        </div>
      </div>

      <!-- Daily distribution: hourly + 4-bucket bar -->
      <div class="panel-row">
        <section class="panel chart-panel">
          <header class="panel-header">
            <h3>{m.review_hourly_focus()}</h3>
            <span class="panel-meta">
              {m.review_baseline_7d({
                value: formatCompactFocus(daily.baseline_7d_avg_focus_secs),
              })}
            </span>
          </header>
          <div class="hour-bars" role="img" aria-label={m.review_hourly_focus()}>
            {#each daily.by_hour_secs as secs, h}
              {@const pct = secs > 0 ? Math.max(6, Math.round((secs / maxHourSecs) * 100)) : 0}
              {@const label = `${String(h).padStart(2, '0')}:00 · ${formatCompactFocus(secs)} (${daily.by_hour_rounds[h]})`}
              <div class="hour-col" title={label}>
                <div class="hour-track">
                  <div class="hour-fill" class:empty={secs === 0} style:height="{pct}%"></div>
                </div>
                <span class="hour-tick">
                  {hourTicks.includes(h) ? String(h).padStart(2, '0') : ''}
                </span>
              </div>
            {/each}
          </div>
        </section>

        <section class="panel bucket-panel">
          <header class="panel-header">
            <h3>{m.review_time_buckets()}</h3>
          </header>
          <div class="buckets">
            {#each dailyBuckets as b (b.key)}
              <div class="bucket-row">
                <div class="bucket-meta">
                  <span>{bucketLabel(b.key, isZh)}</span>
                  <span class="bucket-val">{formatCompactFocus(b.focus_secs)}</span>
                </div>
                <div class="bucket-track">
                  <div class="bucket-fill" style:width="{Math.round(b.share * 100)}%"></div>
                </div>
              </div>
            {/each}
          </div>
        </section>
      </div>

      <!-- Automated insights -->
      <section class="panel insights-panel">
        <header class="panel-header">
          <h3>{m.review_insights_title()}</h3>
        </header>
        <ul class="insights">
          {#each dailyInsights as line}
            <li>{line}</li>
          {/each}
        </ul>
      </section>
    {:else if mode === 'weekly' && weekly}
      <!-- Weekly KPI row -->
      <div class="kpi-grid">
        <div class="kpi">
          <span class="kpi-label">{m.stats_focus_time()}</span>
          <strong class="kpi-value">{formatFocusSecs(weekly.focus_secs, isZh)}</strong>
          {#if weeklyDelta}
            <span
              class="kpi-sub"
              class:up={weeklyDelta.direction === 'up' || weeklyDelta.direction === 'new'}
              class:down={weeklyDelta.direction === 'down'}
            >
              {m.review_vs_prev_week()}: {formatDeltaText(weeklyDelta, isZh)}
            </span>
          {/if}
        </div>
        <div class="kpi">
          <span class="kpi-label">{m.stats_rounds()} / {m.stats_completion()}</span>
          <strong class="kpi-value">
            {weekly.completed_rounds}
            <span class="kpi-inline-sub">{formatRate(weekly.completion_rate)}</span>
          </strong>
          <span class="kpi-sub">
            {m.review_interrupted_count({ count: weekly.interrupted_rounds })}
          </span>
        </div>
        <div class="kpi">
          <span class="kpi-label">{m.review_consistency()}</span>
          <strong class="kpi-value">{weekly.active_days}/7</strong>
          <span class="kpi-sub">
            {m.review_active_avg({ value: formatCompactFocus(weekly.avg_active_day_focus_secs) })}
          </span>
        </div>
        <div class="kpi">
          <span class="kpi-label">{m.review_reward()}</span>
          <strong class="kpi-value income">{money(weekly.income_minor)}</strong>
          <span class="kpi-sub">
            {m.review_net_savings({
              amount: `${weekly.net_minor < 0 ? '-' : '+'}${money(Math.abs(weekly.net_minor))}`,
            })}
          </span>
        </div>
      </div>

      <!-- Weekly distribution: 7-day bars + 4-bucket bar -->
      <div class="panel-row">
        <section class="panel chart-panel">
          <header class="panel-header">
            <h3>{m.review_weekly_trend()}</h3>
            <div class="mini-switch" role="group" aria-label={m.review_weekly_trend()}>
              <button class:active={weekMetric === 'time'} onclick={() => (weekMetric = 'time')}
                >{m.review_metric_time()}</button
              >
              <button class:active={weekMetric === 'rounds'} onclick={() => (weekMetric = 'rounds')}
                >{m.review_metric_rounds()}</button
              >
            </div>
          </header>
          <div class="week-bars" role="img" aria-label={m.review_weekly_trend()}>
            {#each weekly.days as d (d.date)}
              {@const val = weekMetric === 'time' ? d.focus_secs : d.rounds}
              {@const pct = val > 0 ? Math.max(8, Math.round((val / maxWeekVal) * 100)) : 0}
              {@const isBest = weekly.best_day?.date === d.date && d.rounds > 0}
              {@const tooltip = `${d.date} (${weekdayShort(d.date, locale)}) · ${formatCompactFocus(d.focus_secs)} · ${d.rounds} · ${money(d.income_minor)}`}
              <div class="week-col" title={tooltip}>
                <span class="week-val">
                  {val > 0
                    ? weekMetric === 'time'
                      ? formatCompactFocus(d.focus_secs)
                      : d.rounds
                    : ''}
                </span>
                <div class="week-track">
                  <div
                    class="week-fill"
                    class:best={isBest}
                    class:empty={val === 0}
                    style:height="{pct}%"
                  ></div>
                </div>
                <span class="week-day">{weekdayShort(d.date, locale)}</span>
              </div>
            {/each}
          </div>
        </section>

        <section class="panel bucket-panel">
          <header class="panel-header">
            <h3>{m.review_time_buckets()}</h3>
          </header>
          <div class="buckets">
            {#each weeklyBuckets as b (b.key)}
              <div class="bucket-row">
                <div class="bucket-meta">
                  <span>{bucketLabel(b.key, isZh)}</span>
                  <span class="bucket-val">{formatCompactFocus(b.focus_secs)}</span>
                </div>
                <div class="bucket-track">
                  <div class="bucket-fill" style:width="{Math.round(b.share * 100)}%"></div>
                </div>
              </div>
            {/each}
          </div>
        </section>
      </div>

      <!-- Automated insights -->
      <section class="panel insights-panel">
        <header class="panel-header">
          <h3>{m.review_insights_title()}</h3>
        </header>
        <ul class="insights">
          {#each weeklyInsights as line}
            <li>{line}</li>
          {/each}
        </ul>
      </section>
    {:else}
      <div class="state-box" role="status">{m.wallet_loading()}</div>
    {/if}
  </div>
</div>

<style>
  .review {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }

  .toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 24px;
    border-bottom: 1px solid var(--color-separator);
    flex-shrink: 0;
  }

  .toolbar-left {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
  }

  .segmented {
    display: inline-flex;
    padding: 2px;
    border-radius: 6px;
    background: var(--surface-sidebar);
    border: 1px solid var(--color-separator);
  }

  .segmented button {
    border: 0;
    background: transparent;
    color: var(--color-foreground-darker);
    font-size: 12px;
    padding: 4px 12px;
    border-radius: 4px;
    cursor: pointer;
  }

  .segmented button.active {
    background: var(--surface-panel);
    color: var(--color-foreground);
    font-weight: 600;
  }

  .period-nav {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .nav-btn {
    width: 26px;
    height: 26px;
    border-radius: 6px;
    border: 1px solid var(--color-separator);
    background: var(--surface-panel);
    color: var(--color-foreground);
    cursor: pointer;
    display: grid;
    place-items: center;
    font-size: 15px;
    line-height: 1;
  }

  .nav-btn:hover:not(:disabled) {
    background: var(--color-hover);
  }

  .nav-btn:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .period-label {
    font-size: 13px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    color: var(--color-foreground);
    min-width: 148px;
    text-align: center;
  }

  .today-btn {
    border: 1px solid var(--color-separator);
    background: transparent;
    color: var(--color-foreground-darker);
    font-size: 12px;
    padding: 3px 8px;
    border-radius: 5px;
    cursor: pointer;
  }

  .today-btn:hover {
    color: var(--color-foreground);
    background: var(--color-hover);
  }

  .copy-btn {
    border: 1px solid var(--color-separator);
    background: var(--surface-panel);
    color: var(--color-foreground);
    font-size: 12px;
    font-weight: 500;
    padding: 5px 12px;
    border-radius: 6px;
    cursor: pointer;
    flex-shrink: 0;
  }

  .copy-btn:hover:not(:disabled) {
    background: var(--color-hover);
  }

  .copy-btn.copied {
    color: var(--color-income);
    border-color: var(--color-income);
  }

  .body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 16px 24px 20px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .state-box {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 12px;
    color: var(--color-foreground-darker);
    font-size: 13px;
  }

  .kpi-grid {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 12px;
  }

  .kpi {
    background: var(--surface-panel);
    border: 1px solid var(--color-separator);
    border-radius: var(--radius-panel);
    padding: 12px 14px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .kpi-label {
    font-size: 11px;
    font-weight: 600;
    color: var(--color-foreground-darker);
  }

  .kpi-value {
    font-size: 20px;
    font-weight: 600;
    line-height: 1.25;
    font-variant-numeric: tabular-nums;
    color: var(--color-foreground);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .kpi-value.income {
    color: var(--color-income);
  }

  .kpi-inline-sub {
    font-size: 13px;
    font-weight: 500;
    color: var(--color-foreground-darker);
    margin-left: 4px;
  }

  .kpi-sub {
    font-size: 11px;
    color: var(--color-foreground-darker);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .kpi-sub.up {
    color: var(--color-income);
  }

  .kpi-sub.down {
    color: var(--color-expense);
  }

  .panel-row {
    display: grid;
    grid-template-columns: 1.65fr 1fr;
    gap: 12px;
  }

  .panel {
    background: var(--surface-panel);
    border: 1px solid var(--color-separator);
    border-radius: var(--radius-panel);
    padding: 12px 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
  }

  .panel-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .panel-header h3 {
    font-size: 12px;
    font-weight: 600;
    color: var(--color-foreground);
  }

  .panel-meta {
    font-size: 11px;
    color: var(--color-foreground-darker);
    font-variant-numeric: tabular-nums;
  }

  .hour-bars {
    display: grid;
    grid-template-columns: repeat(24, minmax(0, 1fr));
    gap: 3px;
    height: 104px;
    align-items: end;
  }

  .hour-col {
    display: flex;
    flex-direction: column;
    align-items: center;
    height: 100%;
    gap: 4px;
  }

  .hour-track {
    flex: 1;
    width: 100%;
    display: flex;
    align-items: flex-end;
    border-bottom: 1px solid var(--color-separator);
  }

  .hour-fill {
    width: 100%;
    border-radius: 2px 2px 0 0;
    background: var(--color-focus-round);
  }

  .hour-fill.empty {
    height: 2px !important;
    background: var(--color-separator);
  }

  .hour-tick {
    font-size: 10px;
    height: 14px;
    line-height: 14px;
    color: var(--color-foreground-darker);
    font-variant-numeric: tabular-nums;
  }

  .mini-switch {
    display: inline-flex;
    gap: 2px;
    background: var(--surface-sidebar);
    padding: 2px;
    border-radius: 5px;
  }

  .mini-switch button {
    border: 0;
    background: transparent;
    color: var(--color-foreground-darker);
    font-size: 11px;
    padding: 2px 8px;
    border-radius: 4px;
    cursor: pointer;
  }

  .mini-switch button.active {
    background: var(--surface-panel);
    color: var(--color-foreground);
    font-weight: 600;
  }

  .week-bars {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    gap: 8px;
    height: 108px;
    align-items: end;
  }

  .week-col {
    display: flex;
    flex-direction: column;
    align-items: center;
    height: 100%;
    gap: 4px;
  }

  .week-val {
    font-size: 10px;
    height: 14px;
    line-height: 14px;
    color: var(--color-foreground-darker);
    font-variant-numeric: tabular-nums;
  }

  .week-track {
    flex: 1;
    width: 100%;
    max-width: 36px;
    display: flex;
    align-items: flex-end;
    border-bottom: 1px solid var(--color-separator);
  }

  .week-fill {
    width: 100%;
    border-radius: 3px 3px 0 0;
    background: color-mix(in srgb, var(--color-focus-round) 76%, transparent);
  }

  .week-fill.best {
    background: var(--color-focus-round);
  }

  .week-fill.empty {
    height: 2px !important;
    background: var(--color-separator);
  }

  .week-day {
    font-size: 11px;
    color: var(--color-foreground-darker);
  }

  .buckets {
    display: flex;
    flex-direction: column;
    gap: 8px;
    justify-content: center;
    flex: 1;
  }

  .bucket-row {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .bucket-meta {
    display: flex;
    justify-content: space-between;
    font-size: 11px;
    color: var(--color-foreground-darker);
  }

  .bucket-val {
    font-variant-numeric: tabular-nums;
    color: var(--color-foreground);
  }

  .bucket-track {
    height: 6px;
    border-radius: 3px;
    background: var(--color-separator);
    overflow: hidden;
  }

  .bucket-fill {
    height: 100%;
    border-radius: 3px;
    background: var(--color-focus-round);
  }

  .insights {
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .insights li {
    position: relative;
    padding-left: 14px;
    font-size: 13px;
    line-height: 1.5;
    color: var(--color-foreground);
    user-select: text;
  }

  .insights li::before {
    content: '';
    position: absolute;
    left: 2px;
    top: 8px;
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: var(--color-focus-round);
  }
</style>
