<!-- Taking a song apart: which stems, which model, and how they differ. -->
<script lang="ts">
  import { listen } from '@tauri-apps/api/event';
  import { Pause, Play, X } from '@lucide/svelte';
  import { onMount } from 'svelte';
  import Button from './Button.svelte';
  import { api, bytes, clock, duration, percent } from './lib';
  import type { Item, ModelId, ModelOption, SeparatorInfo, Sound, StemSet } from './lib';
  import Ring from './Ring.svelte';
  import { Samples, type Heard } from './samples';
  import Sheet from './Sheet.svelte';

  type Props = { item: Item; onclose: () => void; onseparate: (model: ModelId, stems: StemSet, format: Sound) => void };
  let { item, onclose, onseparate }: Props = $props();

  const SECONDS = 15;
  const LARGEST = 14;
  const length = $derived(item.media.duration ?? 0);

  let info = $state<SeparatorInfo | null>(null);
  let stems = $state<StemSet>('two');
  let picked = $state<ModelId>('htdemucsft');
  let format = $state<Sound>('wav');
  let problem = $state('');

  let from = $state(0);
  let ready = $state<ModelId[]>([]);
  let queue = $state<ModelId[]>([]);
  let live = $state<{ downloading: boolean; fraction: number } | null>(null);
  let playing = $state(false);
  let heard = $state<Heard>('original');
  let samples: Samples | undefined;
  /** Counts up when samples no longer belong to the chosen part. */
  let round = 0;

  const models = $derived(info?.models.filter((m) => m.stems === stems) ?? []);
  const both = $derived(info?.models.filter((m) => m.stems === 'two') ?? []);
  const missing = $derived(both.filter((m) => !ready.includes(m.model)));
  const choice = $derived(models.find((m) => m.model === picked) ?? models[0]);

  const suggest = (all: ModelOption[]) => all.find((m) => m.recommended)?.model ?? 'htdemucs';
  function pickStems(s: StemSet) {
    stems = s;
    if (!models.some((m) => m.model === picked)) picked = suggest(models);
  }

  async function refresh() {
    info = await api.separator();
  }

  onMount(() => {
    // Songs rarely sing at the very beginning.
    from = Math.max(0, Math.min(Math.floor(length * 0.35), Math.floor(length - SECONDS)));
    refresh().then(() => (picked = suggest(models)), (e) => (problem = String(e)));
    const stop = listen<{ model: ModelId; downloading: boolean; live: { fraction: number } }>('comparing', ({ payload: p }) => {
      if (p.model === queue[0]) live = { downloading: p.downloading, fraction: p.live.fraction };
    });
    return () => {
      round++;
      stop.then((f) => f());
      if (queue.length) api.stopComparing();
      samples?.close();
    };
  });

  function note(m: ModelOption): string {
    if (m.recommended) return 'Suggested for this computer';
    if (m.model === 'htdemucs') return stems === 'two' ? 'Also does four stems' : 'Quick';
    if (m.model === 'htdemucsft') return stems === 'two' ? 'Cleaner than HTDemucs' : 'Cleaner, four times slower';
    return 'Cleanest vocals, slowest';
  }

  /** Makes samples one after the other. */
  async function make(wanted: ModelId[]) {
    const idle = !queue.length;
    queue.push(...wanted.filter((m) => !queue.includes(m)));
    if (!idle) return;
    const mine = round;
    problem = '';
    while (queue.length && mine === round) {
      const model = queue[0];
      live = null;
      try {
        await api.compare(item.id, model, from, SECONDS);
        const [vocals, instrumental] = await Promise.all([api.sample(model, true), api.sample(model, false)]);
        if (mine !== round) return;
        samples ??= new Samples();
        samples.add(model, vocals, instrumental);
        ready.push(model);
        if (ready.length === 1) hear(`${model} vocals`);
        await refresh();
      } catch (e) {
        if (mine !== round) return;
        problem = String(e);
        queue = [];
      }
      queue.shift();
    }
  }

  async function reset() {
    round++;
    ready = [];
    playing = false;
    heard = 'original';
    samples?.clear();
    if (queue.length) await api.stopComparing();
    queue = [];
    live = null;
  }

  function hear(what: Heard) {
    heard = what;
    samples?.hear(what);
  }
  function toggle() {
    if (playing) samples?.pause();
    else samples?.play();
    playing = !playing;
  }

  const submit = () => choice && onseparate(choice.model, stems, format);
</script>

<Sheet title="Separate" {onclose} onenter={submit}>
  {#if !info}
    <div class="loading" role="status">{#if problem}<p class="error">{problem}</p>{:else}<Ring /><p>Looking at this computer</p>{/if}</div>
  {:else}
    <h3 class="cut">{item.media.title ?? item.media.url}</h3>
    <div class="tabs" role="radiogroup" aria-label="Stems">
      <label><input class="unseen" type="radio" checked={stems === 'two'} onchange={() => pickStems('two')} />Vocals, instrumental</label>
      <label><input class="unseen" type="radio" checked={stems === 'four'} onchange={() => pickStems('four')} />Vocals, drums, bass, other</label>
    </div>

    <div class="titles soft" aria-hidden="true"><span class="grow">Model</span><span class="score">Clean vocals</span><span class="time">{models.some((m) => m.speed) ? 'Time' : ''}</span><span class="size">Download</span></div>
    {#each models as m (m.model)}
      <label class="option">
        <input type="radio" name="model" value={m.model} bind:group={picked} />
        <span class="grow">
          <span class="name">{m.label}</span>
          <span class="soft cut">{note(m)}</span>
        </span>
        <span class="score numbers" title="Signal to distortion ratio, higher is cleaner">
          <span class="meter" aria-hidden="true"><span style:width={percent(m.score / LARGEST)}></span></span><span class="db">{m.score.toFixed(1)} dB</span>
        </span>
        <span class="time numbers">{m.speed && length ? duration(m.speed * length) : ''}</span>
        <span class="size numbers">{m.missing ? bytes(m.missing) : 'Ready'}</span>
      </label>
    {/each}

    <section>
      <div class="bar">
        <h4>Hear the difference</h4>
        {#if length > SECONDS}
          <input type="range" min="0" max={Math.floor(length - SECONDS)} bind:value={from} onchange={reset} aria-label="Start of the sample" />
          <span class="soft numbers">{clock(from)} to {clock(from + SECONDS)}</span>
        {/if}
      </div>
      <div class="row">
        <Button look="quiet" label={playing ? 'Pause' : 'Play'} disabled={!ready.length} onclick={toggle}>{#if playing}<Pause />{:else}<Play />{/if}</Button>
        <span class="grow">Original</span>
        <button class={['pick', { on: heard === 'original' }]} disabled={!ready.length} aria-pressed={heard === 'original'} onclick={() => hear('original')}>Whole song</button>
      </div>
      {#each both as m (m.model)}
        <div class="row">
          <span class="lead">{#if queue[0] === m.model}<Ring fraction={live?.fraction ?? null} />{/if}</span>
          <span class="grow">{m.label}</span>
          {#if ready.includes(m.model)}
            {#each ['vocals', 'instrumental'] as const as stem (stem)}
              {const key = $derived(`${m.model} ${stem}` as const)}
              <button class={['pick', { on: heard === key }]} aria-pressed={heard === key} onclick={() => hear(key)}>{stem === 'vocals' ? 'Vocals' : 'Instrumental'}</button>
            {/each}
          {:else if queue.includes(m.model)}
            <span class="soft numbers" role="status">
              {#if queue[0] !== m.model}Waiting{:else if live?.downloading}Getting the model, {percent(live.fraction)}{:else if live}Separating, {percent(live.fraction)}{:else}Getting ready{/if}
            </span>
            {#if queue[0] === m.model}<Button look="quiet" label="Stop" onclick={reset}><X /></Button>{/if}
          {:else}
            <Button look="plain" onclick={() => make([m.model])}>Make sample{m.missing ? `, ${bytes(m.missing)}` : ''}</Button>
          {/if}
        </div>
      {/each}
      {#if missing.length > 1 && !queue.length}
        <div class="row end"><Button look="plain" onclick={() => make(missing.map((m) => m.model))}>Compare all{missing.some((m) => m.missing) ? `, ${bytes(missing.reduce((n, m) => n + m.missing, 0))}` : ''}</Button></div>
      {/if}
      {#if problem}<p class="error" role="alert">{problem}</p>{/if}
    </section>
  {/if}

  {#snippet footer()}
    <label class="soft" for="format">Save as</label>
    <select id="format" bind:value={format}>
      <option value="wav">WAV</option>
      <option value="flac">FLAC</option>
      <option value="mp3320">MP3 320</option>
    </select>
    <span class="grow"></span>
    <Button look="main" disabled={!choice} onclick={submit}>Separate</Button>
  {/snippet}
</Sheet>

<style>
  .loading { display: flex; align-items: center; gap: var(--space-3); padding: var(--space-6) 0; }
  h3 { font-size: var(--text-m); }
  .grow { flex: 1; min-width: 0; }
  .error { color: var(--text-danger); }

  .tabs { display: grid; grid-template-columns: 1fr 1fr; gap: var(--space-1); margin-top: var(--space-3); padding: var(--space-1); border-radius: var(--radius-segment); background: var(--fill-hover); }
  .tabs label { position: relative; display: flex; align-items: center; justify-content: center; height: var(--control); border-radius: var(--radius-control); color: var(--text-soft); font-weight: var(--strong); }
  .tabs label:hover { color: var(--text); }
  .tabs label:has(:checked) { background: var(--surface-segment); color: var(--text); box-shadow: var(--shadow-segment); }
  .tabs label:has(:focus-visible) { outline: 2px solid var(--accent); outline-offset: 2px; }

  .titles { display: flex; gap: var(--space-3); margin-top: var(--space-4); padding: 0 var(--space-3) var(--space-1); font-size: var(--text-s); }
  .option { display: flex; align-items: center; gap: var(--space-3); min-height: var(--row-double); padding: var(--space-1) var(--space-3); border-radius: var(--radius-control); }
  .option:hover { background: var(--fill-hover); }
  .option:has(:checked) { background: var(--accent-soft); }
  .option .grow { display: grid; }
  .name { font-weight: var(--strong); }
  .option .soft { font-size: var(--text-s); }
  .score { width: var(--col-score); display: flex; align-items: center; justify-content: flex-end; gap: var(--space-2); }
  .meter { flex: 1; height: var(--space-1); border-radius: var(--radius-round); background: var(--fill-hover); overflow: hidden; }
  .meter span { display: block; height: 100%; border-radius: var(--radius-round); background: var(--text-soft); }
  .option:has(:checked) .meter span { background: var(--accent); }
  .db { width: var(--col-time); text-align: right; }
  .time { width: var(--col-time); text-align: right; }
  .size { width: var(--col-size); text-align: right; }

  section { margin-top: var(--space-5); padding-top: var(--space-4); border-top: 1px solid var(--line); }
  .bar { display: flex; align-items: center; gap: var(--space-3); min-height: var(--control); padding: 0 var(--space-3); }
  h4 { font-weight: var(--strong); font-size: var(--text-m); white-space: nowrap; }
  input[type='range'] { flex: 1; min-width: 0; accent-color: var(--accent); }
  .row { display: flex; align-items: center; gap: var(--space-2); min-height: var(--row-tall); padding: 0 var(--space-3); }
  .lead { width: var(--control); }
  .end { justify-content: flex-end; }
  .pick { height: var(--control); padding: 0 var(--space-3); border-radius: var(--radius-control); background: var(--fill-hover); font-weight: var(--strong); }
  .pick:hover { background: var(--fill-pressed); }
  .pick.on { background: var(--accent-soft); color: var(--text-accent); }
  .pick:disabled { opacity: 0.45; pointer-events: none; }
  select { height: var(--control); padding: 0 var(--space-2); border: 1px solid var(--line-strong); border-radius: var(--radius-control); background: var(--surface-raised); }
</style>
