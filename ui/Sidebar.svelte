<script lang="ts">
  import { ArrowDownToLine, Film, MicVocal, Folder, FolderSearch, Library, Music, Settings2 } from '@lucide/svelte';
  import type { Component } from 'svelte';
  import Button from './Button.svelte';
  import { folderName } from './lib';
  import type { Item } from './lib';

  type Props = {
    items: Item[];
    view: string;
    mac: boolean;
    reveal: string;
    onview: (view: string) => void;
    onfolder: (path: string) => void;
    onsettings: () => void;
  };
  let { items, view, mac, reveal, onview, onfolder, onsettings }: Props = $props();

  const running = $derived(items.filter((i) => i.status !== 'done').length);
  const folders = $derived([...new Set(items.map((i) => i.folder))].sort((a, b) => folderName(a).localeCompare(folderName(b))));
</script>

{#snippet entry(id: string, Icon: Component, name: string, count: number)}
  <button class={['entry', { on: view === id }]} aria-current={view === id ? 'page' : undefined} onclick={() => onview(id)} title={name}>
    <Icon /><span class="cut grow">{name}</span>
    {#if count}<span class="soft numbers">{count}</span>{/if}
  </button>
{/snippet}

<nav class={{ mac }} data-tauri-drag-region>
  {@render entry('all', Library, 'All downloads', items.length)}
  {@render entry('running', ArrowDownToLine, 'In progress', running)}
  {@render entry('video', Film, 'Video', items.filter((i) => i.choice.kind === 'video').length)}
  {@render entry('audio', Music, 'Audio', items.filter((i) => i.choice.kind === 'audio').length)}

  {#if items.some((i) => i.choice.kind === 'stems')}{@render entry('stems', MicVocal, 'Separated', items.filter((i) => i.choice.kind === 'stems').length)}{/if}

  {#if folders.length}
    <h2 class="soft">Folders</h2>
    <div class="folders">
      {#each folders as path (path)}
        <div class="folder">
          {@render entry(`folder:${path}`, Folder, folderName(path), 0)}
          <span class="open"><Button look="quiet" label={reveal} onclick={() => onfolder(path)}><FolderSearch /></Button></span>
        </div>
      {/each}
    </div>
  {/if}
  <span class="rest" data-tauri-drag-region></span>
  <button class="entry" onclick={onsettings}><Settings2 /><span class="grow">Settings</span></button>
</nav>

<style>
  nav { width: var(--side); flex: none; display: flex; flex-direction: column; gap: var(--space-1); padding: var(--space-3); background: var(--surface-side); border-right: 1px solid var(--line); min-height: 0; }
  .mac { padding-top: var(--traffic-lights); }
  .entry { display: flex; align-items: center; gap: var(--space-2); width: 100%; min-height: var(--control); padding: 0 var(--space-2); border-radius: var(--radius-control); text-align: left; }
  .entry:hover { background: var(--fill-hover); }
  .entry.on { background: var(--accent-soft); color: var(--text-accent); font-weight: var(--strong); }
  .grow { flex: 1; min-width: 0; }
  h2 { margin: var(--space-4) 0 0 var(--space-2); font-size: var(--text-s); }
  .folders { display: grid; grid-template-columns: minmax(0, 1fr); gap: var(--space-1); overflow-y: auto; min-height: 0; }
  .folder { position: relative; }
  .open { position: absolute; right: 0; top: 0; opacity: 0; }
  .folder:hover .open, .open:focus-within { opacity: 1; }
  .folder:hover .entry { padding-right: var(--control); }
  .rest { flex: 1; }
</style>
