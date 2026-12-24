<script>
  import { tick } from 'svelte';
  import { SvelteMap } from 'svelte/reactivity';
  import AlbumCard from './AlbumCard.svelte';
  import PhotoCard from './PhotoCard.svelte';
  import VideoCard from './VideoCard.svelte';

  let {
    items,
    albumMode,
    open,
    revision = 0,
    select = null,
    selectedIds = null,
    move = null,
    moving = false
  } = $props();
  const durations = new SvelteMap();

  let grid = $state();
  let columns = $state(1);
  let rowHeight = $state(270);
  let first = $state(0);
  let visibleRows = $state(6);
  let totalRows = $derived(Math.ceil(items.length / columns));
  let start = $derived(Math.min(first, totalRows));
  let end = $derived(Math.min(totalRows, start + visibleRows));
  let visible = $derived(items.slice(start * columns, end * columns));

  // Album tag ids and standalone video media ids can coincide, and two site
  // albums can share one album tag id, so keys include the logical card kind
  // and resolved site.
  function key(item) {
    if (item.video) return 'v' + item.id;
    if (item.site_id != null) return 'a' + item.site_id + ':' + item.id;
    return (albumMode ? 'a' : 'm') + item.id;
  }

  function measure() {
    if (!grid) return;
    const width = grid.clientWidth;
    const minimum = width < 470 ? 144 : 205;
    columns = Math.max(1, Math.min(7, Math.floor((width + 16) / (minimum + 16))));
    // Classic 2:3 portrait photo cards, plus the 55px copy row and 16px grid gap.
    rowHeight = Math.round(((width - 16 * (columns - 1)) / columns) * 1.5 + 72);
    const top = grid.getBoundingClientRect().top;
    first = Math.max(0, Math.floor(-top / rowHeight) - 2);
    visibleRows = Math.ceil(window.innerHeight / rowHeight) + 6;
  }

  $effect(() => {
    if (!grid) return;
    const observer = new ResizeObserver(measure);
    observer.observe(grid);
    window.addEventListener('scroll', measure, { passive: true });
    window.addEventListener('resize', measure);
    tick().then(measure);
    return () => {
      observer.disconnect();
      window.removeEventListener('scroll', measure);
      window.removeEventListener('resize', measure);
    };
  });
</script>

<div
  class="gallery-grid"
  bind:this={grid}
  style:--columns={columns}
  style:--row-height={rowHeight + 'px'}
  style:padding-top={start * rowHeight + 'px'}
  style:padding-bottom={(totalRows - end) * rowHeight + 'px'}
>
  {#each visible as item (key(item))}
    {@const video = item.video ?? (item.kind === 'video' ? item : null)}
    {@const videoKey = video ? video.id + '-' + video.version : null}
    {@const selected = Boolean(select && selectedIds?.has(item.id))}
    {#if video}
      <VideoCard
        {item}
        {video}
        duration={durations.get(videoKey)}
        onduration={(seconds) => durations.set(videoKey, seconds)}
        {open}
        {select}
        {selected}
        {move}
        {moving}
      />
    {:else if albumMode}
      <AlbumCard {item} {open} {select} {selected} {move} {moving} {revision} />
    {:else}
      <PhotoCard {item} {open} {select} {selected} {move} {moving} />
    {/if}
  {/each}
</div>
