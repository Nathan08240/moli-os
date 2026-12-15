<script>
  // The Accueil's jukebox card: what plays now (read from the jukebox service next to Moli), a tap opens its page.
  import { onMount } from 'svelte';
  import Icon from './Icon.svelte';
  import { t } from '../../lib/i18n.svelte.js';

  const base = location.hostname.endsWith('.nbrcs.pro') ? 'jukebox/' : `http://${location.hostname}:8796/`;
  let now = $state(null);
  let playing = $state(false);

  async function read() {
    try {
      const res = await fetch(`${base}api/state`, { cache: 'no-store' });
      const s = await res.json();
      now = s.now ?? null;
      playing = s.tv?.state === 'playing';
    } catch {
      now = null;
      playing = false;
    }
  }

  onMount(() => {
    read();
    const timer = setInterval(read, 4000);
    return () => clearInterval(timer);
  });
</script>

<a class="jukebox" href="#/jukebox">
  <span class="disc" class:spin={playing} style:background-image={now?.image ? `url("${now.image.replace(/"/g, '')}")` : 'none'} aria-hidden="true">
    {#if !now?.image}<Icon name="music" size={22} />{/if}
  </span>
  <span class="text">
    <strong>{now ? now.title : t('maison.accueil.jukebox')}</strong>
    <span class="muted">{now ? `${now.artist}${playing ? '' : ` · ${t('maison.accueil.jukebox_pause')}`}` : t('maison.accueil.jukebox_rien')}</span>
  </span>
</a>

<style>
  .jukebox {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 14px 16px;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--r-lg);
    box-shadow: var(--shadow);
    color: inherit;
    text-decoration: none;
    min-width: 0;
  }
  .disc {
    flex: none;
    width: 52px;
    height: 52px;
    border-radius: 50%;
    background: var(--line) center / cover;
    display: grid;
    place-items: center;
    box-shadow: inset 0 0 0 10px rgba(0, 0, 0, 0.08);
  }
  .spin {
    animation: turn 14s linear infinite;
  }
  @keyframes turn {
    to {
      transform: rotate(360deg);
    }
  }
  .text {
    display: grid;
    min-width: 0;
    gap: 2px;
  }
  .text strong,
  .text .muted {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
