<script>
  import { onMount } from 'svelte';
  import { home, hub, value, isOn, toggle, nameOf } from '../lib/home.svelte.js';
  import { energy, useEnergy, euros, kwh } from '../lib/energy-live.svelte.js';
  import { todayByHour } from '../lib/energy-advice.js';
  import { lateHouse, lastDay, vsUsual, usualFrac, hoursOf } from '../lib/energy-late.js';
  import { weatherOf } from '../lib/icons.js';
  import { SKINS } from '../plan/skins.js';
  import House3D from '../plan/House3D.svelte';
  import Drawing from '../plan/Drawing.svelte';
  import Icon from '../ui/Icon.svelte';
  import { locale } from '../../lib/i18n.svelte.js';

  // The wall tablet's dashboard (a 16:10 screen, an old WebView): the rooms'
  // temperature and humidity with their day, the house, the electricity and a
  // few devices. Laid out in the screen's own size (no scaled 1080p stage), so
  // the text stays big. Read from home.json `tablette`:
  //   rooms: [{ name, temp, hum }]   points `device/key`
  //   tiles: [{ name, point, unit? }] a boolean says On / Off, a number its value
  let plan = $state(null);
  let series = $state(null);
  let clock = $state(new Date());
  let spark = $state({});

  const cfg = $derived(home.config ?? {});
  const rooms = $derived(cfg.tablette?.rooms ?? []);
  const tiles = $derived(cfg.tablette?.tiles ?? []);

  const point = (p) => {
    const i = String(p ?? '').indexOf('/');
    return i > 0 ? value(p.slice(0, i), p.slice(i + 1)) : null;
  };
  const num = (v, digits = 1) =>
    typeof v === 'number' && Number.isFinite(v) ? v.toLocaleString(locale(), { minimumFractionDigits: digits, maximumFractionDigits: digits }) : '—';

  async function loadSpark() {
    const next = {};
    await Promise.all(
      rooms.flatMap((r) => [r.temp, r.hum]).filter(Boolean).map(async (p) => {
        try {
          const r = await fetch(`/api/history?point=${encodeURIComponent(p)}&hours=24&points=48`);
          const s = r.ok ? await r.json() : null;
          next[p] = (s?.buckets ?? []).filter((b) => typeof b.avg === 'number').map((b) => [b.ts, b.avg]);
        } catch {
          next[p] = [];
        }
      }),
    );
    spark = next;
  }
  // A polyline fitted to its own range (a temperature moves by degrees).
  const W = 220;
  const H = 46;
  const path = (pts) => {
    if (!pts || pts.length < 2) return '';
    const vs = pts.map((p) => p[1]);
    let lo = Math.min(...vs);
    let hi = Math.max(...vs);
    if (hi - lo < 1) {
      const mid = (hi + lo) / 2;
      lo = mid - 0.5;
      hi = mid + 0.5;
    }
    const t0 = pts[0][0];
    const t1 = pts.at(-1)[0] || t0 + 1;
    return pts.map(([ts, v], i) => `${i ? 'L' : 'M'}${(((ts - t0) / (t1 - t0 || 1)) * W).toFixed(1)},${(H - 3 - ((v - lo) / (hi - lo)) * (H - 6)).toFixed(1)}`).join(' ');
  };
  const range = (pts) => (pts && pts.length ? `${num(Math.min(...pts.map((p) => p[1])))} – ${num(Math.max(...pts.map((p) => p[1])))}` : '');

  // The rooms come with home.json, after the page: read when they are there.
  $effect(() => {
    if (rooms.length) loadSpark();
  });

  onMount(() => {
    const stop = useEnergy();
    fetch('/api/plan')
      .then((r) => (r.ok ? r.json() : null))
      .then((p) => (plan = p ?? { floors: [] }))
      .catch(() => (plan = { floors: [] }));
    const hours = () =>
      fetch('/api/energy/series?step=hour&count=72')
        .then((r) => (r.ok ? r.json() : null))
        .then((s) => (series = s))
        .catch(() => {});
    hours();
    const slow = setInterval(() => {
      hours();
      loadSpark();
    }, 5 * 60_000);
    const tick = setInterval(() => (clock = new Date()), 1000);
    return () => {
      stop();
      clearInterval(slow);
      clearInterval(tick);
    };
  });

  const floors = $derived(
    (plan?.floors ?? [])
      .filter((f) => f.size && !f.roof)
      .sort((a, b) => (a.elevation ?? 0) - (b.elevation ?? 0))
      .slice(0, 1)
      .map((f) => ({
        id: f.id,
        name: f.name,
        plan: { ...plan, floors: [{ ...f, elevation: 0, offset: [0, 0], items: (f.items ?? []).filter((i) => i.kind !== 'tree') }] },
      })),
  );
  const skin = {
    ...SKINS.nuit,
    bg: '#161a22',
    wall3d: '#727787',
    wall: '#424b5d',
    glowStrength: 0.88,
    palette: { ...SKINS.nuit.palette, wood: '#78634d', fabric: '#5b6475', soft: '#8d94a2', metal: '#8f98a8' },
    rooms: { ...SKINS.nuit.rooms, living: '#353b49', kitchen: '#3d4149', office: '#343d49', bedroom: '#373c4a', bath: '#32434c', hall: '#303745', veranda: '#303f38' },
  };

  const w = $derived(cfg.outdoor?.weather);
  const sky = $derived(weatherOf(value(w, 'weather_code'), value(w, 'daylight') !== false));
  const outside = $derived(value(w, 'temperature'));
  const lights = $derived(cfg.favorites?.lights ?? []);
  const lit = $derived(lights.filter((l) => [l.id, ...(l.also ?? [])].some((i) => isOn(i))).length);

  const s = $derived(energy.summary);
  const cur = $derived(s?.currency ?? '€');
  const late = $derived(lateHouse(s));
  const lastElec = $derived(late ? lastDay(s, 'electricity') : null);
  const lastVs = $derived(vsUsual(lastElec));
  const byHour = $derived((lastElec ? hoursOf(series, lastElec.day) : todayByHour(series, clock.getTime())) ?? []);
  const top = $derived(Math.max(0.1, ...byHour.filter((v) => v != null)));

  let said = $state(null);
  $effect(() => {
    const n = hub.notices.find((x) => x.to == null && typeof x.message === 'string');
    if (n && n.ts !== said?.ts) said = n;
  });
  const fresh = $derived(said && clock.getTime() - said.ts < 30 * 60_000 ? said : null);

  const time = $derived(clock.toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' }));
  const date = $derived(clock.toLocaleDateString(locale(), { weekday: 'long', day: 'numeric', month: 'long' }));
  const shown = (tile) => {
    const v = point(tile.point);
    if (typeof v === 'boolean') return v ? 'Allumé' : 'Éteint';
    if (typeof v === 'number') return `${num(v, Math.abs(v) < 10 ? 1 : 0)}${tile.unit ? ` ${tile.unit}` : ''}`;
    return v == null ? '—' : String(v);
  };
  const active = (tile) => {
    const v = point(tile.point);
    return v === true || (typeof v === 'number' && v > 1);
  };
</script>

{#snippet dot(spot, d)}
  <span class="dot" class:on={d.online !== false && isOn(d.id)}></span>
{/snippet}

<div class="tab">
  <header>
    <div class="clock"><strong class="num">{time}</strong><span>{date}</span></div>
    <div class="right">
      {#if w}
        <div class="weather"><Icon path={sky.icon} size={34} /><strong class="num">{num(outside, 0)}°</strong><span>{sky.label}</span></div>
      {/if}
      <a class="menu" href="#/" aria-label="Menu"><Icon name="home" size={26} /></a>
    </div>
  </header>

  <div class="cols">
    <section class="rooms">
      {#each rooms as r (r.name)}
        <article class="room">
          <div class="head"><h2>{r.name}</h2><span class="hum num">{num(point(r.hum), 0)} %</span></div>
          <strong class="temp num">{num(point(r.temp))}°</strong>
          <svg viewBox="0 0 {W} {H}" preserveAspectRatio="none" aria-hidden="true"><path d={path(spark[r.temp])} /></svg>
          <small>24 h : {range(spark[r.temp])}°</small>
        </article>
      {/each}
    </section>

    <section class="house">
      {#each floors as f (f.id)}
        <House3D plan={f.plan} floorId={f.id} {skin}>
          {#snippet fallback()}
            <Drawing floor={f.plan.floors[0]} {skin} fill token={dot} />
          {/snippet}
        </House3D>
      {/each}
      {#if lights.length}
        <div class="lamps" style:grid-template-columns="repeat({lights.length}, 1fr)">
          {#each lights as l (l.id)}
            <button type="button" class:on={[l.id, ...(l.also ?? [])].some((i) => isOn(i))} onclick={() => toggle(l.id, l.name)}>{l.name ?? nameOf(l.id)}</button>
          {/each}
        </div>
      {/if}
    </section>

    <aside class="side">
      <section class="card energy">
        <h2>{lastElec ? 'Dernier jour connu' : "Aujourd'hui"}</h2>
        <div class="figures">
          <strong class="num">{lastElec ? kwh(lastElec.amount?.kwh) : kwh(s?.today?.total?.kwh)} <small>kWh</small></strong>
          <span class="num cost">{euros(lastElec ? lastElec.amount?.cost : s?.today?.total?.cost, cur)}</span>
        </div>
        {#if lastElec}
          <div class="vs">{lastVs != null ? `${lastVs > 0 ? '+' : ''}${lastVs} % vs un jour habituel` : ''}</div>
        {/if}
        <div class="chart" aria-hidden="true">
          {#each Array.from({ length: 24 }, (_, h) => h) as h (h)}
            <i class:now={!lastElec && h === clock.getHours()} style:height="{byHour[h] != null ? Math.max(4, (byHour[h] / top) * 100) : 0}%"></i>
          {/each}
        </div>
        <div class="ticks"><span>0 h</span><span>12 h</span><span>24 h</span></div>
      </section>

      {#if tiles.length}
        <section class="tiles">
          {#each tiles as tile (tile.point)}
            <div class="tile" class:active={active(tile)}><span>{tile.name}</span><strong class="num">{shown(tile)}</strong></div>
          {/each}
        </section>
      {/if}

      {#if fresh}
        <section class="card said"><span>Moli</span><p>{fresh.title ? `${fresh.title}. ` : ''}{fresh.message}</p></section>
      {/if}
    </aside>
  </div>
</div>

<style>
  .tab {
    position: fixed;
    inset: 0;
    z-index: 200;
    overflow: hidden;
    background: #0d1016;
    color: #eceff5;
    --muted: #b3bac8;
    --warm: #f5ae4c;
    --cool: #7e9dff;
    --surface: #161a22;
    display: flex;
    flex-direction: column;
    padding: 14px 18px 16px;
    box-sizing: border-box;
    font-size: 16px;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    flex: none;
  }
  .clock strong {
    font-size: 54px;
    font-weight: 500;
    line-height: 1;
    margin-right: 16px;
  }
  .clock span {
    color: var(--muted);
    font-size: 20px;
    text-transform: capitalize;
  }
  .right {
    display: flex;
    align-items: center;
    gap: 20px;
  }
  .weather {
    display: flex;
    align-items: center;
    gap: 10px;
    color: var(--warm);
  }
  .weather strong {
    font-size: 36px;
    font-weight: 500;
    color: #eceff5;
  }
  .weather span {
    color: var(--muted);
    font-size: 18px;
  }
  .menu {
    display: grid;
    place-items: center;
    width: 46px;
    height: 46px;
    border-radius: 50%;
    background: #ffffff14;
    color: #eceff5;
  }
  .cols {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: 27% 1fr 29%;
    gap: 16px;
    margin-top: 14px;
  }
  h2 {
    margin: 0;
    font-size: 19px;
    font-weight: 500;
    color: var(--muted);
  }
  .rooms {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
  }
  .room {
    flex: 1;
    min-height: 0;
    background: var(--surface);
    border-radius: 16px;
    padding: 14px 18px;
    display: flex;
    flex-direction: column;
  }
  .room .head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
  }
  .hum {
    color: var(--cool);
    font-size: 24px;
  }
  .temp {
    font-size: 64px;
    font-weight: 500;
    line-height: 1.1;
    color: var(--warm);
  }
  .room svg {
    width: 100%;
    flex: 1;
    min-height: 30px;
    margin-top: 4px;
  }
  .room path {
    fill: none;
    stroke: var(--warm);
    stroke-width: 2.5;
    vector-effect: non-scaling-stroke;
  }
  .room small {
    color: var(--muted);
    font-size: 15px;
    margin-top: 4px;
  }
  .house {
    position: relative;
    background: var(--surface);
    border-radius: 16px;
    min-height: 0;
    overflow: hidden;
  }
  .house :global(.house3d) {
    position: absolute;
    inset: 0;
    height: auto;
    border-radius: 0;
    box-shadow: none;
  }
  .house :global(.house3d .reset),
  .house :global(.house3d .loading) {
    display: none;
  }
  .lamps {
    position: absolute;
    left: 14px;
    right: 14px;
    bottom: 14px;
    display: grid;
    grid-gap: 10px;
  }
  .lamps button {
    min-height: 60px;
    padding: 8px 10px;
    border: 1px solid rgba(255, 255, 255, 0.16);
    border-radius: 14px;
    background: rgba(255, 255, 255, 0.06);
    color: var(--muted);
    font: inherit;
    font-size: 19px;
  }
  .lamps button.on {
    background: var(--warm);
    color: #1b1b1f;
    font-weight: 600;
  }
  .dot {
    display: block;
    width: 100%;
    height: 100%;
    border-radius: 50%;
    background: #6b7280;
  }
  .dot.on {
    background: var(--warm);
  }
  .side {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
  }
  .card {
    background: var(--surface);
    border-radius: 16px;
    padding: 14px 18px;
  }
  .figures {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    margin-top: 6px;
  }
  .figures strong {
    font-size: 40px;
    font-weight: 500;
  }
  .figures small {
    font-size: 20px;
    color: var(--muted);
  }
  .cost {
    font-size: 26px;
    color: var(--warm);
  }
  .vs {
    color: var(--muted);
    font-size: 15px;
  }
  .chart {
    display: flex;
    align-items: flex-end;
    gap: 3px;
    height: 70px;
    margin-top: 10px;
  }
  .chart i {
    flex: 1;
    background: #5f6fc4;
    border-radius: 2px 2px 0 0;
    min-height: 2px;
  }
  .chart i.now {
    background: var(--warm);
  }
  .ticks {
    display: flex;
    justify-content: space-between;
    color: var(--muted);
    font-size: 13px;
    margin-top: 2px;
  }
  .tiles {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
  }
  .tile {
    background: var(--surface);
    border-radius: 14px;
    padding: 10px 14px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .tile span {
    color: var(--muted);
    font-size: 15px;
  }
  .tile strong {
    font-size: 24px;
    font-weight: 500;
  }
  .tile.active strong {
    color: var(--warm);
  }
  .said span {
    color: var(--cool);
    font-size: 14px;
  }
  .said p {
    margin: 4px 0 0;
    font-size: 17px;
  }
  .num {
    font-variant-numeric: tabular-nums;
  }
</style>
