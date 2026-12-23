<!-- What a link leads to, and how to save it. -->
<script lang="ts">
  import { ChevronDown, ChevronRight, Folder, Film, Music } from '@lucide/svelte';
  import Button from './Button.svelte';
  import { api, bytes, choiceKey, clock, folderName, lastKind, preferred, remember } from './lib';
  import type { AudioOption, Choice, Kind, Media, Preview, Sound, VideoOption } from './lib';
  import Ring from './Ring.svelte';
  import Sheet from './Sheet.svelte';
  import Thumb from './Thumb.svelte';

  type Props = {
    /** Null while the link is being looked up. */
    preview: Preview | null;
    link: string;
    usualFolder: string;
    morePlaylist: boolean;
    onplaylist: () => void;
    onclose: () => void;
    ondownload: (media: Media[], choice: Choice, folder: string | null, playlist: string | null) => void;
  };
  let { preview, link, usualFolder, morePlaylist, onplaylist, onclose, ondownload }: Props = $props();

  let kind = $state<Kind>(lastKind());
  let picked = $state<Record<Kind, string>>({ video: '', audio: '' });
  let selected = $state<boolean[]>([]);
  let listOpen = $state(false);
  let folder = $state<string | null>(null);

  $effect.pre(() => {
    if (!preview) return;
    if (!preview.options.length) kind = 'audio';
    else if (!preview.audio.length) kind = 'video';
    const key = (o?: { choice: Choice }) => (o ? choiceKey(o.choice) : '');
    picked = { video: key(preferred(preview.options, 'video')), audio: key(preferred(preview.audio, 'audio')) };
    selected = preview.kind === 'playlist' ? preview.entries.map(() => true) : [];
    listOpen = false;
  });

  const options = $derived<(VideoOption | AudioOption)[]>((kind === 'video' ? preview?.options : preview?.audio) ?? []);
  const choice = $derived(options.find((o) => choiceKey(o.choice) === picked[kind])?.choice);
  const count = $derived(selected.filter(Boolean).length);
  const largest = $derived(Math.max(0, ...options.map((o) => o.size ?? 0)));

  const GROUPS: { name: string; formats: Sound[] }[] = [
    { name: 'Full quality', formats: ['original', 'wav', 'flac'] },
    { name: 'Plays everywhere', formats: ['m4a', 'mp3320'] },
    { name: 'Smaller', formats: ['opus', 'mp3192', 'mp3128', 'opussmall'] },
  ];
  const groups = $derived(
    kind === 'video'
      ? [{ name: '', options }]
      : GROUPS.map((g) => ({
          name: g.name,
          options: options.filter((o) => o.choice.kind === 'audio' && g.formats.includes(o.choice.format)),
        })).filter((g) => g.options.length),
  );

  function note(o: VideoOption | AudioOption): string {
    if (!('copied' in o)) return o.fps ? `${o.fps} fps` : '';
    const rate = o.kbps && o.copied ? `${o.kbps} kbps, ` : '';
    switch (o.choice.format) {
      case 'original': return rate ? `${rate}original, untouched` : 'Not converted';
      case 'wav': return 'Uncompressed, for editing';
      case 'flac': return 'Lossless, smaller than WAV';
      case 'm4a': return `${rate}${rate ? 'f' : 'F'}or Apple and cars`;
      case 'mp3320': return 'Hard to tell from the original';
      case 'opus': return 'Best sound for its size';
      case 'mp3192': return 'Good for everyday listening';
      case 'mp3128': return 'Music loses detail';
      case 'opussmall': return `${rate}${rate ? 'f' : 'F'}or speech`;
    }
  }

  // FLAC depends on the music, so its size is only a guess.
  const size = (o: VideoOption | AudioOption) =>
    o.size === null ? '' : `${o.choice.kind === 'audio' && o.choice.format === 'flac' ? '~' : ''}${bytes(o.size)}`;

  async function chooseFolder() {
    folder = (await api.chooseFolder()) ?? folder;
  }

  function submit() {
    if (!preview || !choice) return;
    remember(choice);
    if (preview.kind === 'video') ondownload([preview.media], choice, folder, null);
    else ondownload(preview.entries.filter((_, i) => selected[i]), choice, folder, preview.loose ? null : preview.title);
  }
</script>

<Sheet onenter={submit} title={preview?.kind === 'playlist' ? (preview.loose ? 'Links' : 'Playlist') : 'Download'} {onclose}>
  {#if !preview}
    <div class="loading" role="status">
      <Ring />
      <div class="cut">
        <p>Reading the link</p>
        <p class="soft cut">{link}</p>
      </div>
    </div>
  {:else}
    {#if preview.kind === 'video'}
      <div class="media">
        <span class="picture"><Thumb src={preview.media.thumbnail} audio={!preview.options.length} /></span>
        <div class="about">
          <h3 class="select">{preview.media.title ?? preview.media.url}</h3>
          <p class="soft cut">{[preview.media.channel, preview.media.duration ? clock(preview.media.duration) : null].filter(Boolean).join(', ')}</p>
          {#if preview.live}<p class="soft">Live now. Recording runs until the stream ends.</p>{/if}
          {#if morePlaylist}<button class="more" onclick={onplaylist}>Show whole playlist</button>{/if}
        </div>
      </div>
    {:else}
      <div class="media">
        {#if !preview.loose}<span class="picture"><Thumb src={preview.entries[0].thumbnail} /></span>{/if}
        <div class="about">
          <h3 class="select">{preview.title}</h3>
          {#if preview.channel}<p class="soft cut">{preview.channel}</p>{/if}
          <button class="more" onclick={() => (listOpen = !listOpen)} aria-expanded={listOpen}>
            {#if listOpen}<ChevronDown />{:else}<ChevronRight />{/if}{count} of {preview.entries.length} selected
          </button>
        </div>
      </div>
      {#if listOpen}
        <ul class="entries">
          <li>
            <label>
              <input type="checkbox" checked={count === preview.entries.length} indeterminate={count > 0 && count < preview.entries.length}
                onchange={(e) => (selected = selected.map(() => e.currentTarget.checked))} />
              <span>All</span>
            </label>
          </li>
          {#each preview.entries as entry, i (i)}
            <li>
              <label>
                <input type="checkbox" bind:checked={selected[i]} />
                <span class="cut grow">{entry.title ?? entry.url}</span>
                {#if entry.duration}<span class="soft numbers">{clock(entry.duration)}</span>{/if}
              </label>
            </li>
          {/each}
        </ul>
      {/if}
    {/if}

    {#if preview.options.length && preview.audio.length}
      <div class="tabs" role="radiogroup" aria-label="Save as">
        <label><input class="unseen" type="radio" value="video" bind:group={kind} /><Film />Video</label>
        <label><input class="unseen" type="radio" value="audio" bind:group={kind} /><Music />Audio</label>
      </div>
    {/if}

    {#each groups as group (group.name)}
      {#if group.name}<h4 class="soft">{group.name}</h4>{/if}
      {#each group.options as o (choiceKey(o.choice))}
        <label class="option">
          <input type="radio" name="quality-{kind}" value={choiceKey(o.choice)} bind:group={picked[kind]} />
          <span class="name">{o.choice.label}</span>
          <span class="soft cut grow">{note(o)}</span>
          {#if o.size !== null && largest}
            <span class="meter" aria-hidden="true"><span style:width="{(o.size / largest) * 100}%"></span></span>
          {/if}
          <span class="size numbers">{size(o)}</span>
        </label>
      {/each}
    {/each}
    {#if kind === 'audio'}
      <p class="fact soft">
        {#if preview.kind === 'video' && preview.source}The source is {preview.source.codec}{preview.source.kbps ? ` at ${preview.source.kbps} kbps` : ''}.{/if}
        No format can sound better than its source.
      </p>
    {/if}
  {/if}

  {#snippet footer()}
    <Folder />
    <span class="cut grow" title={folder ?? usualFolder}>{folderName(folder ?? usualFolder)}</span>
    <Button look="quiet" onclick={chooseFolder}>Change</Button>
    <Button look="main" disabled={!choice || (preview?.kind === 'playlist' && !count)} onclick={submit}>
      {preview?.kind === 'playlist' ? `Download ${count}` : 'Download'}
    </Button>
  {/snippet}
</Sheet>

<style>
  .loading { display: flex; align-items: center; gap: var(--space-3); padding: var(--space-6) 0; }
  .media { display: flex; gap: var(--space-4); align-items: center; }
  .picture { width: var(--thumb-large); flex: none; }
  .about { min-width: 0; display: grid; gap: var(--space-1); justify-items: start; }
  h3 { font-size: var(--text-l); overflow-wrap: anywhere; display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; line-clamp: 2; overflow: hidden; }
  .more { display: inline-flex; align-items: center; gap: var(--space-1); color: var(--text-accent); font-weight: var(--strong); border-radius: var(--radius-control); }
  .more:hover { text-decoration: underline; }
  .grow { flex: 1; min-width: 0; }

  .entries { margin-top: var(--space-3); border: 1px solid var(--line); border-radius: var(--radius-control); max-height: 30vh; overflow-y: auto; }
  .entries label { display: flex; align-items: center; gap: var(--space-2); padding: var(--space-2) var(--space-3); }
  .entries li + li { border-top: 1px solid var(--line); }

  .tabs { display: grid; grid-template-columns: 1fr 1fr; gap: var(--space-1); margin-top: var(--space-4); padding: var(--space-1); border-radius: var(--radius-segment); background: var(--fill-hover); }
  .tabs label { position: relative; display: flex; align-items: center; justify-content: center; gap: var(--space-2); height: var(--control); border-radius: var(--radius-control); color: var(--text-soft); font-weight: var(--strong); }
  .tabs label:hover { color: var(--text); }
  .tabs label:has(:checked) { background: var(--surface-segment); color: var(--text); box-shadow: var(--shadow-segment); }
  .tabs label:has(:focus-visible) { outline: 2px solid var(--accent); outline-offset: 2px; }

  h4 { font-size: var(--text-s); font-weight: var(--strong); margin: var(--space-3) 0 var(--space-1) var(--space-3); }
  .tabs + .option { margin-top: var(--space-3); }
  .media + .option { margin-top: var(--space-4); }
  .option { display: flex; align-items: center; gap: var(--space-3); height: var(--row); padding: 0 var(--space-3); border-radius: var(--radius-control); }
  .option:hover { background: var(--fill-hover); }
  .option:has(:checked) { background: var(--accent-soft); }
  .name { width: var(--col-format); font-weight: var(--strong); }
  .meter { width: var(--col-meter); height: var(--space-1); border-radius: var(--radius-round); background: var(--fill-hover); overflow: hidden; }
  .meter span { display: block; height: 100%; min-width: var(--space-1); border-radius: var(--radius-round); background: var(--text-soft); }
  .option:has(:checked) .meter span { background: var(--accent); }
  .size { width: var(--col-size); text-align: right; }
  .fact { margin: var(--space-3) var(--space-3) 0; font-size: var(--text-s); }
</style>
