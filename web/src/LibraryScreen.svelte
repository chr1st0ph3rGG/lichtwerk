<script>
  import { text, countLabel } from './i18n.js';
  import { tick, untrack } from 'svelte';
  import { CircleAlert, Database, Images, RefreshCw, Settings2, Tag, X } from 'lucide-svelte';
  import { api, session } from './api.svelte.js';
  import { createGallery } from './gallery.svelte.js';
  import { createSelection } from './selection.svelte.js';
  import { route, patch, goToParent, openPage, openDirectoryTag } from './router.svelte.js';
  import { tagStore, refreshOptions, remember, bumpCover } from './tagStore.svelte.js';
  import LibraryShell from './LibraryShell.svelte';
  import GalleryView from './GalleryView.svelte';
  import AlbumTags from './AlbumTags.svelte';
  import IconCount from './IconCount.svelte';
  import BulkTagEditor from './BulkTagEditor.svelte';
  import LabelEditor from './LabelEditor.svelte';
  import MediaViewer from './MediaViewer.svelte';
  import SettingsModal from './SettingsModal.svelte';
  import RebuildCatalogDialog from './RebuildCatalogDialog.svelte';
  import TagDirectory from './TagDirectory.svelte';
  import TagThumbnail from './TagThumbnail.svelte';
  import TagEditor from './TagEditor.svelte';
  import ImportPage from './ImportPage.svelte';

  let { monitor, scanRevision, rebuildRevision, error, setError, onlogout } = $props();
  const authRequired = $derived(session.required);
  const page = $derived(route.page);
  const scan = $derived(monitor.status);
  // Tags by id back the header of the album, person, or tag the URL names.
  // Lists and directories fill the cache while browsing; a shared link that
  // names an unseen tag resolves it through /tags/{id}. A failed lookup stores
  // null.
  const known = $derived(tagStore.known);
  const options = $derived(tagStore.options);
  const coverRevision = $derived(tagStore.coverRevision);
  const album = $derived(route.album === null ? null : (known[route.album] ?? null));
  const profile = $derived(route.person === null ? null : (known[route.person] ?? null));
  const openedTag = $derived(route.tag === null ? null : (known[route.tag] ?? null));
  const namedIds = () =>
    [route.album, route.person, route.tag, route.personFilter, ...route.tags].filter((id) => id !== null);
  const pending = $derived(namedIds().some((id) => known[id] === undefined));
  const missing = $derived([route.album, route.person, route.tag].some((id) => id !== null && known[id] === null));
  const resolving = new Set();
  let bulkMessage = $state('');
  let overlay = $state(null);
  const selection = createSelection();
  const selecting = $derived(selection.active);
  const activeTag = $derived(album ?? openedTag ?? profile);
  const gallery = createGallery({
    enabled: () => session.status === 'active' && !pending && !missing,
    activeTag: () => activeTag,
    onReload: selection.clear,
    setError: (message) => setError(message),
    onProfileRestored: (scroll) => {
      tick().then(() => window.scrollTo(0, scroll));
    }
  });
  const items = $derived(gallery.items);
  const next = $derived(gallery.next);
  const loading = $derived(gallery.loading);
  const isGallery = $derived(gallery.visible);
  const viewerItems = $derived(gallery.viewerItems);
  const mediaIndex = $derived(
    overlay?.type === 'asset' ? viewerItems.findIndex((item) => item.id === overlay.item.id) : -1
  );
  const parentLabel = $derived(
    route.album !== null && route.person !== null
      ? (profile?.name ?? text.people)
      : route.album !== null
        ? text.allAlbums
        : route.tag !== null
          ? text.tags
          : text.allPeople
  );
  const title = $derived(
    activeTag?.name ??
      { media: text.allMedia, albums: text.albums, people: text.people, tags: text.tags, import: text.import }[page]
  );
  let seenScan = untrack(() => scanRevision);
  let seenRebuild = untrack(() => rebuildRevision);

  // Another view leaves selection mode and closes overlays. This also covers
  // the browser buttons, which change the route without calling a handler.
  $effect(() => {
    void [route.page, route.album, route.person, route.tag, route.view];
    selection.stop();
    bulkMessage = '';
    overlay = null;
    setError('');
  });

  $effect(() => {
    if (session.status !== 'active') return;
    for (const id of namedIds()) {
      if (known[id] !== undefined || resolving.has(id)) continue;
      resolving.add(id);
      api('/tags/' + id)
        .then((tag) => remember(tag))
        .catch((cause) => {
          if (!namedIds().includes(id)) return;
          setError(cause.message);
          if (route.album === id || route.person === id || route.tag === id) tagStore.known[id] = null;
          else if (route.personFilter === id) patch({ person: null });
          else if (route.tags.includes(id)) patch({ tags: route.tags.filter((entry) => entry !== id) });
        })
        .finally(() => resolving.delete(id));
    }
  });

  $effect(() => {
    const revision = scanRevision;
    if (revision === seenScan) return;
    seenScan = revision;
    if (rebuildRevision !== seenRebuild) {
      seenRebuild = rebuildRevision;
      selection.stop();
      overlay = null;
    }
    if (isGallery && !selecting && !pending && !missing) gallery.load(false);
  });

  function selectionKeys(event) {
    if (!overlay && !loading) selection.handleKey(event, items);
  }

  async function bulkApplied(changed) {
    bulkMessage = countLabel(text.bulkChanged, changed);
    overlay = null;
    selection.clear();
    bumpCover();
    await gallery.load(false);
    refreshOptions().catch((cause) => setError(cause.message));
  }

  function showAsset(item) {
    overlay = { type: 'asset', item: { ...item } };
  }

  function showEditor(type, item) {
    overlay = { type, item };
  }

  async function stepMedia(direction) {
    if (mediaIndex < 0) return;
    const current = overlay;
    const index = mediaIndex + direction;
    if (index === viewerItems.length && next) {
      if (loading) return;
      await gallery.load(true);
      if (overlay !== current) return;
    }
    const item = viewerItems[index];
    if (item) showAsset(item.video ?? item);
  }

  async function createTag(name) {
    const tag = await api('/tags', { body: { name } });
    openDirectoryTag(tag);
    refreshOptions().catch((cause) => setError(cause.message));
  }

  function navigatePage(destination) {
    if (destination === 'import' && page === 'import') monitor.refresh();
    openPage(destination);
  }

  function openModal(node) {
    node.showModal();
  }
</script>

<svelte:window onkeydown={selectionKeys} />

<LibraryShell
  {activeTag}
  {parentLabel}
  {authRequired}
  {options}
  {scan}
  {onlogout}
  onopensettings={() => (overlay = { type: 'settings' })}
  onnavigate={navigatePage}
/>

<main class="content">
  <div class="heading-row">
    <div class="heading">
      {#if activeTag}<div class="heading-thumbnail">
          <TagThumbnail id={activeTag.id} revision={coverRevision} />
        </div>{/if}
      <h1>{title}</h1>
      {#if album?.media_count != null}
        <p><IconCount icon={Images} labels={text.photoTotal} count={album.media_count} /></p>
      {/if}
      {#if album}
        <AlbumTags albumId={album.id} revision={scanRevision} />
      {/if}
      {#if activeTag?.description}<p class="tag-description">{activeTag.description}</p>{/if}
      {#if page === 'media'}<p>{text.mediaDescription}</p>{/if}
      {#if profile && route.album === null}
        <p>
          {#if profile.album_count != null}
            {countLabel(text.albumTotal, profile.album_count)} · {countLabel(text.videoTotal, profile.video_count)}
          {:else}{text.personDescription}{/if}
        </p>
      {/if}
      {#if page === 'import'}<p>{text.importDescription}</p>{/if}
    </div>
    {#if activeTag}
      <div class="heading-actions">
        {#if album}<button class="secondary" onclick={() => showEditor('album', album)}>
            <Tag size={17} />
            {text.assignments}
          </button>{/if}
        <button class="secondary" onclick={() => showEditor('tag', activeTag)}>
          <Settings2 size={17} />
          {text.editTag}
        </button>
      </div>
    {:else if page === 'import'}
      <div class="heading-actions">
        <button
          class="secondary"
          onclick={() => (overlay = { type: 'rebuild' })}
          disabled={monitor.busy || monitor.active}
        >
          <Database size={17} />
          {text.rebuildCatalog}
        </button>
        <button class="primary" onclick={monitor.start} disabled={monitor.busy || monitor.active}>
          <RefreshCw size={17} />
          {text.startScan}
        </button>
      </div>
    {/if}
  </div>

  {#if error}<p class="error" role="alert"><CircleAlert size={18} /> {error}</p>{/if}
  {#if isGallery}
    {#if missing}
      <section class="empty">
        <CircleAlert size={32} strokeWidth={1.3} />
        <h2>{text.errors.not_found}</h2>
        <button class="secondary" onclick={goToParent}>{parentLabel}</button>
      </section>
    {:else}
      <GalleryView
        {gallery}
        {selection}
        {activeTag}
        {bulkMessage}
        {pending}
        {error}
        {setError}
        onclearstatus={() => (bulkMessage = '')}
        onshowasset={showAsset}
        onopenbulk={(ids) => (overlay = { type: 'bulk', ids })}
      />
    {/if}
  {:else if page === 'people' || page === 'tags'}
    {#key page}
      <TagDirectory revision={coverRevision} {scanRevision} peopleOnly={page === 'people'} oncreate={createTag} />
    {/key}
  {:else if page === 'import'}
    <ImportPage {scan} {monitor} />
  {/if}
</main>

{#if overlay?.type === 'bulk'}
  <BulkTagEditor ids={overlay.ids} onclose={() => (overlay = null)} onapplied={bulkApplied} />
{/if}

{#if overlay?.type === 'asset'}
  <MediaViewer
    item={overlay.item}
    onclose={() => (overlay = null)}
    onstep={stepMedia}
    previous={mediaIndex > 0}
    next={mediaIndex >= 0 && (mediaIndex < viewerItems.length - 1 || !!next)}
  />
{:else if overlay?.type === 'tag' || overlay?.type === 'album'}
  <dialog use:openModal onclose={() => (overlay = null)} aria-labelledby="dialog-title">
    <div class="album-dialog">
      <div class="dialog-panel">
        <div class="dialog-heading">
          <h2 id="dialog-title">{overlay.item.name}</h2>
          <button
            class="icon-button"
            aria-label={text.close}
            onclick={(event) => event.currentTarget.closest('dialog').close()}
          >
            <X size={20} />
          </button>
        </div>
        {#key overlay.type + overlay.item.id}
          {#if overlay.type === 'tag'}
            <TagEditor tag={overlay.item} revision={coverRevision} />
          {:else}
            <LabelEditor target={overlay.type} id={overlay.item.id} />
          {/if}
        {/key}
      </div>
    </div>
  </dialog>
{/if}
{#if overlay?.type === 'settings'}
  <SettingsModal onclose={() => (overlay = null)} />
{/if}
{#if page === 'import' && overlay?.type === 'rebuild'}
  <RebuildCatalogDialog
    onclose={() => (overlay = null)}
    onrebuild={monitor.rebuild}
    disabled={monitor.busy || monitor.active}
  />
{/if}
