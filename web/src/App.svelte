<script>
  import { text, countLabel } from './i18n.js';
  import { onMount, tick } from 'svelte';
  import {
    Album,
    ArrowDown,
    ArrowLeft,
    ChevronRight,
    CircleAlert,
    Database,
    FolderOpen,
    Grid2X2,
    Images,
    LogOut,
    Menu,
    RefreshCw,
    Search,
    Settings,
    Settings2,
    Tag,
    Users,
    X
  } from 'lucide-svelte';
  import { api, session } from './api.svelte.js';
  import { peopleDirectory, resetPeopleDirectory } from './peopleDirectory.svelte.js';
  import { profileView, resetProfileView } from './profileView.svelte.js';
  import { createGallery } from './gallery.svelte.js';
  import { createScanMonitor } from './scan.svelte.js';
  import { createSelection } from './selection.svelte.js';
  import { route, navigate, pagePath, patch } from './router.svelte.js';
  import GalleryGrid from './GalleryGrid.svelte';
  import AlbumTags from './AlbumTags.svelte';
  import TagLabel from './TagLabel.svelte';
  import { tagTone } from './tagAppearance.js';
  import SortSelect from './SortSelect.svelte';
  import IconCount from './IconCount.svelte';
  import BulkTagEditor from './BulkTagEditor.svelte';
  import LabelEditor from './LabelEditor.svelte';
  import AssignThumbnail from './AssignThumbnail.svelte';
  import MediaViewer from './MediaViewer.svelte';
  import SettingsModal from './SettingsModal.svelte';
  import RebuildCatalogDialog from './RebuildCatalogDialog.svelte';
  import TagDirectory from './TagDirectory.svelte';
  import TagThumbnail from './TagThumbnail.svelte';
  import TagEditor from './TagEditor.svelte';
  import BrandMark from './BrandMark.svelte';

  const navigation = [
    { id: 'media', label: text.media, icon: Grid2X2 },
    { id: 'albums', label: text.albums, icon: Album },
    { id: 'people', label: text.people, icon: Users },
    { id: 'tags', label: text.tags, icon: Tag },
    { id: 'import', label: text.import, icon: Database }
  ];
  const states = text.scanState;
  const blankOptions = { people: [], albums: [], tags: [] };
  const auth = $derived(session.status);
  const authRequired = $derived(session.required);
  const page = $derived(route.page);
  let password = $state('');
  let loginError = $state('');
  let loginBusy = $state(false);
  // Tags by id back the header of the album, person, or tag the URL names.
  // Lists and directories fill it while browsing; a shared link that names an
  // unseen tag resolves it through /tags/{id}. A failed lookup stores null.
  let known = $state({});
  const album = $derived(route.album === null ? null : (known[route.album] ?? null));
  const profile = $derived(route.person === null ? null : (known[route.person] ?? null));
  const openedTag = $derived(route.tag === null ? null : (known[route.tag] ?? null));
  const filterTags = $derived(route.tags.map((id) => known[id]).filter(Boolean));
  const personFilter = $derived(route.personFilter === null ? null : (known[route.personFilter] ?? null));
  const namedIds = () =>
    [route.album, route.person, route.tag, route.personFilter, ...route.tags].filter((id) => id !== null);
  const pending = $derived(namedIds().some((id) => known[id] === undefined));
  const missing = $derived([route.album, route.person, route.tag].some((id) => id !== null && known[id] === null));
  const resolving = new Set();
  let coverRevision = $state(0);
  let scanRevision = $state(0);
  let reordering = $state(false);
  let moving = $state(false);
  let bulkEditorIds = $state(null);
  let bulkMessage = $state('');
  let filters = $state(false);
  let filterSearch = $state('');
  let options = $state(blankOptions);
  let filterOptions = $state(null);
  let error = $state('');
  let selected = $state(null);
  let dialog = $state();
  let thumbnailAsset = $state(null);
  let mobileMenu = $state(false);
  let settingsOpen = $state(false);
  let rebuildOpen = $state(false);
  const selection = createSelection();
  const selecting = $derived(selection.active);
  const selectedIds = $derived(selection.ids);
  const activeTag = $derived(album ?? openedTag ?? profile);
  const setError = (message) => (error = message);
  const monitor = createScanMonitor({
    enabled: () => auth === 'active',
    showFailures: () => page === 'import',
    onComplete: (previous, current) => {
      scanRevision += 1;
      coverRevision += 1;
      if (current.rebuild) {
        known = {};
        resetPeopleDirectory();
        resetProfileView();
        selection.stop();
        selected = null;
        thumbnailAsset = null;
        bulkEditorIds = null;
      }
      refreshOptions().catch((cause) => setError(cause.message));
      if (previous.setup_complete && isGallery && !selecting && !pending && !missing) gallery.load(false);
    },
    setError
  });
  const scan = $derived(monitor.status);
  const setupComplete = $derived(scan?.setup_complete === true);
  const gallery = createGallery({
    enabled: () => auth === 'active' && setupComplete && !pending && !missing,
    activeTag: () => activeTag,
    onReload: selection.clear,
    setError,
    onProfileRestored: (scroll) => {
      tick().then(() => window.scrollTo(0, scroll));
    }
  });
  const items = $derived(gallery.items);
  const next = $derived(gallery.next);
  const loading = $derived(gallery.loading);
  const albumMode = $derived(gallery.albumMode);
  const isGallery = $derived(gallery.visible);
  const viewerItems = $derived(gallery.viewerItems);
  const mediaIndex = $derived(
    selected?.target === 'asset' ? viewerItems.findIndex((item) => item.id === selected.id) : -1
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
  const currentSort = $derived(route.sort);
  const canReorder = $derived(
    activeTag &&
      !album &&
      !albumMode &&
      !currentSort &&
      !selecting &&
      !route.query &&
      !route.kind &&
      !route.tags.length &&
      route.personFilter === null
  );
  const title = $derived(
    activeTag?.name ??
      { media: text.allMedia, albums: text.albums, people: text.people, tags: text.tags, import: text.import }[page]
  );
  const displayedOptions = $derived(filterOptions ?? options);

  function remember(...tags) {
    for (const tag of tags) {
      if (!tag) continue;
      const existing = known[tag.id];
      // Label chips omit the term fields; keep the full term when one is known.
      if ('manual_order' in tag || !('imported' in tag) || existing) known[tag.id] = { ...existing, ...tag };
    }
  }

  function goToParent() {
    if (route.album !== null) {
      const returnUrl = route.person !== null && profileView.person === route.person ? profileView.url : '';
      navigate(returnUrl || (route.person !== null ? pagePath({ page: 'people', id: route.person }) : '/albums'));
    } else if (route.tag !== null) navigate('/tags');
    else if (route.person !== null) navigate('/people');
    window.scrollTo(0, 0);
  }

  onMount(() => {
    api('/session')
      .then((result) => {
        session.required = result.auth_required !== false;
        session.status = 'active';
      })
      .catch((cause) => {
        if (session.status === 'loading') {
          session.status = 'signed-out';
          loginError = cause.message;
        }
      });
  });

  async function login(event) {
    event.preventDefault();
    loginError = '';
    loginBusy = true;
    try {
      const result = await api('/login', { body: { password } });
      session.required = result.auth_required !== false;
      password = '';
      session.status = 'active';
    } catch (cause) {
      loginError = cause.message;
    } finally {
      loginBusy = false;
    }
  }

  async function logout() {
    try {
      await api('/logout', { body: {} });
      session.status = 'signed-out';
      selected = null;
      thumbnailAsset = null;
      rebuildOpen = false;
      selection.stop();
    } catch (cause) {
      error = cause.message;
    }
  }

  async function refreshOptions() {
    options = await api('/options');
    remember(...options.people, ...options.tags, ...options.albums);
  }

  $effect(() => {
    if (auth === 'active') refreshOptions().catch((cause) => setError(cause.message));
  });

  // Another view leaves selection mode and closes overlays. This also covers
  // the browser buttons, which change the route without calling a handler.
  $effect(() => {
    void [route.page, route.album, route.person, route.tag, route.view];
    selection.stop();
    bulkMessage = '';
    reordering = false;
    filterSearch = '';
    bulkEditorIds = null;
    selected = null;
    thumbnailAsset = null;
    rebuildOpen = false;
  });

  $effect(() => {
    if (auth !== 'active' || !setupComplete) return;
    for (const id of namedIds()) {
      if (known[id] !== undefined || resolving.has(id)) continue;
      resolving.add(id);
      api('/tags/' + id)
        .then((tag) => remember(tag))
        .catch((cause) => {
          if (!namedIds().includes(id)) return;
          error = cause.message;
          if (route.album === id || route.person === id || route.tag === id) known[id] = null;
          else if (route.personFilter === id) patch({ person: null });
          else if (route.tags.includes(id)) patch({ tags: route.tags.filter((entry) => entry !== id) });
        })
        .finally(() => resolving.delete(id));
    }
  });

  $effect(() => {
    const text = filterSearch.trim();
    if (!text || auth !== 'active') {
      filterOptions = null;
      return;
    }
    const current = new AbortController();
    const timer = setTimeout(() => {
      api('/options?q=' + encodeURIComponent(text), { signal: current.signal })
        .then((result) => (filterOptions = result))
        .catch((cause) => {
          if (!current.signal.aborted) error = cause.message;
        });
    }, 220);
    return () => {
      clearTimeout(timer);
      current.abort();
    };
  });

  function openPage(destination) {
    const refreshImport = destination === 'import' && page === 'import';
    // Returning to All people from a profile keeps the saved directory state;
    // every other page navigation starts the people directory fresh.
    if (!(page === 'people' && destination === 'people')) resetPeopleDirectory();
    resetProfileView();
    navigate('/' + destination);
    mobileMenu = false;
    error = '';
    if (refreshImport) monitor.refresh();
    window.scrollTo(0, 0);
  }

  function resetFilters() {
    patch({ kind: null, q: null, tags: null, person: null });
  }

  function switchProfileView(view) {
    resetProfileView();
    patch({ view: view === 'media' ? 'media' : null, kind: null, q: null, tags: null, person: null });
  }

  function toggleSelectionMode() {
    if (selecting) selection.stop();
    else {
      reordering = false;
      bulkMessage = '';
      selection.start();
    }
  }

  function selectionKeys(event) {
    if (!bulkEditorIds && !selected && !thumbnailAsset && !loading) selection.handleKey(event, items);
  }

  async function bulkApplied(changed) {
    bulkMessage = countLabel(text.bulkChanged, changed);
    bulkEditorIds = null;
    selection.clear();
    coverRevision += 1;
    await gallery.load(false);
    refreshOptions().catch((cause) => (error = cause.message));
  }

  function openProfile(person) {
    remember(person);
    resetProfileView();
    if (route.page === 'people' && route.person === null) peopleDirectory.scroll = window.scrollY;
    else resetPeopleDirectory();
    navigate(pagePath({ page: 'people', id: person.id }));
    window.scrollTo(0, 0);
  }

  function open(item) {
    if (albumMode && !item.video) {
      remember(item);
      if (page === 'people' && route.person !== null && route.album === null) {
        gallery.rememberProfile(location.pathname + location.search, window.scrollY);
      } else resetProfileView();
      navigate(
        page === 'albums'
          ? pagePath({ page: 'albums', id: item.id })
          : pagePath({ page: 'people', id: route.person, album: item.id })
      );
      window.scrollTo(0, 0);
    } else {
      show({ ...(item.video ?? item), target: 'asset' });
    }
  }

  async function show(item) {
    selected = item;
    if (item.target === 'asset') return;
    await tick();
    if (dialog && !dialog.open) dialog.showModal();
  }

  async function stepMedia(direction) {
    if (mediaIndex < 0) return;
    const current = selected;
    const index = mediaIndex + direction;
    if (index === viewerItems.length && next) {
      if (loading) return;
      await gallery.load(true);
      if (selected !== current || thumbnailAsset) return;
    }
    const item = viewerItems[index];
    if (item) show({ ...item, target: 'asset' });
  }

  function thumbnailSaved() {
    coverRevision += 1;
  }

  function openTags(tag) {
    remember(tag);
    resetProfileView();
    navigate(pagePath({ page: 'tags', id: tag.id }));
    window.scrollTo(0, 0);
  }

  function openDirectoryTag(tag) {
    if (tag.namespace === 'person') openProfile(tag);
    else if (tag.namespace === 'album') {
      remember(tag);
      resetProfileView();
      navigate(pagePath({ page: 'albums', id: tag.id }));
      window.scrollTo(0, 0);
    } else openTags(tag);
  }

  async function createTag(name) {
    const tag = await api('/tags', { body: { name } });
    openDirectoryTag(tag);
    refreshOptions().catch((cause) => (error = cause.message));
  }

  async function updateTag(tag) {
    remember(tag);
    coverRevision += 1;
    await refreshOptions();
  }

  async function moveItem(item, direction) {
    if (moving) return;
    moving = true;
    try {
      remember(await api(`/tags/${activeTag.id}/order`, { body: { media_id: item.id, direction } }));
      await gallery.load(false);
    } catch (cause) {
      error = cause.message;
    } finally {
      moving = false;
    }
  }

  async function resetOrder() {
    try {
      remember(await api(`/tags/${activeTag.id}/order`, { body: {} }));
      reordering = false;
      await gallery.load(false);
    } catch (cause) {
      error = cause.message;
    }
  }

  function toggleTag(tag) {
    if (route.tags.includes(tag.id)) patch({ tags: route.tags.filter((id) => id !== tag.id) });
    else if (route.tags.length < 12) {
      remember(tag);
      patch({ tags: [...route.tags, tag.id] });
    }
  }
</script>

<svelte:window onkeydown={selectionKeys} />

{#if auth === 'loading'}
  <div class="splash"><BrandMark size={46} /><span>{text.loadingApp}</span></div>
{:else if auth !== 'active'}
  <main class="login-layout">
    <form class="login-card" onsubmit={login}>
      <BrandMark size={50} />
      <h1>Lichtwerk</h1>
      <p>{text.loginHelp}</p>
      <label for="password">{text.password}</label>
      <input id="password" type="password" autocomplete="current-password" required bind:value={password} />
      {#if loginError}<p class="error" role="alert">{loginError}</p>{/if}
      <button class="primary" disabled={loginBusy}>{loginBusy ? text.signingIn : text.signIn}</button>
    </form>
  </main>
{:else if !setupComplete}
  <main class="login-layout">
    <section class="login-card" aria-labelledby="setup-title">
      <BrandMark size={50} />
      <h1 id="setup-title">{scan ? text.initialSetup : text.loadingApp}</h1>
      {#if scan}
        <p>{text.setupHelp}</p>
        <p role="status">{scan.source_online ? text.sourceAvailable : text.setupSourceHelp}</p>
        <button class="primary" disabled={monitor.busy || !scan.source_online} onclick={monitor.setup}>
          {monitor.busy ? text.loading : text.completeSetup}
        </button>
      {:else}
        <p role="status">{text.checkStatus}</p>
      {/if}
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      {#if authRequired}<button class="secondary" onclick={logout}>{text.signOut}</button>{/if}
    </section>
  </main>
{:else}
  <header class="topbar">
    <button
      class="icon-button mobile-toggle"
      aria-label={text.openMenu}
      aria-expanded={mobileMenu}
      onclick={() => (mobileMenu = !mobileMenu)}
    >
      <Menu size={21} />
    </button>
    <button class="brand" onclick={() => openPage('media')}><BrandMark size={36} />Lichtwerk</button>
    {#if activeTag}
      <button class="back" onclick={goToParent}>
        <ArrowLeft size={17} /><span class="back-label">{parentLabel}</span>
      </button>
    {/if}
    <div class="topbar-actions">
      <button
        class="icon-button"
        title={text.settings}
        aria-label={text.openSettings}
        aria-haspopup="dialog"
        onclick={() => (settingsOpen = true)}
      >
        <Settings size={18} />
      </button>
      {#if authRequired}<button
          class="icon-button logout"
          title={text.signOut}
          aria-label={text.signOut}
          onclick={logout}
        >
          <LogOut size={18} />
        </button>{/if}
    </div>
  </header>

  <aside class="sidebar" class:mobile-open={mobileMenu}>
    <nav aria-label={text.library}>
      <p class="nav-title">{text.library}</p>
      {#each navigation as item (item.id)}
        <button
          class:current={page === item.id}
          aria-current={page === item.id ? 'page' : undefined}
          onclick={() => openPage(item.id)}
        >
          <item.icon size={18} strokeWidth={1.75} />{item.label}
          {#if page === item.id}<ChevronRight class="nav-arrow" size={15} />{/if}
        </button>
      {/each}
    </nav>
    {#if options.tags.length}
      <nav class="tag-nav" aria-label={text.tags}>
        <p class="nav-title">{text.tags}</p>
        {#each options.tags.slice(0, 8) as tag (tag.id)}
          <button onclick={() => openTags(tag)}><TagLabel {tag} icon={Tag} iconSize={15} /></button>
        {/each}
      </nav>
    {/if}
    <button class="sidebar-source" onclick={() => openPage('import')}>
      <FolderOpen size={19} />
      <span><strong>{text.mediaSource}</strong><small>{scan ? states[scan.state] : text.checkStatus}</small></span>
    </button>
  </aside>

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
          <AlbumTags albumId={album.id} revision={scanRevision} onopen={openDirectoryTag} />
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
          {#if album}<button class="secondary" onclick={() => show({ ...album, target: 'album' })}>
              <Tag size={17} />
              {text.assignments}
            </button>{/if}
          <button class="secondary" onclick={() => show({ ...activeTag, target: 'tag' })}>
            <Settings2 size={17} />
            {text.editTag}
          </button>
        </div>
      {:else if page === 'import'}
        <div class="heading-actions">
          <button class="secondary" onclick={() => (rebuildOpen = true)} disabled={monitor.busy || monitor.active}>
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
        {#if filters}
          <div class="filter-panel">
            <label class="search">
              <Search size={17} /><input
                type="search"
                placeholder={text.searchTagsPeople}
                aria-label={text.searchTagsPeople}
                bind:value={filterSearch}
              />
            </label>
            {#if route.person === null}
              <label class="person-filter">
                {text.person}
                <select
                  value={personFilter?.id ?? ''}
                  onchange={(event) => patch({ person: Number(event.currentTarget.value) || null })}
                >
                  <option value="">{text.allPeople}</option>
                  {#if personFilter && !displayedOptions.people.some((person) => person.id === personFilter.id)}
                    <option value={personFilter.id}>{personFilter.name}</option>
                  {/if}
                  {#each displayedOptions.people as person (person.id)}<option value={person.id}>
                      {person.name}
                    </option>{/each}
                </select>
              </label>
            {/if}
            <div class="chips">
              {#each displayedOptions.tags as tag (tag.id)}
                <button
                  class="chip"
                  class:chosen={route.tags.includes(tag.id)}
                  data-tag-tone={tagTone(tag.namespace)}
                  aria-pressed={route.tags.includes(tag.id)}
                  onclick={() => toggleTag(tag)}
                >
                  <TagLabel {tag} showNamespace={false} />
                </button>
              {:else}<span class="muted">{text.noTags}</span>{/each}
            </div>
          </div>
        {/if}
        {#if route.tags.length || route.personFilter !== null}
          <div class="chips selected-filters">
            {#if personFilter}<button class="chip chosen" onclick={() => patch({ person: null })}>
                {personFilter.name}<X size={14} />
              </button>{/if}
            {#each filterTags as tag (tag.id)}<button
                class="chip chosen"
                data-tag-tone={tagTone(tag.namespace)}
                onclick={() => toggleTag(tag)}
              >
                <TagLabel {tag} showNamespace={false} /><X size={14} />
              </button>{/each}
          </div>
        {/if}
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
            <button
              class="primary"
              onclick={() => (bulkEditorIds = [...selectedIds])}
              disabled={!selectedIds.size || loading}
            >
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
            {:else if route.person === null && route.album === null}
              <button class="secondary" onclick={() => openPage('import')}>{text.goToImport}</button>
            {/if}
          </section>
        {/if}
      {/if}
    {:else if page === 'people' || page === 'tags'}
      {#key page}
        <TagDirectory
          revision={coverRevision}
          {scanRevision}
          peopleOnly={page === 'people'}
          onopen={openDirectoryTag}
          oncreate={createTag}
        />
      {/key}
    {:else if page === 'import'}
      <div class="status-grid">
        <section>
          <h2>{text.mediaSource}</h2>
          <p>{scan?.source_online ? text.sourceAvailable : text.sourceUnavailable}</p>
        </section>
        <section>
          <h2>{text.catalog}</h2>
          <p>{countLabel(text.catalogCount, scan?.files ?? 0)}</p>
        </section>
        <section>
          <h2>{scan?.rebuild ? text.rebuildCatalog : text.lastScan}</h2>
          <p>{states[scan?.state ?? 'idle']}</p>
          <small>{countLabel(text.directoryCount, scan?.directories ?? 0)}</small>
        </section>
      </div>
      {#if scan?.error}<p class="error" role="alert"><CircleAlert size={18} /> {scan.error}</p>{/if}
      {#if scan?.skipped?.length}
        <section class="failures">
          <h2>{text.skippedFolders}</h2>
          <ul>
            {#each scan.skipped as entry (entry.path + entry.error)}<li>
                <strong>{entry.path || '/'}</strong><span>{entry.error}</span>
              </li>{/each}
          </ul>
        </section>
      {/if}
      <section class="failures">
        <h2>{text.previewFailures}</h2>
        {#if monitor.failures.length}
          <button class="secondary" onclick={monitor.retry}><RefreshCw size={16} /> {text.retry}</button>
          <ul>
            {#each monitor.failures as entry, index (index + ':' + entry[0] + ':' + entry[1])}<li>
                <strong>{entry[0]}</strong><span>{entry[2]}</span>
              </li>{/each}
          </ul>
        {:else}<p>{text.noPreviewFailures}</p>{/if}
      </section>
    {/if}
  </main>

  {#if bulkEditorIds}
    <BulkTagEditor ids={bulkEditorIds} {options} onclose={() => (bulkEditorIds = null)} onapplied={bulkApplied} />
  {/if}

  {#if selected?.target === 'asset'}
    <MediaViewer
      item={selected}
      people={options.people}
      allTags={[...options.tags, ...options.albums]}
      onupdate={refreshOptions}
      onclose={() => (selected = null)}
      onstep={stepMedia}
      onopen={openDirectoryTag}
      onthumbnail={(item) => (thumbnailAsset = item)}
      previous={mediaIndex > 0}
      next={mediaIndex >= 0 && (mediaIndex < viewerItems.length - 1 || !!next)}
    />
  {:else if selected}
    <dialog bind:this={dialog} onclose={() => (selected = null)} aria-labelledby="dialog-title">
      <div class="album-dialog">
        <div class="dialog-panel">
          <div class="dialog-heading">
            <h2 id="dialog-title">{selected.name}</h2>
            <button class="icon-button" aria-label={text.close} onclick={() => dialog.close()}><X size={20} /></button>
          </div>
          {#key selected.target + selected.id}
            {#if selected.target === 'tag'}
              <TagEditor tag={selected} onupdate={updateTag} revision={coverRevision} />
            {:else}
              <LabelEditor
                target={selected.target}
                id={selected.id}
                people={options.people}
                allTags={[...options.tags, ...options.albums]}
                onupdate={refreshOptions}
                onopen={openDirectoryTag}
              />
            {/if}
          {/key}
        </div>
      </div>
    </dialog>
  {/if}
  {#if thumbnailAsset}
    <AssignThumbnail asset={thumbnailAsset} onclose={() => (thumbnailAsset = null)} onsaved={thumbnailSaved} />
  {/if}
  {#if settingsOpen}
    <SettingsModal onclose={() => (settingsOpen = false)} />
  {/if}
  {#if page === 'import' && rebuildOpen}
    <RebuildCatalogDialog
      onclose={() => (rebuildOpen = false)}
      onrebuild={monitor.rebuild}
      disabled={monitor.busy || monitor.active}
    />
  {/if}
{/if}
