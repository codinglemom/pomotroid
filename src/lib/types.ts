// Shared TypeScript types mirroring Rust structs (must stay in sync with Rust serde output).

export type RoundType = 'work' | 'short-break' | 'long-break';

/** Mirrors Rust `TimerSnapshot` — emitted via timer:tick / timer:round-change events
 *  and returned by the `timer_get_state` IPC command. */
export interface TimerState {
  round_type: RoundType;
  previous_round_type: string; // round type before this one; "" on first round
  elapsed_secs: number;
  total_secs: number;
  is_running: boolean;
  is_paused: boolean;
  work_round_number: number; // current work round (1-based)
  work_rounds_total: number; // total work rounds before long break
  session_work_count: number; // monotonic focus round count since last reset
}

export type TimerStyle = 'ring' | 'flip' | 'nixie' | 'hourglass';
export type WidgetStyle = 'clock' | 'progress-ring' | 'progress-pie';
export type StartMode = 'normal' | 'tray' | 'widget';

/** Mirrors Rust `Settings` struct returned by `settings_get`. */
export interface Settings {
  time_work_secs: number;
  time_short_break_secs: number;
  time_long_break_secs: number;
  long_break_interval: number;
  short_breaks_enabled: boolean;
  long_breaks_enabled: boolean;
  auto_start_work: boolean;
  auto_start_break: boolean;
  tray_icon_enabled: boolean;
  min_to_tray: boolean;
  min_to_tray_on_close: boolean;
  notifications_enabled: boolean;
  always_on_top: boolean;
  break_always_on_top: boolean;
  volume: number; // 0.0–1.0
  tick_sounds_during_work: boolean;
  tick_sounds_during_break: boolean;
  shortcut_toggle: string;
  shortcut_reset: string;
  shortcut_skip: string;
  shortcut_restart: string;
  websocket_enabled: boolean;
  websocket_port: number;
  theme_mode: string; // 'auto' | 'light' | 'dark'
  theme_light: string;
  theme_dark: string;
  acrylic_transparency: number; // integer 0–100
  dial_countdown: boolean;
  timer_style: TimerStyle;
  widget_style: WidgetStyle;
  widget_scale: number;
  start_mode: StartMode;
  language: string; // 'auto' | 'en' | 'es' | 'fr' | 'de' | 'ja'
  verbose_logging: boolean;
  check_for_updates: boolean;
  global_shortcuts_enabled: boolean;
  local_shortcut_toggle: string;
  local_shortcut_reset: string;
  local_shortcut_skip: string;
  local_shortcut_volume_down: string;
  local_shortcut_volume_up: string;
  local_shortcut_mute: string;
  local_shortcut_fullscreen: string;
}

/** Returned by `check_update` — describes an available update. */
export interface UpdateInfo {
  version: string;
  body: string | null;
  date: string | null;
}

export type CueKey = 'work_alert' | 'short_break_alert' | 'long_break_alert';
export type AudioPreset = 'classic' | 'soft-bell' | 'marimba' | 'droplet' | 'custom';

/** Saved filenames and active presets returned by `audio_get_custom_info`. */
export interface CustomAudioInfo {
  work_alert: string | null;
  short_break_alert: string | null;
  long_break_alert: string | null;
  presets: Record<CueKey, AudioPreset>;
}

/** Mirrors Rust `Theme` struct. Color keys include the `--` CSS var prefix. */
export interface Theme {
  name: string;
  colors: Record<string, string>; // keys like "--color-background", "--color-focus-round"
  is_custom: boolean;
}

// ---------------------------------------------------------------------------
// Stats types — mirror Rust structs in commands.rs / queries.rs
// ---------------------------------------------------------------------------

export interface DailyStats {
  rounds: number;
  focus_mins: number;
  completion_rate: number | null; // null when no sessions started today
  by_hour: number[]; // 24 entries, index = hour of day
}

export interface DayStat {
  date: string; // "YYYY-MM-DD"
  rounds: number;
}

export interface HeatmapEntry {
  date: string; // "YYYY-MM-DD"
  count: number;
}

export interface StreakInfo {
  current: number;
  longest: number;
}

/** Returned by stats_get_detailed — Today + This Week + streak in one call. */
export interface DetailedStats {
  today: DailyStats;
  week: DayStat[];
  streak: StreakInfo;
}

/** Returned by stats_get_heatmap — heatmap entries + lifetime totals. */
export interface HeatmapStats {
  entries: HeatmapEntry[];
  total_rounds: number;
  total_hours: number;
  longest_streak: number;
}
// Money is always an integer number of CNY fen, within Number.MAX_SAFE_INTEGER.
export interface WalletSummary {
  rate_minor_per_hour: number | null;
  balance_minor: number;
  income_minor: number;
  today_income_minor: number;
  expense_minor: number;
}

export interface WalletDailyIncome {
  date: string;
  income_minor: number;
}

export interface WalletIncomeHistory {
  as_of_local_date: string;
  previous_income_minor: number;
  days: WalletDailyIncome[];
}

export interface WalletLedgerEntry {
  id: number;
  source_session_id: number | null;
  kind: 'income' | 'expense';
  amount_minor: number;
  created_at: number;
  note: string;
  duration_secs: number | null;
  rate_minor_per_hour: number | null;
  started_at: number | null;
}

export interface WalletLedgerPage {
  entries: WalletLedgerEntry[];
  has_more: boolean;
}

export interface ExportSummary {
  sessions_count: number;
  ledger_count: number;
}

// ---------------------------------------------------------------------------
// Review analytics types — mirror Rust structs in db/review.rs
// ---------------------------------------------------------------------------

export interface TimeBucket {
  focus_secs: number;
  rounds: number;
}

export interface TimeBuckets {
  morning: TimeBucket;
  afternoon: TimeBucket;
  evening: TimeBucket;
  late_night: TimeBucket;
}

export interface PeakWindow {
  start_hour: number;
  end_hour: number;
  focus_secs: number;
  rounds: number;
}

export interface DailyReview {
  date: string;
  is_today: boolean;
  completed_rounds: number;
  started_rounds: number;
  interrupted_rounds: number;
  focus_secs: number;
  completion_rate: number | null;
  income_minor: number;
  expense_minor: number;
  first_start_time: string | null;
  last_end_time: string | null;
  longest_chain_rounds: number;
  peak_window: PeakWindow | null;
  time_buckets: TimeBuckets;
  prev_day_focus_secs: number;
  prev_day_rounds: number;
  baseline_7d_avg_focus_secs: number;
  by_hour_secs: number[];
  by_hour_rounds: number[];
}

export interface WeeklyReviewDay {
  date: string;
  rounds: number;
  focus_secs: number;
  income_minor: number;
  completion_rate: number | null;
}

export interface WeeklyReview {
  week_label: string;
  start_date: string;
  end_date: string;
  is_current_week: boolean;
  completed_rounds: number;
  started_rounds: number;
  interrupted_rounds: number;
  focus_secs: number;
  active_days: number;
  avg_active_day_focus_secs: number;
  completion_rate: number | null;
  income_minor: number;
  expense_minor: number;
  net_minor: number;
  prev_week_focus_secs: number;
  prev_week_rounds: number;
  prev_week_income_minor: number;
  days: WeeklyReviewDay[];
  best_day: WeeklyReviewDay | null;
  peak_window: PeakWindow | null;
  time_buckets: TimeBuckets;
}
