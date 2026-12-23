import type { ModelId } from './lib';

/** Reads the plain 16-bit WAV files our own process writes. */
function decode(context: AudioContext, file: ArrayBuffer): AudioBuffer {
  const view = new DataView(file);
  const name = (at: number) => String.fromCharCode(...new Uint8Array(file, at, 4));
  let at = 12;
  while (at + 8 <= file.byteLength && name(at) !== 'data') at += 8 + view.getUint32(at + 4, true);
  if (at + 8 > file.byteLength) throw new Error('The sample could not be read.');
  const values = new Int16Array(file, at + 8, Math.floor((file.byteLength - at - 8) / 2));
  const buffer = context.createBuffer(2, values.length / 2, 44100);
  for (const side of [0, 1]) {
    const out = buffer.getChannelData(side);
    for (let i = 0; i < out.length; i++) out[i] = values[i * 2 + side] / 32768;
  }
  return buffer;
}

export type Heard = 'original' | `${ModelId} ${'vocals' | 'instrumental'}`;

/** Plays every sample at the same time and lets one through, so that changing
    between them does not lose the place in the song. */
export class Samples {
  #context = new AudioContext({ sampleRate: 44100 });
  #tracks = new Map<string, { gain: GainNode; buffer: AudioBuffer; source?: AudioBufferSourceNode }>();
  #heard: Heard = 'original';
  #begun = 0;
  playing = false;

  add(model: ModelId, vocals: ArrayBuffer, instrumental: ArrayBuffer) {
    for (const [stem, file] of [['vocals', vocals], ['instrumental', instrumental]] as const) {
      const gain = this.#context.createGain();
      gain.connect(this.#context.destination);
      this.#tracks.set(`${model} ${stem}`, { gain, buffer: decode(this.#context, file) });
    }
    if (this.playing) this.#start(this.#position());
    this.hear(this.#heard, true);
  }

  #position() {
    const length = this.#tracks.values().next().value?.buffer.duration ?? 1;
    return (this.#context.currentTime - this.#begun) % length;
  }

  #start(from: number) {
    const when = this.#context.currentTime + 0.05;
    for (const t of this.#tracks.values()) {
      t.source?.stop();
      t.source = this.#context.createBufferSource();
      t.source.buffer = t.buffer;
      t.source.loop = true;
      t.source.connect(t.gain);
      t.source.start(when, from);
    }
    this.#begun = when - from;
  }

  play() {
    this.playing = true;
    this.#context.resume();
    this.#start(0);
  }

  pause() {
    this.playing = false;
    for (const t of this.#tracks.values()) {
      t.source?.stop();
      t.source = undefined;
    }
  }

  hear(what: Heard, now = false) {
    this.#heard = what;
    // Vocals and instrumental of one model add up to the original exactly.
    const first = this.#tracks.keys().next().value?.split(' ')[0];
    for (const [key, { gain }] of this.#tracks) {
      const on = key === what || (what === 'original' && key.split(' ')[0] === first);
      gain.gain.setTargetAtTime(on ? 1 : 0, this.#context.currentTime, now ? 0.001 : 0.01);
    }
  }

  clear() {
    this.pause();
    this.#tracks.forEach((t) => t.gain.disconnect());
    this.#tracks.clear();
  }

  close() {
    this.clear();
    this.#context.close();
  }
}
