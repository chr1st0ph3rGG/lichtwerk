<script>
  import { Album, ArrowDown, Images, Search, Settings2 } from 'lucide-svelte';
  import { countLabel, text } from './i18n.js';
  import { api } from './api.svelte.js';
  import { route, patch, openAlbum, openPage } from './router.svelte.js';
  import { tagStore, remember } from './tagStore.svelte.js';
  import GalleryGrid from './GalleryGrid.svelte';
  import SortSelect from './SortSelect.svelte';
  import FilterPanel from './FilterPanel.svelte';

  let {
    gallery,
    selection,
    activeTag,
    bulkMessage = '',
    pending = false,
    error = '',
    setError,
    onclearstatus,
    onshowasset,
    onopenbulk
  } = $props();
  let reordering = $state(false);
  let moving = $state(false);
  let filters = $state(false);

  const items = $derived(gallery.items);
  const next = $derived(gallery.next);
  const loading = $derived(gallery.loading);
  const albumMode = $derived(gallery.albumMode);
  const selecting = $derived(selection.active);
  const selectedIds = $derived(selection.ids);
  const currentSort = $derived(route.sort);
  const coverRevision = $derived(tagStore.coverRevision);
  const canReorder = $derived(
    activeTag &&
      route.album === null &&
      !albumMode &&
      !currentSort &&
      !selecting &&
      !route.query &&
      !route.kind &&
      !route.tags.length &&
      route.personFilter === null
  );

  // A new view leaves manual reordering.
  $effect(() => {
    void [route.page, route.album, route.site, route.person, route.tag, route.view];
    reordering = false;
  });

  // Prepare the album's large previews while it is being browsed so opening
  // a photo from the album does not wait for generation.
  $effect(() => {
    void coverRevision;
    const album = route.album;
    if (album === null || pending || route.legacy) return;
    const site = route.page === 'sites' && route.site !== null ? route.site : null;
    const path = site === null ? `/albums/${album}/previews` : `/sites/${site}/albums/${album}/previews`;
    const controller = new AbortController();
    api(path, { body: {}, signal: controller.signal }).catch(() => {});
    return () => controller.abort();
  });

  function resetFilters() {
    patch({ kind: null, q: null, tags: null, person: null });
  }

  function switchProfileView(view) {
    patch({ view: view === 'media' ? 'media' : null, kind: null, q: null, tags: null, person: null });
  }

  function toggleSelectionMode() {
    if (selecting) selection.stop();
    else {
      reordering = false;
      onclearstatus?.();
      selection.start();
    }
  }

  function open(item) {
    if (albumMode && !item.video) {
      const contextSite = route.page === 'sites' && route.album === null ? route.site : null;
      openAlbum(item, contextSite);
    } else onshowasset(item.video ?? item);
  }

  function orderPath() {
    const site = route.page === 'sites' && route.site !== null && route.album !== null ? route.site : null;
    return site === null ? `/tags/${activeTag.id}/order` : `/sites/${site}/albums/${activeTag.id}/order`;
  }

  async function moveItem(item, direction) {
    if (moving) return;
    moving = true;
    try {
      remember(await api(orderPath(), { body: { media_id: item.id, direction } }));
      await gallery.load(false);
    } catch (cause) {
      setError(cause.message);
    } finally {
      moving = false;
    }
  }

  async function resetOrder() {
    try {
      remember(await api(orderPath(), { body: {} }));
      reordering = false;
      await gallery.load(false);
    } catch (cause) {
      setError(cause.message);
    }
  }
</script>

{#if route.person !== null && route.album === null}
  <div class="tabs profile-tabs" aria-label={text.personView}>
    <button class:active={route.view === 'albums'} onclick={() => switchProfileView('albums')}>
      {text.albums}
    </button>
    <button class:active={route.view === 'media'} onclick={() => switchProfileView('media')}>
      {text.media}
    </button>
  </div>
{/if}
<div class="toolbar">
  {#if !albumMode && route.album === null}
    <div class="tabs" aria-label={text.mediaType}>
      <button class:active={route.kind === ''} onclick={() => patch({ kind: null })}>{text.all}</button>
      <button class:active={route.kind === 'image'} onclick={() => patch({ kind: 'image' })}>
        {text.photos}
      </button>
      <button class:active={route.kind === 'video'} onclick={() => patch({ kind: 'video' })}>
        {text.videos}
      </button>
    </div>
  {/if}
  <label class="search">
    <Search size={18} /><input
      type="search"
      placeholder={albumMode ? text.searchAlbums : text.searchMedia}
      aria-label={albumMode ? text.searchAlbums : text.searchMedia}
      value={route.query}
      oninput={(event) => patch({ q: event.currentTarget.value })}
    />
  </label>
  <SortSelect
    value={currentSort}
    onchange={(value) => {
      patch({ sort: value || null });
      reordering = false;
    }}
  />
  {#if !albumMode && (items.length || selecting)}
    <button class="secondary" aria-pressed={selecting} onclick={toggleSelectionMode}>
      {selecting ? text.doneSelecting : text.selectMedia}
    </button>
  {/if}
  <button
    class="secondary filters-toggle"
    class:pressed={filters}
    aria-expanded={filters}
    onclick={() => (filters = !filters)}
  >
    <Settings2 size={17} />
    {text.filters}{route.tags.length + Number(route.personFilter !== null)
      ? ' (' + (route.tags.length + Number(route.personFilter !== null)) + ')'
      : ''}
  </button>
</div>
<FilterPanel open={filters} {setError} />
{#if bulkMessage}<p class="bulk-tag-status" role="status">{bulkMessage}</p>{/if}
{#if selecting && !albumMode && items.length}
  <div class="bulk-selection-bar">
    <strong aria-live="polite">{countLabel(text.selectionCount, selectedIds.size)}</strong>
    <button class="secondary" onclick={() => selection.selectLoaded(items)} disabled={loading}>
      {text.selectLoaded}
    </button>
    <button class="secondary" onclick={selection.clear} disabled={!selectedIds.size}>
      {text.clearSelection}
    </button>
    <button class="primary" onclick={() => onopenbulk([...selectedIds])} disabled={!selectedIds.size || loading}>
      {text.tagSelection}
    </button>
  </div>
{/if}
{#if items.length}
  {#if canReorder}
    <div class="ordering-actions">
      <button class="secondary" onclick={() => (reordering = !reordering)}>
        {reordering ? text.doneReordering : text.reorder}
      </button>
      {#if reordering && activeTag.manual_order}<button class="secondary" onclick={resetOrder}>
          {text.resetOrder}
        </button>{/if}
    </div>
  {/if}
  <GalleryGrid
    {items}
    {albumMode}
    {open}
    revision={coverRevision}
    select={selecting && !albumMode ? (item, extend) => selection.select(items, item, extend) : null}
    {selectedIds}
    move={canReorder && reordering ? moveItem : null}
    {moving}
  />
  {#if next}
    <div class="load-more">
      <button class="secondary" disabled={loading} onclick={() => gallery.load(true)}>
        <ArrowDown size={16} />
        {loading ? text.loading : text.loadMore}
      </button>
    </div>
  {/if}
{:else if loading || pending}
  <p class="empty" aria-live="polite">{text.loadingGallery}</p>
{:else if !error}
  <section class="empty">
    {#if albumMode}<Album size={32} strokeWidth={1.3} />{:else}<Images size={32} strokeWidth={1.3} />{/if}
    <h2>{albumMode ? text.noAlbums : text.noMedia}</h2>
    {#if route.query || route.tags.length || route.personFilter !== null || route.kind}
      <button class="secondary" onclick={resetFilters}>{text.resetFilters}</button>
    {:else if route.person === null && route.album === null && route.page !== 'sites'}
      <button class="secondary" onclick={() => openPage('import')}>{text.goToImport}</button>
    {/if}
  </section>
{/if}
