<!-- One download, from waiting to finished, always in the same columns. -->
<script lang="ts">
  import { ArrowDown, AudioLines, Check, Folder, FolderSearch, MicVocal, Pause, Play, RotateCw, Trash2, X } from '@lucide/svelte';
  import Button from './Button.svelte';
  import { api, bytes, clock, folderName, timeLeft } from './lib';
  import type { Item } from './lib';
  import Ring from './Ring.svelte';
  import Thumb from './Thumb.svelte';

  type Props = { item: Item; reveal: string; act: (p: Promise<unknown>) => void; onremove: () => void; onseparate: () => void };
  let { item, reveal, act, onremove, onseparate }: Props = $props();

  const title = $derived(item.media.title ?? item.media.url);
  const done = $derived(item.status === 'done');
  const stems = $derived(item.choice.kind === 'stems' ? item.choice.stems : null);
  const audio = $derived(item.choice.kind !== 'video');
  // Once saved, say what "original" turned out to be.
  const format = $derived.by(() => {
    const ext = item.choice.kind === 'audio' && item.choice.format === 'original' ? item.file?.split('.').at(-1) : null;
    return ext ? (ext === 'opus' ? 'Opus' : ext.toUpperCase()) : item.choice.label;
  });
  const percent = $derived(Math.floor(item.fraction * 100));
  const size = $derived(item.size ?? item.live.total);

  // Say that it worked for a moment before turning into a normal row.
  let fresh = $state(false);
  let before: Item['status'] | undefined;
  $effect(() => {
    const now = item.status;
    if (now === 'done' && before && before !== 'done') {
      fresh = true;
      setTimeout(() => (fresh = false), 2500);
    }
    before = now;
  });

  const detail = $derived.by(() => {
    const { downloaded, speed, eta } = item.live;
    switch (item.status) {
      case 'waiting': return percent && !stems ? `Waiting to continue at ${percent}%` : 'Waiting';
      case 'starting': return stems ? 'Getting ready' : 'Starting';
      case 'separating': return [`Separating, ${percent}%`, eta != null ? timeLeft(eta) : null].filter(Boolean).join(', ');
      case 'paused': return stems ? 'Paused' : `Paused at ${percent}%`;
      case 'finishing': return audio ? `Making the ${item.choice.label} file` : 'Joining picture and sound';
      case 'failed': return item.error ?? 'Failed';
      case 'done': return stems ? { two: 'Vocals, instrumental', four: 'Vocals, drums, bass, other' }[stems] : [item.media.channel, item.media.duration ? clock(item.media.duration) : null].filter(Boolean).join(', ');
      case 'downloading':
        return [stems ? `Getting the model, ${percent}%` : `${percent}%`, item.live.total ? null : bytes(downloaded), speed ? `${bytes(speed)}/s` : null, eta != null ? timeLeft(eta) : null]
          .filter(Boolean).join(', ');
    }
  });
</script>

<li class={{ done }} ondblclick={() => done && act(api.open(item.id, false))}>
  <button class="thumb" disabled={!done} onclick={() => act(api.open(item.id, false))} aria-label={done ? `${stems ? 'Open' : 'Play'} ${title}` : title}>
    <Thumb src={item.media.thumbnail} {audio} />
    {#if done}<span class="play">{#if stems}<FolderSearch />{:else}<Play fill="currentColor" />{/if}</span>{/if}
  </button>
  <div class="text">
    <h3 class="cut" {title}>{title}</h3>
    <p class={['numbers', item.status === 'failed' ? 'error select' : 'soft cut']}>{detail}</p>
  </div>
  <span class="format cut">{format}</span>
  <span class="size soft numbers">{size ? bytes(size) : ''}</span>
  <button class="folder soft" onclick={() => act(done ? api.open(item.id, true) : api.openFolder(item.folder))} title={item.folder}>
    <Folder /><span class="cut">{folderName(item.folder)}</span>
  </button>
  <div class="actions">
    {#if fresh}
      <Ring fraction={1} tone="success"><Check /></Ring>
    {:else if done}
      {#if !stems}<Button look="quiet" label="Separate vocals" onclick={onseparate}><MicVocal /></Button>{/if}
      <Button look="quiet" label={reveal} onclick={() => act(api.open(item.id, true))}><FolderSearch /></Button>
      <Button look="quiet" label="Remove" onclick={onremove}><Trash2 /></Button>
    {:else}
      {#if item.status === 'finishing'}
        <Ring />
      {:else if item.status === 'failed'}
        <button class="control" aria-label="Try again" title="Try again" onclick={() => act(api.resume(item.id))}><Ring fraction={0} tone="danger"><RotateCw /></Ring></button>
      {:else if item.status === 'paused'}
        <button class="control" aria-label="Continue" title="Continue" onclick={() => act(api.resume(item.id))}><Ring fraction={item.fraction} tone="soft"><Play /></Ring></button>
      {:else}
        <button class="control" aria-label="Pause" title="Pause" onclick={() => act(api.pause(item.id))}>
          <Ring fraction={item.status === 'starting' ? null : item.fraction}>
            <span class="now">{#if item.status === 'separating'}<AudioLines />{:else}<ArrowDown />{/if}</span><span class="then"><Pause /></span>
          </Ring>
        </button>
      {/if}
      <Button look="quiet" label="Cancel" onclick={() => act(api.remove([item.id], false))}><X /></Button>
    {/if}
  </div>
</li>

<style>
  li {
    display: grid;
    grid-template-columns: var(--thumb) minmax(0, 1fr) var(--col-format) var(--col-size) var(--col-folder) var(--col-actions);
    align-items: center;
    column-gap: var(--space-3);
    padding: var(--space-2);
    border-radius: var(--radius-control);
  }
  li:hover { background: var(--fill-hover); }
  .thumb { position: relative; display: block; border-radius: var(--radius-control); }
  .play { position: absolute; inset: 0; display: grid; place-items: center; border-radius: var(--radius-control); background: var(--scrim); color: var(--on-accent); opacity: 0; transition: opacity var(--quick); }
  .thumb:is(:hover, :focus-visible) .play { opacity: 1; }
  .text { min-width: 0; }
  .error { color: var(--text-danger); }
  .size { text-align: right; }
  .folder { display: flex; align-items: center; gap: var(--space-2); min-width: 0; height: var(--control); padding: 0 var(--space-2); border-radius: var(--radius-control); }
  .folder:hover { background: var(--fill-hover); color: var(--text); }
  .actions { display: flex; justify-content: flex-end; gap: var(--space-1); }
  .control { display: inline-grid; border-radius: var(--radius-round); }
  .control:hover { background: var(--fill-hover); }
  .now, .then { display: grid; }
  .then, .control:is(:hover, :focus-visible) .now { display: none; }
  .control:is(:hover, :focus-visible) .then { display: grid; }
  @media (max-width: 900px) {
    li { grid-template-columns: var(--thumb) minmax(0, 1fr) var(--col-format) var(--col-actions); }
    .folder, .size { display: none; }
  }
</style>
