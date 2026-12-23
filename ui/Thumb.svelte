<script lang="ts">
  import { Film, Music } from '@lucide/svelte';
  let { src, audio = false }: { src: string | null; audio?: boolean } = $props();
  let broken = $state<string | null>(null);
</script>

<span class="thumb">
  {#if src && broken !== src}
    <img {src} alt="" draggable="false" loading="lazy" referrerpolicy="no-referrer" onerror={() => (broken = src)} />
  {:else if audio}<Music />{:else}<Film />{/if}
</span>

<style>
  .thumb {
    display: grid;
    place-items: center;
    width: 100%;
    aspect-ratio: 16 / 9;
    border-radius: var(--radius-control);
    overflow: hidden;
    background: var(--fill-image);
    color: var(--text-soft);
  }
  img { width: 100%; height: 100%; object-fit: cover; }
</style>
