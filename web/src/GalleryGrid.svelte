<script>
  import { text, format } from './i18n.js';
  import { tick } from 'svelte';
  import { Film, Folder, Play } from 'lucide-svelte';
  import Preview from './Preview.svelte';

  let { items, albumMode, open } = $props();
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
    <button class="media-card" onclick={() => open(item)} aria-label={format(text.openItem, { name: item.name })}>
      <div class="card-image">
        {#if albumMode}
          {#key item.cover_id + '-' + item.cover_version}
            <Preview id={item.cover_id} version={item.cover_version} />
          {/key}
          <span class="image-icon"><Folder size={15} /></span>
        {:else}
          {#key item.id + '-' + item.version}
            <Preview id={item.id} version={item.version} kind={item.kind} />
          {/key}
          {#if item.kind === 'video'}<span class="image-icon"><Play size={14} fill="currentColor" /></span>{/if}
        {/if}
      </div>
      <div class="card-copy">
        <strong title={item.name}>{item.name}</strong>
        <span>{#if albumMode}{item.model_name}{:else if item.kind === 'video'}<Film size={12} /> {text.video}{:else}{text.photo}{/if}</span>
      </div>
    </button>
  {/each}
</div>
