<script lang="ts">
  import { onMount } from 'svelte';
  import Button from './Button.svelte';
  import { api, bytes } from './lib';
  import type { Settings, Start } from './lib';
  import Sheet from './Sheet.svelte';

  type Props = { app: Start; onsettings: (s: Settings) => void; onengine: (version: string) => void; onclose: () => void };
  let { app, onsettings, onengine, onclose }: Props = $props();
  const settings = $derived(app.settings);

  let problem = $state('');
  let space = $state<number | null>(null);
  onMount(() => { api.separator().then((s) => (space = s.space), () => {}); });
  async function deleteModels() {
    problem = '';
    try {
      await api.deleteModels();
      space = 0;
    } catch (e) {
      problem = String(e);
    }
  }
  let update = $state<'idle' | 'busy' | 'current' | 'done'>('idle');
  const NAMES: Record<string, string> = { chrome: 'Chrome', firefox: 'Firefox', safari: 'Safari', edge: 'Edge', brave: 'Brave' };

  async function change(part: Partial<Settings>) {
    problem = '';
    try {
      onsettings(await api.saveSettings({ ...settings, ...part }));
    } catch (e) {
      problem = String(e);
    }
  }
  async function choose() {
    const folder = await api.chooseFolder();
    if (folder) change({ folder });
  }
  async function updateEngine() {
    update = 'busy';
    problem = '';
    try {
      const fresh = await api.updateEngine();
      if (fresh) onengine(fresh);
      update = fresh ? 'done' : 'current';
    } catch (e) {
      update = 'idle';
      problem = String(e);
    }
  }
</script>

<Sheet title="Settings" {onclose}>
  <ul>
    <li>
      <div class="text"><h3>Download folder</h3><p class="soft cut" title={settings.folder}>{settings.folder}</p></div>
      <Button onclick={choose}>Change</Button>
    </li>
    <li>
      <label class="text" for="parallel"><h3>Downloads at once</h3></label>
      <select id="parallel" value={settings.parallel} onchange={(e) => change({ parallel: Number(e.currentTarget.value) })}>
        {#each [1, 2, 3, 4, 5, 6] as n (n)}<option value={n}>{n}</option>{/each}
      </select>
    </li>
    <li>
      <label class="text" for="compatible">
        <h3>Video that plays everywhere</h3>
        <p class="soft">Uses H.264 where the site has it. When off, files are often half the size but need a recent player.</p>
      </label>
      <input id="compatible" type="checkbox" checked={settings.compatible} onchange={(e) => change({ compatible: e.currentTarget.checked })} />
    </li>
    <li>
      <label class="text" for="browser">
        <h3>Use sign-in from</h3>
        <p class="soft">
          For private and age-restricted videos you can watch in that browser.
          {#if settings.browser === 'safari'}Safari also needs Full Disk Access for this app in System Settings.{/if}
          {#if app.platform === 'windows'}Chrome and Edge do not allow this on Windows.{/if}
        </p>
      </label>
      <select id="browser" value={settings.browser ?? ''} onchange={(e) => change({ browser: e.currentTarget.value || null })}>
        <option value="">None</option>
        {#each app.browsers as b (b)}<option value={b}>{NAMES[b] ?? b}</option>{/each}
      </select>
    </li>
    <li>
      <div class="text">
        <h3>Download engine</h3>
        <p class="soft" role="status">
          {#if update === 'current'}yt-dlp {app.engine} is the newest version.
          {:else if update === 'done'}Updated to yt-dlp {app.engine}.
          {:else}yt-dlp {app.engine}. Update it when a site stops working.{/if}
        </p>
      </div>
      <Button onclick={updateEngine} disabled={update === 'busy'}>{update === 'busy' ? 'Updating' : 'Update'}</Button>
    </li>
    <li>
      <div class="text"><h3>Separation models</h3><p class="soft">{space ? `${bytes(space)} on this computer. They download again when needed.` : 'None downloaded yet.'}</p></div>
      <Button onclick={deleteModels} disabled={!space}>Delete</Button>
    </li>
  </ul>
  {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
  <p class="soft version">RustYT Downloader {app.version}</p>
</Sheet>

<style>
  li { display: flex; align-items: center; gap: var(--space-4); padding: var(--space-3) 0; border-bottom: 1px solid var(--line); }
  .text { flex: 1; min-width: 0; }
  .text p { font-size: var(--text-s); }
  select { height: var(--control); padding: 0 var(--space-2); border: 1px solid var(--line-strong); border-radius: var(--radius-control); background: var(--surface-raised); }
  .problem { margin-top: var(--space-3); color: var(--text-danger); }
  .version { margin-top: var(--space-4); font-size: var(--text-s); }
</style>
