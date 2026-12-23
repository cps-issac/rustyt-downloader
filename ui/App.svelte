<script lang="ts">
  import { listen } from '@tauri-apps/api/event';
  import { CornerDownLeft, Link, ListX, Pause, Play, Search, X } from '@lucide/svelte';
  import { onMount } from 'svelte';
  import { flip } from 'svelte/animate';
  import Button from './Button.svelte';
  import Chooser from './Chooser.svelte';
  import { api, folderName, hasPlaylist, links } from './lib';
  import type { Choice, Item, Media, Preview, Start } from './lib';
  import Row from './Row.svelte';
  import Separator from './Separator.svelte';
  import SettingsPanel from './SettingsPanel.svelte';
  import Sheet from './Sheet.svelte';
  import Sidebar from './Sidebar.svelte';

  let app = $state<Start | null>(null);
  let items = $state<Item[]>([]);
  let link = $state('');
  /** The link in the chooser; its preview is null until it has been read. */
  let current = $state<{ link: string; preview: Preview | null } | null>(null);
  let problem = $state('');
  let settingsOpen = $state(false);
  let removing = $state<Item | null>(null);
  let separating = $state<Item | null>(null);
  let view = $state('all');
  let filter = $state('');
  let field = $state<HTMLInputElement>();

  const mac = $derived(app?.platform === 'macos');
  const reveal = $derived(mac ? 'Show in Finder' : 'Show in folder');
  const bin = $derived(app?.platform === 'windows' ? 'Recycle Bin' : 'Trash');
  const heading = $derived(
    view.startsWith('folder:') ? folderName(view.slice(7)) : { all: 'All downloads', running: 'In progress', video: 'Video', audio: 'Audio', stems: 'Separated' }[view],
  );
  const inView = $derived(
    items.filter((i) => view === 'all' || (view === 'running' ? i.status !== 'done' : i.choice.kind === view || view === `folder:${i.folder}`)),
  );
  const shown = $derived.by(() => {
    const words = filter.toLowerCase().split(/\s+/);
    return inView
      .filter((i) => words.every((w) => `${i.media.title} ${i.media.channel} ${i.choice.label}`.toLowerCase().includes(w)))
      // Unfinished first in the order they run, then the newest files.
      .sort((a, b) => Number(a.status === 'done') - Number(b.status === 'done')
        || (a.status === 'done' ? (b.finished_at ?? 0) - (a.finished_at ?? 0) || b.id - a.id : a.id - b.id));
  });
  const open = $derived(inView.filter((i) => i.status !== 'done'));
  const pausable = $derived(open.some((i) => ['waiting', 'starting', 'downloading', 'separating'].includes(i.status)));
  const smooth = matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : 200;

  // A folder's view disappears with its last item.
  $effect(() => {
    if ((view.startsWith('folder:') || view === 'stems') && !inView.length) view = 'all';
  });

  onMount(() => {
    type Change = { type: 'item'; item: Item } | { type: 'removed'; id: number };
    // Listen first, so nothing that happens in between is missed.
    const early: Change[] = [];
    const apply = (c: Change) => {
      if (c.type === 'removed') {
        items = items.filter((i) => i.id !== c.id);
        return;
      }
      const at = items.findIndex((i) => i.id === c.item.id);
      if (at < 0) items.push(c.item);
      else items[at] = c.item;
    };
    const stop = listen<Change[]>('queue', (e) => {
      if (app) e.payload.forEach(apply);
      else early.push(...e.payload);
      api.seen();
    });
    stop.then(async () => {
      const first = await api.start();
      items = first.items;
      app = first;
      early.forEach(apply);
      field?.focus();
    }).catch((e) => (problem = String(e)));
    return () => stop.then((f) => f());
  });

  function act(p: Promise<unknown>) {
    problem = '';
    p.catch((e) => (problem = String(e)));
  }

  async function lookUp(text: string, wholePlaylist = false) {
    const found = links(text);
    problem = '';
    if (!found.length) {
      if (text.trim()) problem = 'That is not a link.';
      return;
    }
    link = '';
    settingsOpen = false;
    if (found.length > 1 && app) {
      if (current && !current.preview) act(api.stopLookup());
      const entries = found.map((url): Media => ({ url, title: null, channel: null, thumbnail: null, duration: null }));
      const { options, audio } = app;
      current = { link: '', preview: { kind: 'playlist', title: `${found.length} links`, channel: null, entries, options, audio, loose: true } };
      return;
    }
    current = { link: found[0], preview: null };
    try {
      const preview = await api.lookUp(found[0], wholePlaylist);
      // Nothing came back: it was closed, or a newer link took over.
      if (preview) current = { link: found[0], preview };
    } catch (e) {
      current = null;
      link = found[0];
      problem = String(e);
    }
  }

  function close() {
    if (current && !current.preview) act(api.stopLookup());
    current = null;
  }

  function download(media: Media[], choice: Choice, folder: string | null, playlist: string | null) {
    act(api.download(media, choice, folder, playlist));
    current = null;
    if (view !== 'all' && view !== 'running') view = 'all';
    filter = '';
  }

  function remove(trash: boolean) {
    if (removing) act(api.remove([removing.id], trash));
    removing = null;
  }

  function paste(e: ClipboardEvent) {
    const text = e.clipboardData?.getData('text') ?? '';
    const typing = e.target instanceof HTMLInputElement && e.target.type === 'text' && e.target !== field;
    if (typing || !links(text).length) return;
    e.preventDefault();
    lookUp(text);
  }

  function drop(e: DragEvent) {
    e.preventDefault();
    const text = e.dataTransfer?.getData('text/uri-list') || e.dataTransfer?.getData('text/plain') || '';
    if (text) lookUp(text);
  }
</script>

<svelte:window onpaste={paste} ondrop={drop} ondragover={(e) => e.preventDefault()} oncontextmenu={(e) => {
  if (!(e.target instanceof HTMLInputElement)) e.preventDefault();
}} />

{#if app}
  <div class="app">
    <Sidebar {items} {view} {mac} {reveal} onview={(v) => { view = v; filter = ''; }} onfolder={(p) => act(api.openFolder(p))} onsettings={() => (settingsOpen = true)} />
    <main>
      <header data-tauri-drag-region>
        <form class="field" onsubmit={(e) => { e.preventDefault(); lookUp(link); }}>
          <Link />
          <input bind:this={field} bind:value={link} type="text" placeholder="Paste a link" aria-label="Link to a video, song or playlist" spellcheck="false" autocomplete="off" />
          {#if link.trim()}<Button look="quiet" label="Open link" type="submit"><CornerDownLeft /></Button>{/if}
        </form>
      </header>

      {#if problem}
        <div class="problem" role="alert">
          <p class="select">{problem}</p>
          <Button look="quiet" label="Dismiss" onclick={() => (problem = '')}><X /></Button>
        </div>
      {/if}

      <div class="head">
        <h1 class="cut">{heading}</h1>
        {#if open.length > 1}
          {#if pausable}<Button look="quiet" onclick={() => act(api.pause(null))}><Pause />Pause all</Button>
          {:else if open.some((i) => i.status === 'paused')}<Button look="quiet" onclick={() => act(api.resume(null))}><Play />Continue all</Button>{/if}
        {/if}
        {#if inView.length > 8}
          <label class="field search"><Search /><input type="text" bind:value={filter} placeholder="Search" aria-label="Search downloads" /></label>
        {/if}
      </div>

      {#if shown.length}
        <ul class="list">
          {#each shown as item (item.id)}
            <div animate:flip={{ duration: smooth }}><Row {item} {reveal} {act} onremove={() => (removing = item)} onseparate={() => (separating = item)} /></div>
          {/each}
        </ul>
      {:else}
        <div class="empty soft">
          {#if filter}<ListX /><p>No match</p>{:else}<Link /><p>{view === 'running' ? 'Nothing in progress' : 'No downloads yet'}</p>{/if}
        </div>
      {/if}
    </main>
  </div>

  {#if current}
    <Chooser
      preview={current.preview} link={current.link} usualFolder={app.settings.folder}
      morePlaylist={current.preview?.kind === 'video' && hasPlaylist(current.link)}
      onplaylist={() => current && lookUp(current.link, true)} onclose={close} ondownload={download}
    />
  {/if}

  {#if settingsOpen}
    <SettingsPanel {app} onsettings={(s) => app && (app.settings = s)} onengine={(v) => app && (app.engine = v)} onclose={() => (settingsOpen = false)} />
  {/if}

  {#if separating}
    {const item = $derived(separating)}
    <Separator {item} onclose={() => (separating = null)} onseparate={(model, stems, format) => { act(api.separate(item.id, model, stems, format)); separating = null; }} />
  {/if}

  {#if removing}
    <Sheet title={removing.choice.kind === 'stems' ? 'Remove stems' : 'Remove download'} small onclose={() => (removing = null)}>
      <p class="select">{removing.media.title}</p>
      <p class="soft">{removing.choice.label}</p>
      {#snippet footer()}
        <Button onclick={() => remove(false)}>Remove from list</Button>
        <Button look="main" onclick={() => remove(true)}>Move to {bin}</Button>
      {/snippet}
    </Sheet>
  {/if}
{/if}

<style>
  .app { height: 100%; display: flex; }
  main { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  header { flex: none; display: flex; align-items: center; height: var(--bar); padding: 0 var(--space-4); }
  .field { flex: 1; display: flex; align-items: center; gap: var(--space-2); height: var(--control-large); padding: 0 var(--space-1) 0 var(--space-3); border: 1px solid var(--line-strong); border-radius: var(--radius-control); color: var(--text-soft); background: var(--surface-raised); }
  .field:focus-within { border-color: var(--accent); }
  .field input { flex: 1; min-width: 0; height: 100%; border: 0; background: none; color: var(--text); outline: none; }
  .field input::placeholder { color: var(--text-soft); opacity: 1; }
  .search { flex: none; height: var(--control); }

  .problem { display: flex; align-items: center; gap: var(--space-2); margin: 0 var(--space-4); padding: var(--space-1) var(--space-1) var(--space-1) var(--space-3); border-radius: var(--radius-control); background: var(--accent-soft); }
  .problem p { flex: 1; }

  .head { flex: none; display: flex; align-items: center; gap: var(--space-2); min-height: var(--control); padding: 0 var(--space-4) 0 var(--space-6); margin: var(--space-2) 0; }
  h1 { flex: 1; min-width: 0; font-size: var(--text-l); }
  .list { flex: 1; overflow-y: auto; padding: 0 var(--space-4) var(--space-4); }
  .empty { flex: 1; display: grid; place-content: center; justify-items: center; gap: var(--space-2); padding-bottom: var(--bar); }
</style>
