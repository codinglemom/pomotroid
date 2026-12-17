<script lang="ts">
  import type { WidgetStyle } from '$lib/types';
  import * as m from '$paraglide/messages.js';

  let { styleName, fraction }: { styleName: Exclude<WidgetStyle, 'clock'>; fraction: number } =
    $props();

  const progress = $derived(Math.min(1, Math.max(0, fraction)));
  const percent = $derived(progress === 1 ? 100 : Math.min(99, Math.round(progress * 100)));
</script>

<span
  class="progress-face"
  role="progressbar"
  aria-label={m.widget_progress_label()}
  aria-valuenow={percent}
>
  <span
    class="chart"
    class:ring={styleName === 'progress-ring'}
    style:--progress={`${progress * 100}%`}
    aria-hidden="true"
  ></span>
  <span class="value" aria-hidden="true">{percent}<small>%</small></span>
</span>

<style>
  .progress-face {
    display: inline-flex;
    align-items: center;
    gap: 0.26em;
    white-space: nowrap;
    color: var(--round-color, var(--color-focus-round));
    font-family: 'Mona Sans Mono', monospace;
    font-size: var(--progress-font, 18px);
    font-weight: 600;
    line-height: 1;
    font-variant-numeric: tabular-nums;
  }

  .chart {
    flex: none;
    width: 1.48em;
    height: 1.48em;
    border-radius: 50%;
    background: conic-gradient(
      currentColor var(--progress),
      color-mix(in srgb, currentColor 24%, transparent) 0
    );
  }

  .ring {
    mask-image: radial-gradient(circle closest-side, transparent 68%, black 72%);
  }

  small {
    font-size: 0.66em;
    margin-inline-start: 0.06em;
  }
</style>
