<script>
  import { text, countLabel } from './i18n.js';
  import { tick, untrack } from 'svelte';
  import { Album, ChevronRight, CircleAlert, Database, Images, RefreshCw, Settings2, Tag, X } from 'lucide-svelte';
  import { api, session } from './api.svelte.js';
  import { createGallery } from './gallery.svelte.js';
  import { createSelection } from './selection.svelte.js';
  import {
    albumPath,
    historyNavigation,
    navigate,
    openDirectoryTag,
    openPage,
    pagePath,
    patch,
    restoreScrollForEntry,
    route
  } from './router.svelte.js';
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
  // Tags by id back the header of the album, site, person, or tag the URL
  // names. Lists and directories fill the cache while browsing; a shared
  // link resolves unseen ids through the dedicated endpoint. Failed lookups
  // store null.
  const known = $derived(tagStore.known);
  const coverRevision = $derived(tagStore.coverRevision);
  const album = $derived.by(() => {
    if (route.album === null) return null;
    const tag = known[route.album];
    if (!tag) return tag ?? null;
    if (tag.namespace && tag.namespace !== 'album') return null;
    return tag;
  });
  const site = $derived(route.site !== null && known[route.site]?.namespace === 'site' ? known[route.site] : null);
  const profile = $derived(route.person === null ? null : (known[route.person] ?? null));
  const openedTag = $derived(route.tag === null ? null : (known[route.tag] ?? null));
  const activeTag = $derived(
    route.legacy ? null : (album ?? openedTag ?? profile ?? (page === 'sites' && route.album === null ? site : null))
  );
  let bulkMessage = $state('');
  let overlay = $state(null);
  let membership = $state({ key: '', checking: false, invalid: false, media_count: null });
  let legacyStatus = $state('idle');
  let standaloneStatus = $state('idle');
  let standaloneSites = $state([]);
  const selection = createSelection();
  const selecting = $derived(selection.active);
  const siteAlbum = $derived(route.page === 'sites' && route.site !== null && route.album !== null);
  const standaloneAlbum = $derived(route.page === 'albums' && route.album !== null);
  const standaloneChoice = $derived(standaloneAlbum && standaloneStatus === 'multi');
  const membershipKey = $derived(siteAlbum ? `${route.site}:${route.album}` : '');
  const albumMediaCount = $derived(
    siteAlbum
      ? membership.key === membershipKey && !membership.checking
        ? membership.media_count
        : null
      : (album?.media_count ?? null)
  );

  function resolutionTargets() {
    if (route.legacy) return [];
    const targets = [];
    const add = (id, path, role) => {
      if (id !== null && !targets.some((target) => target.id === id)) {
        targets.push({ id, path, role });
      }
    };
    if (route.site !== null) add(route.site, `/tags/${route.site}`, 'site');
    if (route.person !== null) add(route.person, `/tags/${route.person}`, 'person');
    if (route.tag !== null) add(route.tag, `/tags/${route.tag}`, 'tag');
    if (route.personFilter !== null) {
      add(route.personFilter, `/tags/${route.personFilter}`, 'personFilter');
    }
    for (const tag of route.tags) add(tag, `/tags/${tag}`, 'tagFilter');
    return targets;
  }

  const targets = $derived(resolutionTargets());
  const pending = $derived(
    (route.legacy && legacyStatus !== 'missing') ||
      targets.some((target) => known[target.id] === undefined) ||
      (siteAlbum && (membership.key !== membershipKey || membership.checking)) ||
      (standaloneAlbum && standaloneStatus !== 'ready' && standaloneStatus !== 'missing')
  );
  const missing = $derived(
    (route.legacy && legacyStatus === 'missing') ||
      (route.site !== null &&
        known[route.site] !== undefined &&
        (known[route.site] === null || known[route.site].namespace !== 'site')) ||
      (route.page !== 'sites' &&
        route.album !== null &&
        !route.legacy &&
        known[route.album] !== undefined &&
        (known[route.album] === null ||
          (known[route.album].namespace != null && known[route.album].namespace !== 'album'))) ||
      (route.person !== null && !route.legacy && known[route.person] === null) ||
      (route.tag !== null && known[route.tag] === null) ||
      (siteAlbum && membership.key === membershipKey && membership.invalid)
  );
  const gallery = createGallery({
    enabled: () => session.status === 'active' && !route.legacy && !pending && !missing,
    activeTag: () => activeTag,
    onReload: selection.clear,
    setError: (message) => setError(message)
  });
  const items = $derived(gallery.items);
  const next = $derived(gallery.next);
  const loading = $derived(gallery.loading);
  const isGallery = $derived(gallery.visible);
  const viewerItems = $derived(gallery.viewerItems);
  const mediaIndex = $derived(
    overlay?.type === 'asset' ? viewerItems.findIndex((item) => item.id === overlay.item.id) : -1
  );
  const fallback = $derived.by(() => {
    if (route.album !== null) {
      if (route.site !== null) {
        return site
          ? { path: pagePath({ page: 'sites', id: route.site }), label: site.name }
          : { path: '/sites', label: text.sites };
      }
      return { path: '/albums', label: text.allAlbums };
    }
    if (route.tag !== null) return { path: '/tags', label: text.tags };
    if (route.person !== null) return { path: '/people', label: text.allPeople };
    if (route.site !== null) return { path: '/sites', label: text.sites };
    return { path: '/', label: text.allMedia };
  });
  const title = $derived(
    activeTag?.name ??
      {
        media: text.allMedia,
        albums: text.albums,
        people: text.people,
        sites: text.sites,
        tags: text.tags,
        import: text.import
      }[page]
  );
  const pendingScroll = $derived(historyNavigation.entry === route.entry ? historyNavigation.pendingScroll : null);
  const resolving = new Set();
  let seenScan = untrack(() => scanRevision);
  let seenRebuild = untrack(() => rebuildRevision);

  // Another view leaves selection mode and closes overlays. This also covers
  // the browser buttons, which change the route without calling a handler.
  $effect(() => {
    void [route.page, route.album, route.site, route.person, route.tag, route.view];
    selection.stop();
    bulkMessage = '';
    overlay = null;
    setError('');
  });

  $effect(() => {
    if (session.status !== 'active') return;
    for (const target of targets) {
      if (known[target.id] !== undefined || resolving.has(target.id)) continue;
      resolving.add(target.id);
      api(target.path)
        .then((tag) => remember(tag))
        .catch((cause) => {
          const current = resolutionTargets().find((entry) => entry.id === target.id);
          if (!current) return;
          setError(cause.message);
          if (['site', 'album', 'person', 'tag'].includes(current.role)) {
            tagStore.known[target.id] = null;
          } else if (current.role === 'personFilter') {
            patch({ person: null });
          } else if (current.role === 'tagFilter') {
            patch({ tags: route.tags.filter((entry) => entry !== target.id) });
          }
        })
        .finally(() => resolving.delete(target.id));
    }
  });

  $effect(() => {
    if (!route.legacy) {
      legacyStatus = 'idle';
      return;
    }
    if (session.status !== 'active' || route.album === null) return;
    const controller = new AbortController();
    legacyStatus = 'loading';
    api(`/albums/${route.album}`, { signal: controller.signal })
      .then((detail) => {
        if (controller.signal.aborted) return;
        remember(detail);
        navigate(albumPath(detail) + location.search, { replace: true });
      })
      .catch((cause) => {
        if (controller.signal.aborted) return;
        legacyStatus = 'missing';
        setError(cause.message);
      });
    return () => controller.abort();
  });

  $effect(() => {
    if (session.status !== 'active' || !siteAlbum) {
      if (membership.key !== '') {
        membership = { key: '', checking: false, invalid: false, media_count: null };
      }
      return;
    }
    const key = membershipKey;
    const controller = new AbortController();
    membership = { key, checking: true, invalid: false, media_count: null };
    api(`/sites/${route.site}/albums/${route.album}`, { signal: controller.signal })
      .then((detail) => {
        if (controller.signal.aborted) return;
        const tag = { ...detail };
        delete tag.media_count;
        delete tag.site_ids;
        delete tag.sites;
        remember(tag);
        membership = {
          key,
          checking: false,
          invalid: false,
          media_count: detail.media_count ?? null
        };
      })
      .catch((cause) => {
        if (controller.signal.aborted) return;
        setError(cause.message);
        membership = { key, checking: false, invalid: true, media_count: null };
      });
    return () => controller.abort();
  });

  $effect(() => {
    if (session.status !== 'active' || !standaloneAlbum) {
      standaloneStatus = 'idle';
      standaloneSites = [];
      return;
    }
    const albumId = route.album;
    const controller = new AbortController();
    standaloneStatus = 'loading';
    standaloneSites = [];
    api(`/albums/${albumId}`, { signal: controller.signal })
      .then((detail) => {
        if (controller.signal.aborted) return;
        const sites =
          Array.isArray(detail.sites) && detail.sites.length
            ? detail.sites
            : (detail.site_ids ?? []).map((id) => ({
                id,
                name: tagStore.known[id]?.name ?? `#${id}`
              }));
        remember(detail);
        if (sites.length === 1) {
          standaloneStatus = 'redirect';
          navigate(albumPath(detail, sites[0].id) + location.search, { replace: true });
        } else if (sites.length > 1) {
          standaloneSites = sites;
          standaloneStatus = 'multi';
        } else {
          standaloneStatus = 'ready';
        }
      })
      .catch((cause) => {
        if (controller.signal.aborted) return;
        standaloneStatus = 'missing';
        tagStore.known[albumId] = null;
        setError(cause.message);
      });
    return () => controller.abort();
  });

  $effect(() => {
    if (!isGallery || pending || missing || loading || pendingScroll === null) return;
    const entry = route.entry;
    tick().then(() => restoreScrollForEntry(entry));
  });

  $effect(() => {
    const revision = scanRevision;
    if (revision === seenScan) return;
    seenScan = revision;
    if (rebuildRevision !== seenRebuild) {
      seenRebuild = rebuildRevision;
      selection.stop();
      overlay = null;
      gallery.clearCache();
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
    overlay = {
      type,
      item,
      site: type === 'tag' && item?.namespace === 'album' && siteAlbum ? route.site : null
    };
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

  function openFallback() {
    navigate(fallback.path);
    window.scrollTo(0, 0);
  }

  function openModal(node) {
    node.showModal();
  }
</script>

<svelte:window onkeydown={selectionKeys} />

<LibraryShell
  {authRequired}
  {scan}
  {onlogout}
  onopensettings={() => (overlay = { type: 'settings' })}
  onnavigate={navigatePage}
/>

<main class="content">
  <div class="heading-row">
    <div class="heading">
      {#if activeTag}<div class="heading-thumbnail">
          <TagThumbnail
            id={activeTag.id}
            revision={coverRevision}
            site={siteAlbum && activeTag.namespace === 'album' ? route.site : null}
          />
        </div>{/if}
      <h1>{title}</h1>
      {#if albumMediaCount != null}
        <p><IconCount icon={Images} labels={text.photoTotal} count={albumMediaCount} /></p>
      {/if}
      {#if page === 'sites' && route.album === null && site?.album_count != null}
        <p><IconCount icon={Album} labels={text.albumTotal} count={site.album_count} /></p>
      {/if}
      {#if album}
        <AlbumTags albumId={album.id} revision={scanRevision} site={siteAlbum ? route.site : null} />
      {/if}
      {#if activeTag?.description}<p class="tag-description">{activeTag.description}</p>{/if}
      {#if page === 'media'}<p>{text.mediaDescription}</p>{/if}
      {#if profile && route.album === null && !route.legacy}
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
        <button class="secondary" onclick={openFallback}>{fallback.label}</button>
      </section>
    {:else if route.legacy}
      <p class="empty" aria-live="polite">{text.loadingGallery}</p>
    {:else if standaloneChoice}
      <section class="site-choice" aria-label={text.chooseSite}>
        <h2>{text.chooseSite}</h2>
        <div class="site-choice-options">
          {#each standaloneSites as site (site.id)}
            <button
              class="directory-card"
              onclick={() => navigate(albumPath({ id: route.album, site_id: site.id }) + location.search)}
            >
              <strong>{site.name}</strong>
              <ChevronRight size={17} />
            </button>
          {/each}
        </div>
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
  {:else if page === 'people' || page === 'tags' || page === 'sites'}
    {#key page}
      <TagDirectory
        revision={coverRevision}
        {scanRevision}
        peopleOnly={page === 'people'}
        sitesOnly={page === 'sites'}
        oncreate={createTag}
      />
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
    site={siteAlbum ? route.site : null}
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
            <TagEditor tag={overlay.item} revision={coverRevision} site={overlay.site ?? null} />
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
