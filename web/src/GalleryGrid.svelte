<script>
  import { text, format, mediaTitle, formatDuration } from './i18n.js';
  import { tick } from 'svelte';
  import { SvelteMap } from 'svelte/reactivity';
  import { ArrowDown, ArrowUp, Check, CirclePlay, Image, Images, Video } from 'lucide-svelte';
  import IconCount from './IconCount.svelte';
  import Preview from './Preview.svelte';
  import VideoPreview from './VideoPreview.svelte';
  import TagThumbnail from './TagThumbnail.svelte';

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

  function cardLabel(item) {
    let name = item.name;
    if (albumMode) {
      if (item.site_name) name += ' · ' + item.site_name;
      if (item.source_path) name += ' · ' + item.source_path;
    }
    return format(select ? text.selectItem : text.openItem, { name });
  }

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
    {@const title = !albumMode || item.video ? mediaTitle(item.name) : item.name}
    {@const video = item.video ?? (item.kind === 'video' ? item : null)}
    {@const videoKey = video ? video.id + '-' + video.version : null}
    {@const duration = videoKey ? durations.get(videoKey) : undefined}
    <div class="media-tile">
      <button
        class="media-card"
        class:media-selected={select && selectedIds?.has(item.id)}
        onclick={(event) => (select ? select(item, event.shiftKey) : open(item))}
        aria-label={cardLabel(item)}
        aria-pressed={select ? selectedIds?.has(item.id) : undefined}
      >
        <div class="card-image">
          {#if select}
            <span class="media-selection-mark" aria-hidden="true">
              {#if selectedIds?.has(item.id)}<Check size={16} />{/if}
            </span>
          {/if}
          {#if video}
            {#key videoKey}
              <VideoPreview
                id={video.id}
                version={video.version}
                onduration={item.video ? (seconds) => durations.set(videoKey, seconds) : undefined}
              />
            {/key}
            <span class="image-icon"><Video size={15} /></span>
          {:else if albumMode}
            <TagThumbnail id={item.id} {revision} site={item.site_id ?? null} />
            <span class="image-icon"><Image size={15} /></span>
          {:else}
            {#key item.id + '-' + item.version}
              <Preview id={item.id} version={item.version} kind={item.kind} />
            {/key}
          {/if}
        </div>
        <div class="card-copy">
          <strong title={item.source_path ?? title}>{title}</strong>
          {#if albumMode}
            {#if item.site_name}<span class="site-name">{item.site_name}</span>{/if}
            {#if item.video}
              {#if duration !== undefined}
                {@const time = formatDuration(duration)}
                <span class="icon-count" role="img" aria-label={format(text.videoDuration, { time })}>
                  <CirclePlay size={14} aria-hidden="true" />
                  <span aria-hidden="true">{time}</span>
                </span>
              {/if}
            {:else}
              <IconCount icon={Images} labels={text.photoTotal} count={item.media_count} />
            {/if}
          {/if}
        </div>
      </button>
      {#if move}
        <div class="card-order">
          <button
            class="icon-button"
            disabled={moving}
            aria-label={format(text.earlier, { name: item.name })}
            onclick={() => move(item, -1)}
          >
            <ArrowUp size={15} />
          </button>
          <button
            class="icon-button"
            disabled={moving}
            aria-label={format(text.later, { name: item.name })}
            onclick={() => move(item, 1)}
          >
            <ArrowDown size={15} />
          </button>
        </div>
      {/if}
    </div>
  {/each}
</div>
