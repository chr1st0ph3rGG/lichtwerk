<script>
  import { text, format } from './i18n.js';
  import { tick } from 'svelte';
  import { ArrowDown, ArrowUp, Check, Film, Folder, Image, Play } from 'lucide-svelte';
  import IconCount from './IconCount.svelte';
  import Preview from './Preview.svelte';
  import VideoPreview from './VideoPreview.svelte';
  import TagThumbnail from './TagThumbnail.svelte';

  let { items, albumMode, open, revision = 0, select = null, selectedIds = null, move = null, moving = false } = $props();
  function cardLabel(item) {
    const name = albumMode && item.source_path ? item.name + ' · ' + item.source_path : item.name;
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

  function measure() {
    if (!grid) return;
    const width = grid.clientWidth;
    const minimum = width < 470 ? 144 : 205;
    columns = Math.max(1, Math.min(7, Math.floor((width + 16) / (minimum + 16))));
    rowHeight = Math.round(((width - 16 * (columns - 1)) / columns) * 0.76 + 72);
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

<div class="gallery-grid" bind:this={grid}
  style:--columns={columns} style:--row-height={rowHeight + 'px'}
  style:padding-top={start * rowHeight + 'px'} style:padding-bottom={(totalRows - end) * rowHeight + 'px'}>
  {#each visible as item (item.id)}
    {@const extensionStart = !albumMode || item.video ? item.name.lastIndexOf('.') : -1}
    {@const title = extensionStart > 0 ? item.name.slice(0, extensionStart) : item.name}
    <div class="media-tile">
      <button class="media-card" class:media-selected={select && selectedIds?.has(item.id)}
        onclick={event => select ? select(item, event.shiftKey) : open(item)}
        aria-label={cardLabel(item)} aria-pressed={select ? selectedIds?.has(item.id) : undefined}>
        <div class="card-image">
          {#if select}
            <span class="media-selection-mark" aria-hidden="true">
              {#if selectedIds?.has(item.id)}<Check size={16} />{/if}
            </span>
          {/if}
          {#if item.video || item.kind === 'video'}
            {@const video = item.video ?? item}
            {#key video.id + '-' + video.version}
              <VideoPreview id={video.id} version={video.version} />
            {/key}
            <span class="image-icon"><Play size={14} fill="currentColor" /></span>
          {:else if albumMode}
            <TagThumbnail id={item.id} {revision} />
            <span class="image-icon"><Folder size={15} /></span>
          {:else}
            {#key item.id + '-' + item.version}
              <Preview id={item.id} version={item.version} kind={item.kind} />
            {/key}
          {/if}
        </div>
        <div class="card-copy">
          <strong title={item.source_path ?? title}>{title}</strong>
          {#if albumMode}
            {#if item.video}
              <IconCount icon={Film} labels={text.videoTotal} count={item.media_count} />
            {:else}
              <IconCount icon={Image} labels={text.photoTotal} count={item.media_count} />
            {/if}
          {/if}
        </div>
      </button>
      {#if move}
        <div class="card-order">
          <button class="icon-button" disabled={moving} aria-label={format(text.earlier, { name: item.name })} onclick={() => move(item,-1)}><ArrowUp size={15} /></button>
          <button class="icon-button" disabled={moving} aria-label={format(text.later, { name: item.name })} onclick={() => move(item,1)}><ArrowDown size={15} /></button>
        </div>
      {/if}
    </div>
  {/each}
</div>
