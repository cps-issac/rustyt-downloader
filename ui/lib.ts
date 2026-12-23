import { invoke } from '@tauri-apps/api/core';

export type Sound = 'original' | 'opus' | 'opussmall' | 'wav' | 'flac' | 'm4a' | 'mp3320' | 'mp3192' | 'mp3128';
export type Choice = { kind: 'video'; res: number | null; label: string } | { kind: 'audio'; format: Sound; label: string } | { kind: 'stems'; model: ModelId; stems: StemSet; format: Sound; label: string };
export type ModelId = 'htdemucs' | 'htdemucsft' | 'roformer';
export type StemSet = 'two' | 'four';
export type ModelOption = { model: ModelId; stems: StemSet; label: string; score: number; missing: number; speed: number | null; recommended: boolean };
export type SeparatorInfo = { models: ModelOption[]; space: number; hardware: { memory: number; cores: number; gpu: string | null } };
export type AudioOption = { choice: Choice & { kind: 'audio' }; size: number | null; kbps: number | null; copied: boolean };
export type Source = { codec: string; kbps: number | null; hertz: number | null };
export type VideoOption = { choice: Choice; size: number | null; fps: number | null };
export type Media = {
  url: string;
  title: string | null;
  channel: string | null;
  thumbnail: string | null;
  duration: number | null;
};
export type Preview =
  | { kind: 'video'; media: Media; options: VideoOption[]; audio: AudioOption[]; source: Source | null; live: boolean }
  | { kind: 'playlist'; title: string; channel: string | null; entries: Media[]; options: VideoOption[]; audio: AudioOption[]; loose?: boolean };
export type Status = 'waiting' | 'starting' | 'downloading' | 'separating' | 'finishing' | 'paused' | 'failed' | 'done';
export type Item = {
  id: number;
  media: Media;
  choice: Choice;
  status: Status;
  fraction: number;
  folder: string;
  file: string | null;
  size: number | null;
  error: string | null;
  finished_at: number | null;
  live: { downloaded: number; total: number | null; speed: number | null; eta: number | null };
};
export type Settings = { folder: string; parallel: number; compatible: boolean; browser: string | null };
export type Start = {
  items: Item[];
  settings: Settings;
  browsers: string[];
  engine: string;
  options: VideoOption[];
  audio: AudioOption[];
  version: string;
  platform: string;
};

export const api = {
  /** Asks for the next changes. */
  seen: () => invoke('seen'),
  start: () => invoke<Start>('start'),
  lookUp: (link: string, wholePlaylist: boolean) => invoke<Preview | null>('look_up', { link, wholePlaylist }),
  stopLookup: () => invoke('stop_lookup'),
  download: (media: Media[], choice: Choice, folder: string | null, playlist: string | null) =>
    invoke('download', { media, choice, folder, playlist }),
  pause: (id: number | null) => invoke('pause', { id }),
  resume: (id: number | null) => invoke('resume', { id }),
  remove: (ids: number[], trash: boolean) => invoke('remove', { ids, trash }),
  open: (id: number, reveal: boolean) => invoke('open', { id, reveal }),
  openFolder: (folder: string | null) => invoke('open_folder', { folder }),
  chooseFolder: () => invoke<string | null>('choose_folder'),
  saveSettings: (settings: Settings) => invoke<Settings>('save_settings', { settings }),
  separator: () => invoke<SeparatorInfo>('separator'),
  separate: (id: number, model: ModelId, stems: StemSet, format: Sound) => invoke('separate', { id, model, stems, format }),
  deleteModels: () => invoke('delete_models'),
  compare: (id: number, model: ModelId, from: number, seconds: number) => invoke('compare', { id, model, from, seconds }),
  stopComparing: () => invoke('stop_comparing'),
  sample: (model: ModelId, vocals: boolean) => invoke<ArrayBuffer>('sample', { model, vocals }),
  updateEngine: () => invoke<string | null>('update_engine'),
};

export const choiceKey = (c: Choice) => (c.kind === 'video' ? `v${c.res ?? ''}` : c.format);

/** The last part of a path, on any system. */
export const folderName = (path: string) => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;

export function bytes(n: number): string {
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let i = 0;
  while (n >= 1000 && i < units.length - 1) {
    n /= 1000;
    i++;
  }
  return `${n < 10 && i > 1 ? n.toFixed(1) : Math.round(n)} ${units[i]}`;
}

/** 635 becomes 10:35. */
export function clock(seconds: number): string {
  const s = Math.round(seconds);
  const [h, m, r] = [Math.floor(s / 3600), Math.floor(s / 60) % 60, s % 60];
  const two = (n: number) => String(n).padStart(2, '0');
  return h ? `${h}:${two(m)}:${two(r)}` : `${m}:${two(r)}`;
}

export const percent = (fraction: number) => `${Math.floor(fraction * 100)}%`;

/** How long something takes, roughly. */
export function duration(seconds: number): string {
  if (seconds < 55) return `${Math.max(5, Math.round(seconds / 5) * 5)} s`;
  if (seconds < 3600) return `${Math.round(seconds / 60)} min`;
  return `${(seconds / 3600).toFixed(1)} h`;
}

export function timeLeft(seconds: number): string {
  if (seconds < 1) return 'almost done';
  if (seconds < 60) return `${Math.round(seconds)} s left`;
  if (seconds < 3600) return `${Math.round(seconds / 60)} min left`;
  return `${Math.floor(seconds / 3600)} h ${Math.round((seconds % 3600) / 60)} min left`;
}

export function links(text: string): string[] {
  const found = text.split(/\s+/).filter((w) => /^https?:\/\/\S+\.\S+/i.test(w));
  return [...new Set(found)];
}

/** A video link that also names the playlist it was opened from. */
export function hasPlaylist(link: string): boolean {
  try {
    const q = new URL(link).searchParams;
    return q.has('list') && (q.has('v') || link.includes('youtu.be'));
  } catch {
    return false;
  }
}

const memory = {
  get(key: string): string | null {
    try {
      return localStorage.getItem(key);
    } catch {
      return null;
    }
  },
  set(key: string, value: string) {
    try {
      localStorage.setItem(key, value);
    } catch {}
  },
};

export type Kind = 'video' | 'audio';
export const lastKind = (): Kind => (memory.get('kind') === 'audio' ? 'audio' : 'video');

/** The quality used last time, or the nearest one below it. */
export function preferred<T extends { choice: Choice }>(options: T[], kind: Kind): T | undefined {
  const last = memory.get(kind) ?? (kind === 'video' ? 'v1080' : 'original');
  const same = options.find((o) => choiceKey(o.choice) === last);
  if (same || kind === 'audio') return same ?? options[0];
  const wanted = Number(last.slice(1)) || Infinity;
  // The best comes first in the list.
  return options.find((o) => o.choice.kind === 'video' && (o.choice.res ?? Infinity) <= wanted) ?? options.at(-1);
}

export function remember(choice: Choice) {
  if (choice.kind === 'stems') return;
  memory.set('kind', choice.kind);
  memory.set(choice.kind, choiceKey(choice));
}
