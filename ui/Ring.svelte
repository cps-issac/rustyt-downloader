<!-- The one sign for work in progress. Open and turning while the length is
     unknown, filling clockwise when it is known. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  type Props = { fraction?: number | null; tone?: 'accent' | 'soft' | 'danger' | 'success'; children?: Snippet };
  let { fraction = null, tone = 'accent', children }: Props = $props();
</script>

<span class={['ring', tone, { turning: fraction === null }]}>
  <svg viewBox="0 0 32 32" aria-hidden="true">
    <circle class="track" cx="16" cy="16" r="13.5" />
    <circle class="arc" cx="16" cy="16" r="13.5" pathLength="100" stroke-dasharray="100" stroke-dashoffset={100 - (fraction ?? 0.28) * 100} />
  </svg>
  {#if children}<span class="inside">{@render children()}</span>{/if}
</span>

<style>
  .ring { position: relative; display: block; width: var(--control); height: var(--control); flex: none; }
  svg { display: block; width: 100%; height: 100%; transform: rotate(-90deg); }
  circle { fill: none; stroke-width: var(--ring-stroke); }
  .track { stroke: var(--line-strong); }
  .arc { stroke: currentColor; stroke-linecap: round; transition: stroke-dashoffset var(--smooth); }
  .turning svg { animation: turn var(--turn); }
  @keyframes turn { from { transform: rotate(-90deg); } to { transform: rotate(270deg); } }
  .inside { position: absolute; inset: 0; display: grid; place-items: center; }
  .accent { color: var(--accent); }
  .soft { color: var(--text-soft); }
  .danger { color: var(--text-danger); }
  .success { color: var(--success); }
</style>
