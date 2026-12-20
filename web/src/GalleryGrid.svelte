<script>
  import { text, format, countLabel } from './i18n.js';
  import { tick } from 'svelte';
  import { ArrowDown, ArrowUp, Check, Film, Folder, Play } from 'lucide-svelte';
  import Preview from './Preview.svelte';
  import PhotoActions from './PhotoActions.svelte';
  import TagThumbnail from './TagThumbnail.svelte';

  let { items, albumMode, open, onthumbnail, revision = 0, select = null, selectedIds = null, move = null, moving = false } = $props();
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
          {#if item.video}
            <Preview id={item.video.id} version={item.video.version} kind="video" />
            <span class="image-icon"><Play size={14} fill="currentColor" /></span>
          {:else if albumMode}
            <TagThumbnail id={item.id} {revision} />
            <span class="image-icon"><Folder size={15} /></span>
          {:else}
            {#key item.id + '-' + item.version}
              <Preview id={item.id} version={item.version} kind={item.kind} />
            {/key}
            {#if item.kind === 'video'}<span class="image-icon"><Play size={14} fill="currentColor" /></span>{/if}
          {/if}
        </div>
        <div class="card-copy">
          <strong title={item.source_path ?? item.name}>{item.name}</strong>
          <span>{#if albumMode}
            {#if item.video}<Film size={12} />{/if}{countLabel(text.mediaTotal, item.media_count)}
          {:else if item.kind === 'video'}<Film size={12} /> {text.video}{:else}{text.photo}{/if}</span>
        </div>
      </button>
      {#if !albumMode && !select && !move && item.kind === 'image'}
        <PhotoActions onchoose={() => onthumbnail(item)} />
      {/if}
      {#if move}
        <div class="card-order">
          <button class="icon-button" disabled={moving} aria-label={format(text.earlier, { name: item.name })} onclick={() => move(item,-1)}><ArrowUp size={15} /></button>
          <button class="icon-button" disabled={moving} aria-label={format(text.later, { name: item.name })} onclick={() => move(item,1)}><ArrowDown size={15} /></button>
        </div>
      {/if}
    </div>
  {/each}
</div>
