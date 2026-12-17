<script lang="ts">
  import { onDestroy, tick, untrack } from 'svelte';
  import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
  import { error as logError } from '@tauri-apps/plugin-log';
  import { desktopWidgetReady, openWidgetMenu, restoreMainWindow, timerToggle } from '$lib/ipc';
  import { isWindows } from '$lib/utils/platform';
  import type { TimerState, TimerStyle, WidgetStyle } from '$lib/types';
  import * as m from '$paraglide/messages.js';
  import TimerDisplay from './TimerDisplay.svelte';
  import ProgressWidgetFace from './ProgressWidgetFace.svelte';

  let {
    snapshot,
    round,
    styleName,
    widgetStyle,
    countdown,
    ready,
  }: {
    snapshot: TimerState;
    round: string;
    styleName: TimerStyle;
    widgetStyle: WidgetStyle;
    countdown: boolean;
    ready: boolean;
  } = $props();

  const compact = $derived(widgetStyle !== 'clock');
  const clockStyle = $derived(styleName === 'flip' || styleName === 'nixie' ? styleName : null);
  const canShow = $derived(compact || clockStyle !== null);
  const fraction = $derived(
    snapshot.total_secs > 0 ? snapshot.elapsed_secs / snapshot.total_secs : 0
  );
  const remainingText = $derived.by(() => {
    const rem = Math.max(0, snapshot.total_secs - snapshot.elapsed_secs);
    const mins = Math.floor(rem / 60);
    const secs = rem % 60;
    return `${String(mins).padStart(2, '0')}:${String(secs).padStart(2, '0')}`;
  });
  const widgetTooltip = $derived(
    compact ? m.widget_progress_tooltip({ remaining: remainingText }) : m.widget_clock_tooltip()
  );
  let announcing = false;
  let restoring = $state(false);
  let restoreFailed = $state(false);
  let dragCleanup: (() => void) | null = null;

  $effect(() => {
    if (!ready) return;
    if (!canShow) {
      untrack(() => void restore());
      return;
    }
    if (!announcing) {
      announcing = true;
      void announceReady();
    }
  });

  async function announceReady() {
    try {
      await tick();
      await document.fonts.ready;
      if (!canShow) {
        announcing = false;
        return;
      }
      await desktopWidgetReady();
    } catch (error) {
      void logError(`[widget] could not show desktop timer: ${error}`).catch(() => {});
      await restore();
    }
  }

  async function restore(event?: MouseEvent) {
    if (restoring) return;
    restoring = true;
    restoreFailed = false;
    try {
      const clickPoint: [number, number] | undefined =
        event && event.detail > 0 ? [event.clientX, event.clientY] : undefined;
      await restoreMainWindow(clickPoint);
    } catch (error) {
      restoreFailed = true;
      void logError(`[widget] could not restore the main window: ${error}`).catch(() => {});
    } finally {
      restoring = false;
    }
  }

  onDestroy(() => {
    dragCleanup?.();
  });

  function isButtonTarget(target: EventTarget | null): boolean {
    return target instanceof Element && target.closest('button') !== null;
  }

  function startDragging(event: MouseEvent) {
    if (event.button !== 0 || isButtonTarget(event.target)) return;
    dragCleanup?.();
    const startX = event.screenX;
    const startY = event.screenY;

    const cleanup = () => {
      window.removeEventListener('mousemove', onMove);
      window.removeEventListener('mouseup', onUp);
      if (dragCleanup === cleanup) dragCleanup = null;
    };
    const onMove = (moveEvent: MouseEvent) => {
      if (Math.hypot(moveEvent.screenX - startX, moveEvent.screenY - startY) < 4) return;
      cleanup();
      void getCurrentWebviewWindow()
        .startDragging()
        .catch((error) => {
          void logError(`[widget] could not move desktop timer: ${error}`).catch(() => {});
        });
    };
    const onUp = () => cleanup();

    dragCleanup = cleanup;
    window.addEventListener('mousemove', onMove);
    window.addEventListener('mouseup', onUp);
  }

  function handleDoubleClick(event: MouseEvent) {
    if (isButtonTarget(event.target)) return;
    dragCleanup?.();
    void timerToggle().catch((error) => {
      void logError(`[widget] could not toggle timer: ${error}`).catch(() => {});
    });
  }

  function showMenu(event: MouseEvent) {
    if (!isWindows) return;
    event.preventDefault();
    void openWidgetMenu([event.clientX, event.clientY]).catch((error) => {
      void logError(`[widget] could not open timer menu: ${error}`).catch(() => {});
    });
  }
</script>

<div
  class="desktop-widget"
  class:compact
  style="--round-color:var(--color-{round}); --round-ink:var(--color-on-{round})"
  title={widgetTooltip}
  role="presentation"
  onmousedown={startDragging}
  ondblclick={handleDoubleClick}
  oncontextmenu={showMenu}
>
  {#if widgetStyle !== 'clock'}
    <div class="progress-reading">
      <ProgressWidgetFace styleName={widgetStyle} {fraction} />
    </div>
  {:else if clockStyle}
    <TimerDisplay state={snapshot} styleName={clockStyle} {countdown} widget />
  {/if}
  <button
    class="restore"
    class:failed={restoreFailed}
    aria-label={m.widget_restore()}
    title={restoreFailed ? m.widget_restore_failed() : m.widget_restore()}
    aria-disabled={restoring}
    onclick={restore}
  >
    <svg
      width="16"
      height="16"
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      stroke-width="1.4"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
    >
      <path d="M9 2h5v5m0-5L8 8" />
      <path d="M6 3H3a1 1 0 0 0-1 1v9a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-3" />
    </svg>
  </button>
  {#if restoreFailed}
    <span class={compact ? 'sr-only' : 'error'} role="status">{m.widget_restore_failed()}</span>
  {/if}
</div>

<style>
  .desktop-widget {
    position: relative;
    width: 100%;
    height: 100%;
    display: grid;
    grid-template-columns: 1fr 32px;
    grid-template-rows: minmax(0, 1fr) 32px;
    column-gap: 8px;
    align-items: center;
    padding: 4px 9px;
    cursor: grab;
  }
  .desktop-widget:active {
    cursor: grabbing;
  }
  .compact {
    container-type: size;
    grid-template-columns: minmax(0, 1fr) 18%;
    grid-template-rows: 1fr;
    gap: 0;
    padding: 0;
    background: transparent;
  }
  .progress-reading {
    --progress-font: 44cqh;
    display: flex;
    justify-content: center;
    filter: drop-shadow(0 1px 1px var(--color-background));
    pointer-events: none;
  }
  .restore {
    grid-column: 2;
    grid-row: 2;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    padding: 0;
    border: 1px solid var(--control-border);
    border-radius: var(--radius-control);
    background: var(--color-background);
    color: var(--color-foreground);
    box-shadow: 0 0 0 1px #201f1e80;
    cursor: pointer;
  }
  .restore:hover,
  .restore:focus-visible {
    background: var(--color-foreground);
    color: var(--color-background);
  }
  .compact .restore {
    grid-row: 1;
    width: 100%;
    height: 64cqh;
    border: 0;
    border-radius: 4px;
    background: transparent;
    color: var(--round-color);
    box-shadow: none;
    opacity: 0.48;
  }
  .compact:hover .restore,
  .compact:focus-within .restore,
  .compact .restore.failed {
    opacity: 1;
  }
  .compact .restore svg {
    width: 32cqh;
    height: 32cqh;
  }
  .compact .restore:hover,
  .compact .restore:focus-visible {
    background: color-mix(in srgb, var(--round-color) 18%, transparent);
  }
  .compact .restore:focus-visible {
    outline: 1px solid currentColor;
    outline-offset: -1px;
  }
  .compact .restore.failed {
    color: var(--color-error);
  }
  .restore[aria-disabled='true'] {
    cursor: wait;
  }
  .error {
    position: absolute;
    inset-inline: 9px;
    top: 9px;
    padding: 5px 8px;
    border-radius: var(--radius-control);
    background: var(--color-background);
    color: var(--color-error);
    font-size: 12px;
    pointer-events: none;
  }
</style>
