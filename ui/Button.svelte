<!-- Every button in the app. -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';

  type Props = HTMLButtonAttributes & {
    look?: 'main' | 'plain' | 'quiet';
    /** For buttons with only an icon: the name, also shown as a tooltip. */
    label?: string;
    children: Snippet;
  };
  let { look = 'plain', label, children, ...rest }: Props = $props();
</script>

<button type="button" class={[look, { square: label }]} aria-label={label} title={label} {...rest}>{@render children()}</button>

<style>
  button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--space-2);
    height: var(--control);
    padding: 0 var(--space-3);
    border-radius: var(--radius-control);
    font-weight: var(--strong);
    white-space: nowrap;
    transition: background var(--quick);
  }
  .main { background: var(--accent); color: var(--on-accent); }
  .main:hover { background: var(--accent-hover); }
  .plain { background: var(--fill-hover); }
  .plain:hover { background: var(--fill-pressed); }
  .quiet { color: var(--text-soft); }
  .quiet:hover { background: var(--fill-hover); color: var(--text); }
  .square { width: var(--control); padding: 0; }
  button:disabled { opacity: 0.45; pointer-events: none; }
</style>
