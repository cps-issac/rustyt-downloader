<!-- Every dialog in the app: title, content that scrolls, and a footer. -->
<script lang="ts">
  import { X } from '@lucide/svelte';
  import type { Snippet } from 'svelte';
  import Button from './Button.svelte';

  type Props = { title: string; small?: boolean; onclose: () => void; /** The main action, also done by Enter. */ onenter?: () => void; children: Snippet; footer?: Snippet };
  let { title, small = false, onclose, onenter, children, footer }: Props = $props();
  let dialog: HTMLDialogElement;
  // Focus starts on the sheet itself, not on its close button.
  $effect(() => dialog.showModal());
  function key(e: KeyboardEvent) {
    if (e.key !== 'Enter' || e.target instanceof HTMLButtonElement || !onenter) return;
    e.preventDefault();
    onenter();
  }
</script>

<!-- svelte-ignore a11y_autofocus, a11y_no_noninteractive_element_interactions -->
<dialog bind:this={dialog} class={{ small }} {onclose} autofocus tabindex="-1" onkeydown={key} onclick={(e) => e.target === dialog && dialog.close()} aria-label={title}>
  <div class="inside">
    <header>
      <h2>{title}</h2>
      <Button look="quiet" label="Close" onclick={() => dialog.close()}><X /></Button>
    </header>
    <div class="content">{@render children()}</div>
    {#if footer}<footer>{@render footer()}</footer>{/if}
  </div>
</dialog>

<style>
  dialog {
    margin: auto;
    width: min(var(--sheet), 100% - var(--space-8));
    max-height: calc(100% - var(--space-8));
    border: 0;
    outline: none;
    border-radius: var(--radius-surface);
    background: var(--surface-raised);
    color: var(--text);
    box-shadow: var(--shadow-sheet);
    overflow: hidden;
    animation: rise var(--smooth);
  }
  dialog[open] { display: flex; }
  dialog.small { width: min(var(--sheet-small), 100% - var(--space-8)); }
  dialog::backdrop { background: var(--scrim); }
  @keyframes rise { from { opacity: 0; transform: translateY(var(--space-2)); } }
  .inside { flex: 1; min-width: 0; min-height: 0; display: flex; flex-direction: column; }
  header { display: flex; align-items: center; justify-content: space-between; padding: var(--space-3) var(--space-3) var(--space-2) var(--space-5); }
  h2 { font-size: var(--text-l); }
  .content { flex: 1; min-height: 0; overflow-y: auto; padding: var(--space-2) var(--space-5) var(--space-5); }
  footer { display: flex; align-items: center; justify-content: flex-end; gap: var(--space-2); padding: var(--space-3) var(--space-5); border-top: 1px solid var(--line); }
</style>
