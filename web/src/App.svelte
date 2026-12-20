<script>
  import { text, countLabel } from './i18n.js';
  import { onMount, tick } from 'svelte';
  import { Album, ArrowDown, ArrowLeft, ArrowUpToLine, ChevronRight, CircleAlert, Database, FolderOpen, Grid2X2, Images, LogOut, Menu, RefreshCw, Search, Settings2, Tag, Users, X } from 'lucide-svelte';
  import GalleryGrid from './GalleryGrid.svelte';
  import SortSelect from './SortSelect.svelte';
  import IconCount from './IconCount.svelte';
  import BulkTagEditor from './BulkTagEditor.svelte';
  import LabelEditor from './LabelEditor.svelte';
  import AssignThumbnail from './AssignThumbnail.svelte';
  import MediaViewer from './MediaViewer.svelte';
  import TagDirectory from './TagDirectory.svelte';
  import TagThumbnail from './TagThumbnail.svelte';
  import TagEditor from './TagEditor.svelte';

  const navigation = [
    { id: 'media', label: text.media, icon: Grid2X2 },
    { id: 'albums', label: text.albums, icon: Album },
    { id: 'people', label: text.people, icon: Users },
    { id: 'tags', label: text.tags, icon: Tag },
    { id: 'import', label: text.import, icon: Database },
  ];
  const states = text.scanState;
  const blankOptions = { people: [], albums: [], tags: [] };
  let auth = $state('loading');
  let authRequired = $state(true);
  let password = $state('');
  let loginError = $state('');
  let loginBusy = $state(false);
  let page = $state('media');
  let topbar = $state();
  let backButton = $state();
  let backBehindHeader = $state(false);
  let profile = $state(null);
  let album = $state(null);
  let openedTag = $state(null);
  let coverRevision = $state(0);
  let scanRevision = $state(0);
  let reordering = $state(false);
  let moving = $state(false);
  let selecting = $state(false);
  let selectedIds = $state(new Set());
  let selectionAnchor = null;
  let bulkEditorIds = $state(null);
  let bulkMessage = $state('');
  let profileMode = $state('albums');
  let gallerySorts = $state({ albums: '', album: '', media: '' });
  let kind = $state('');
  let query = $state('');
  let tags = $state([]);
  let personFilter = $state(null);
  let filters = $state(false);
  let filterSearch = $state('');
  let options = $state(blankOptions);
  let filterOptions = $state(null);
  let items = $state([]);
  let next = $state(null);
  let loading = $state(false);
  let error = $state('');
  let scan = $state(null);
  let failures = $state([]);
  let scanBusy = $state(false);
  let selected = $state(null);
  let dialog = $state();
  let thumbnailAsset = $state(null);
  let mobileMenu = $state(false);
  let controller;

  const setupComplete = $derived(scan?.setup_complete === true);
  const albumMode = $derived((page === 'albums' && !album) || (page === 'people' && profile && !album && profileMode === 'albums'));
  const viewerItems = $derived(albumMode ? items.flatMap(item => item.video ? [item.video] : []) : items);
  const mediaIndex = $derived(selected?.target === 'asset' ? viewerItems.findIndex(item => item.id === selected.id) : -1);
  const activeTag = $derived(album ?? openedTag ?? profile);
  const parentLabel = $derived(album && profile ? profile.name : album ? text.allAlbums : openedTag ? text.tags : text.allPeople);
  const sourceLabel = $derived(scan?.source_online === false ? text.sourceUnavailable : scan?.source_online ? text.sourceAvailable : text.sourceStatus);
  const isGallery = $derived(page === 'media' || page === 'albums' || !!profile || !!openedTag);
  const sortScope = $derived(albumMode ? 'albums' : album ? 'album' : 'media');
  const currentSort = $derived(gallerySorts[sortScope]);
  const canReorder = $derived(activeTag && !album && !albumMode
    && !currentSort && !selecting && !query && !kind && !tags.length && !personFilter);
  const title = $derived(activeTag?.name ?? ({ media: text.allMedia, albums: text.albums, people: text.people, tags: text.tags, import: text.import })[page]);
  const displayedOptions = $derived(filterOptions ?? options);

  $effect(() => {
    const header = topbar;
    const button = backButton;
    backBehindHeader = false;
    if (!header || !button) return;

    let observer;
    let headerHeight = -1;
    function observeBack() {
      const height = header.offsetHeight;
      if (height === headerHeight) return;
      headerHeight = height;
      observer?.disconnect();
      observer = new IntersectionObserver(([entry]) => {
        backBehindHeader = !entry.isIntersecting && entry.boundingClientRect.bottom <= height;
      }, { rootMargin: '-' + height + 'px 0px 0px 0px' });
      observer.observe(button);
    }

    observeBack();
    const resize = new ResizeObserver(observeBack);
    resize.observe(header);
    return () => {
      observer?.disconnect();
      resize.disconnect();
    };
  });

  async function scrollToStart() {
    window.scrollTo(0, 0);
    backBehindHeader = false;
    await tick();
    backButton?.focus({ preventScroll: true });
  }

  function goToParent() {
    if (album) album = null;
    else if (openedTag) openedTag = null;
    else profile = null;
    clearFilters();
    window.scrollTo(0, 0);
  }

  async function api(path, { body, signal } = {}) {
    const response = await fetch('/api' + path, body === undefined ? { signal } : {
      method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Gallery-Request': '1' },
      body: JSON.stringify(body), signal,
    });
    if (!response.ok) {
      if (response.status === 401 && path !== '/login') auth = 'signed-out';
      const data = await response.json().catch(() => null);
      throw Error(text.errors[data?.code] ?? data?.error ?? text.requestFailed);
    }
    return response.json();
  }

  onMount(() => {
    api('/session').then(result => {
      authRequired = result.auth_required !== false;
      auth = 'active';
    }).catch(cause => {
      if (auth === 'loading') { auth = 'signed-out'; loginError = cause.message; }
    });
    return () => controller?.abort();
  });

  async function login(event) {
    event.preventDefault();
    loginError = '';
    loginBusy = true;
    try {
      const result = await api('/login', { body: { password } });
      authRequired = result.auth_required !== false;
      password = '';
      auth = 'active';
    } catch (cause) { loginError = cause.message; }
    finally { loginBusy = false; }
  }

  async function logout() {
    try {
      await api('/logout', { body: {} });
      auth = 'signed-out';
      scan = null;
      selected = null;
      thumbnailAsset = null;
      stopSelecting();
    } catch (cause) { error = cause.message; }
  }

  async function refreshOptions() {
    options = await api('/options');
  }

  async function refreshStatus() {
    scan = await api('/status');
    if (page === 'import') failures = await api('/failures');
  }

  $effect(() => {
    if (auth !== 'active') return;
    refreshOptions().catch(cause => error = cause.message);
    const interval = setInterval(() => {
      const wasActive = scan && ['running', 'queued'].includes(scan.state);
      refreshStatus().then(() => {
        if (wasActive && scan.state === 'done') {
          scanRevision += 1;
          coverRevision += 1;
          refreshOptions().catch(cause => error = cause.message);
          if (isGallery && !selecting) load(false);
        }
      }).catch(() => {});
    }, 3500);
    refreshStatus().catch(cause => error = cause.message);
    return () => clearInterval(interval);
  });

  function searchParams(append) {
    const params = new URLSearchParams();
    if (albumMode && profile) params.set('person', profile.id);
    else if (personFilter) params.set('person', personFilter.id);
    if (!albumMode && activeTag) params.set('gallery', activeTag.id);
    if (kind && !albumMode) params.set('kind', kind);
    if (query.trim()) params.set('q', query.trim());
    if (tags.length) params.set('tags', tags.map(tag => tag.id).join(','));
    if (currentSort) params.set('sort', currentSort);
    if (append && next) params.set('before', next);
    return params;
  }

  async function load(append, path = (albumMode ? '/albums?' : '/media?') + searchParams(append)) {
    controller?.abort();
    const current = new AbortController();
    controller = current;
    loading = true;
    error = '';
    if (!append) { items = []; next = null; }
    try {
      const result = await api(path, { signal: current.signal });
      if (!current.signal.aborted) {
        items = append ? [...items, ...result.items] : result.items;
        next = result.next;
      }
    } catch (cause) {
      if (!current.signal.aborted) error = cause.message;
    } finally { if (!current.signal.aborted) loading = false; }
  }

  $effect(() => {
    if (auth !== 'active' || !setupComplete || !isGallery) return;
    const path = (albumMode ? '/albums?' : '/media?') + searchParams(false);
    clearSelection();
    const timer = setTimeout(() => load(false, path), query ? 220 : 0);
    return () => { clearTimeout(timer); controller?.abort(); };
  });

  $effect(() => {
    const text = filterSearch.trim();
    if (!text || auth !== 'active') { filterOptions = null; return; }
    const current = new AbortController();
    const timer = setTimeout(() => {
      api('/options?q=' + encodeURIComponent(text), { signal: current.signal })
        .then(result => filterOptions = result)
        .catch(cause => { if (!current.signal.aborted) error = cause.message; });
    }, 220);
    return () => { clearTimeout(timer); current.abort(); };
  });

  function navigate(destination) {
    page = destination;
    profile = null;
    album = null;
    openedTag = null;
    profileMode = 'albums';
    clearFilters();
    mobileMenu = false;
    error = '';
    if (destination === 'import') refreshStatus().catch(cause => error = cause.message);
    window.scrollTo(0, 0);
  }

  function clearFilters() {
    stopSelecting();
    bulkMessage = '';
    reordering = false;
    kind = ''; query = ''; tags = []; personFilter = null; filterSearch = '';
  }

  function clearSelection() {
    selectedIds = new Set();
    selectionAnchor = null;
  }

  function stopSelecting() {
    selecting = false;
    clearSelection();
  }

  function toggleSelectionMode() {
    if (selecting) stopSelecting();
    else {
      reordering = false;
      bulkMessage = '';
      selecting = true;
    }
  }

  function selectMedia(item, extend) {
    const updated = new Set(selectedIds);
    const from = selectionAnchor === null ? -1 : items.findIndex(entry => entry.id === selectionAnchor);
    if (extend && from !== -1) {
      const to = items.findIndex(entry => entry.id === item.id);
      for (const entry of items.slice(Math.min(from, to), Math.max(from, to) + 1)) updated.add(entry.id);
    } else {
      if (updated.has(item.id)) updated.delete(item.id);
      else updated.add(item.id);
      selectionAnchor = item.id;
    }
    selectedIds = updated;
  }

  function selectLoaded() {
    selectedIds = new Set(items.map(item => item.id));
    selectionAnchor = null;
  }

  function selectionKeys(event) {
    if (!selecting || bulkEditorIds || selected || thumbnailAsset || loading) return;
    if (event.key === 'Escape') {
      stopSelecting();
    } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'a'
        && !event.target.closest?.('input, textarea, select, [contenteditable]')) {
      event.preventDefault();
      selectLoaded();
    }
  }

  async function bulkApplied(changed) {
    bulkMessage = countLabel(text.bulkChanged, changed);
    bulkEditorIds = null;
    clearSelection();
    coverRevision += 1;
    await load(false);
    refreshOptions().catch(cause => error = cause.message);
  }

  function openProfile(person) {
    clearFilters();
    profile = person;
    window.scrollTo(0, 0);
  }

  function open(item) {
    if (albumMode && !item.video) {
      clearFilters();
      album = item;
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
      await load(true);
      if (selected !== current || thumbnailAsset) return;
    }
    const item = viewerItems[index];
    if (item) show({ ...item, target: 'asset' });
  }

  function thumbnailSaved() {
    coverRevision += 1;
  }

  function openTags(tag) {
    navigate('tags');
    openedTag = tag;
  }

  function tagName(tag) {
    return tag.namespace ? tag.namespace + '::' + tag.name : tag.name;
  }

  function openDirectoryTag(tag) {
    if (tag.namespace === 'person') { navigate('people'); openProfile(tag); }
    else if (tag.namespace === 'album') { navigate('albums'); album = tag; }
    else openTags(tag);
  }

  async function createTag(name) {
    const tag = await api('/tags', { body: { name } });
    openDirectoryTag(tag);
    refreshOptions().catch(cause => error = cause.message);
  }

  function updateActiveTag(tag) {
    if (album?.id === tag.id) album = { ...album, ...tag };
    else if (openedTag?.id === tag.id) openedTag = tag;
    else if (profile?.id === tag.id) profile = { ...profile, ...tag };
  }

  async function updateTag(tag) {
    updateActiveTag(tag);
    coverRevision += 1;
    await refreshOptions();
  }

  async function moveItem(item, direction) {
    if (moving) return;
    moving = true;
    try {
      updateActiveTag(await api(`/tags/${activeTag.id}/order`, { body: { media_id: item.id, direction } }));
      await load(false);
    } catch (cause) { error = cause.message; }
    finally { moving = false; }
  }

  async function resetOrder() {
    try {
      updateActiveTag(await api(`/tags/${activeTag.id}/order`, { body: {} }));
      reordering = false;
      await load(false);
    } catch (cause) { error = cause.message; }
  }

  function toggleTag(tag) {
    if (tags.some(entry => entry.id === tag.id)) {
      tags = tags.filter(entry => entry.id !== tag.id);
    } else if (tags.length < 12) { tags = [...tags, tag]; }
  }

  async function completeSetup() {
    scanBusy = true;
    error = '';
    try {
      await api('/setup', { body: {} });
      await refreshStatus();
    } catch (cause) { error = cause.message; }
    finally { scanBusy = false; }
  }

  async function scanNow() {
    scanBusy = true;
    try {
      await api('/scan', { body: {} });
      await refreshStatus();
    } catch (cause) { error = cause.message; }
    finally { scanBusy = false; }
  }

  async function retry() {
    try {
      await api('/retry-previews', { body: {} });
      await refreshStatus();
    } catch (cause) { error = cause.message; }
  }
</script>

<svelte:window onkeydown={selectionKeys} />

{#if auth === 'loading'}
  <div class="splash"><img src="/mark.svg" alt="" /><span>{text.loadingApp}</span></div>
{:else if auth !== 'active'}
  <main class="login-layout">
    <form class="login-card" onsubmit={login}>
      <img src="/mark.svg" alt="" width="50" height="50" />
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
      <img src="/mark.svg" alt="" width="50" height="50" />
      <h1 id="setup-title">{scan ? text.initialSetup : text.loadingApp}</h1>
      {#if scan}
        <p>{text.setupHelp}</p>
        <p role="status">{scan.source_online ? text.sourceAvailable : text.setupSourceHelp}</p>
        <button class="primary" disabled={scanBusy || !scan.source_online} onclick={completeSetup}>
          {scanBusy ? text.loading : text.completeSetup}
        </button>
      {:else}
        <p role="status">{text.checkStatus}</p>
      {/if}
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      {#if authRequired}<button class="secondary" onclick={logout}>{text.signOut}</button>{/if}
    </section>
  </main>
{:else}
  <header class="topbar" class:with-parent-actions={activeTag && backBehindHeader} bind:this={topbar}>
    <button class="icon-button mobile-toggle" aria-label={text.openMenu} aria-expanded={mobileMenu} onclick={() => mobileMenu = !mobileMenu}><Menu size={21} /></button>
    <button class="brand" onclick={() => navigate('media')}><img src="/mark.svg" alt="" width="36" height="36" />Lichtwerk</button>
    <div class="topbar-actions">
      {#if activeTag && backBehindHeader}
        <button class="icon-button parent-action" title={parentLabel} aria-label={parentLabel} onclick={goToParent}>
          <ArrowLeft size={18} />
        </button>
        <button class="icon-button parent-action" title={text.scrollToTop} aria-label={text.scrollToTop} onclick={scrollToStart}>
          <ArrowUpToLine size={18} />
        </button>
      {/if}
      <button class="connection" class:offline={scan?.source_online === false} aria-label={sourceLabel} title={sourceLabel} onclick={() => navigate('import')}>
        <span class="connection-dot"></span><span class="connection-label">{sourceLabel}</span>
      </button>
      {#if authRequired}<button class="icon-button logout" title={text.signOut} aria-label={text.signOut} onclick={logout}><LogOut size={18} /></button>{/if}
    </div>
  </header>

  <aside class="sidebar" class:mobile-open={mobileMenu}>
    <nav aria-label={text.library}>
      <p class="nav-title">{text.library}</p>
      {#each navigation as item (item.id)}
        <button class:current={page === item.id} aria-current={page === item.id ? 'page' : undefined} onclick={() => navigate(item.id)}>
          <item.icon size={18} strokeWidth={1.75} />{item.label}
          {#if page === item.id}<ChevronRight class="nav-arrow" size={15} />{/if}
        </button>
      {/each}
    </nav>
    {#if options.tags.length}
      <nav class="tag-nav" aria-label={text.tags}>
        <p class="nav-title">{text.tags}</p>
        {#each options.tags.slice(0, 8) as tag (tag.id)}
          <button onclick={() => openTags(tag)}><Tag size={15} strokeWidth={1.7} />{tagName(tag)}</button>
        {/each}
      </nav>
    {/if}
    <button class="sidebar-source" onclick={() => navigate('import')}>
      <FolderOpen size={19} />
      <span><strong>{text.mediaSource}</strong><small>{scan ? states[scan.state] : text.checkStatus}</small></span>
    </button>
  </aside>

  <main class="content">
    {#if activeTag}
      <button class="back" bind:this={backButton} onclick={goToParent}
        aria-hidden={backBehindHeader} tabindex={backBehindHeader ? -1 : 0}>
        <ArrowLeft size={17} />{parentLabel}
      </button>
    {/if}
    <div class="heading-row">
      <div class="heading">
        {#if activeTag}<div class="heading-thumbnail"><TagThumbnail id={activeTag.id} revision={coverRevision} /></div>{/if}
        <h1>{title}</h1>
        {#if album?.media_count != null}
          <p><IconCount icon={Images} labels={text.photoTotal} count={album.media_count} /></p>
        {/if}
        {#if activeTag?.description}<p class="tag-description">{activeTag.description}</p>{/if}
        {#if page === 'media' && !album}<p>{text.mediaDescription}</p>{/if}
        {#if profile && !album}
          <p>{#if profile.album_count != null}
            {countLabel(text.albumTotal, profile.album_count)} · {countLabel(text.videoTotal, profile.video_count)}
          {:else}{text.personDescription}{/if}</p>
        {/if}
        {#if page === 'import'}<p>{text.importDescription}</p>{/if}
      </div>
      {#if activeTag}
        <div class="heading-actions">
          {#if album}<button class="secondary" onclick={() => show({ ...album, target: 'album' })}><Tag size={17} /> {text.assignments}</button>{/if}
          <button class="secondary" onclick={() => show({ ...activeTag, target: 'tag' })}><Settings2 size={17} /> {text.editTag}</button>
        </div>
      {:else if page === 'import'}
        <button class="primary" onclick={scanNow} disabled={scanBusy || ['queued','running'].includes(scan?.state)}><RefreshCw size={17} /> {text.startScan}</button>
      {/if}
    </div>

    {#if error}<p class="error" role="alert"><CircleAlert size={18} /> {error}</p>{/if}
    {#if isGallery}
      {#if profile && !album}
        <div class="tabs profile-tabs" aria-label={text.personView}>
          <button class:active={profileMode === 'albums'} onclick={() => { profileMode = 'albums'; clearFilters(); }}>{text.albums}</button>
          <button class:active={profileMode === 'media'} onclick={() => { profileMode = 'media'; clearFilters(); }}>{text.media}</button>
        </div>
      {/if}
      <div class="toolbar">
        {#if !albumMode && !album}
          <div class="tabs" aria-label={text.mediaType}>
            <button class:active={kind === ''} onclick={() => kind = ''}>{text.all}</button>
            <button class:active={kind === 'image'} onclick={() => kind = 'image'}>{text.photos}</button>
            <button class:active={kind === 'video'} onclick={() => kind = 'video'}>{text.videos}</button>
          </div>
        {/if}
        <label class="search"><Search size={18} /><input type="search" placeholder={albumMode ? text.searchAlbums : text.searchMedia} aria-label={albumMode ? text.searchAlbums : text.searchMedia} bind:value={query} /></label>
        <SortSelect value={currentSort} onchange={value => {
          gallerySorts[sortScope] = value;
          reordering = false;
        }} />
        {#if !albumMode && (items.length || selecting)}
          <button class="secondary" aria-pressed={selecting} onclick={toggleSelectionMode}>{selecting ? text.doneSelecting : text.selectMedia}</button>
        {/if}
        <button class="secondary filters-toggle" class:pressed={filters} aria-expanded={filters} onclick={() => filters = !filters}><Settings2 size={17} /> {text.filters}{tags.length + Number(!!personFilter) ? ' (' + (tags.length + Number(!!personFilter)) + ')' : ''}</button>
      </div>
      {#if filters}
        <div class="filter-panel">
          <label class="search"><Search size={17} /><input type="search" placeholder={text.searchTagsPeople} aria-label={text.searchTagsPeople} bind:value={filterSearch} /></label>
          {#if !profile}
            <label class="person-filter">{text.person}
              <select value={personFilter?.id ?? ''} onchange={event => {
                const id = Number(event.currentTarget.value);
                personFilter = displayedOptions.people.find(person => person.id === id) ?? null;
              }}>
                <option value="">{text.allPeople}</option>
                {#if personFilter && !displayedOptions.people.some(person => person.id === personFilter.id)}
                  <option value={personFilter.id}>{personFilter.name}</option>
                {/if}
                {#each displayedOptions.people as person (person.id)}<option value={person.id}>{person.name}</option>{/each}
              </select>
            </label>
          {/if}
          <div class="chips">
            {#each displayedOptions.tags as tag (tag.id)}
              <button class="chip" class:chosen={tags.some(entry => entry.id === tag.id)} aria-pressed={tags.some(entry => entry.id === tag.id)} onclick={() => toggleTag(tag)}>{tag.name}</button>
            {:else}<span class="muted">{text.noTags}</span>{/each}
          </div>
        </div>
      {/if}
      {#if tags.length || personFilter}
        <div class="chips selected-filters">
          {#if personFilter}<button class="chip chosen" onclick={() => personFilter = null}>{personFilter.name}<X size={14} /></button>{/if}
          {#each tags as tag (tag.id)}<button class="chip chosen" onclick={() => toggleTag(tag)}>{tag.name}<X size={14} /></button>{/each}
        </div>
      {/if}
      {#if bulkMessage}<p class="bulk-tag-status" role="status">{bulkMessage}</p>{/if}
      {#if selecting && !albumMode && items.length}
        <div class="bulk-selection-bar">
          <strong aria-live="polite">{countLabel(text.selectionCount, selectedIds.size)}</strong>
          <button class="secondary" onclick={selectLoaded} disabled={loading}>{text.selectLoaded}</button>
          <button class="secondary" onclick={clearSelection} disabled={!selectedIds.size}>{text.clearSelection}</button>
          <button class="primary" onclick={() => bulkEditorIds = [...selectedIds]} disabled={!selectedIds.size || loading}>{text.tagSelection}</button>
        </div>
      {/if}
      {#if items.length}
        {#if canReorder}
          <div class="ordering-actions">
            <button class="secondary" onclick={() => reordering = !reordering}>{reordering ? text.doneReordering : text.reorder}</button>
            {#if reordering && activeTag.manual_order}<button class="secondary" onclick={resetOrder}>{text.resetOrder}</button>{/if}
          </div>
        {/if}
        <GalleryGrid {items} {albumMode} {open} revision={coverRevision}
          select={selecting && !albumMode ? selectMedia : null} {selectedIds}
          move={canReorder && reordering ? moveItem : null} {moving} />
        {#if next}
          <div class="load-more"><button class="secondary" disabled={loading} onclick={() => load(true)}><ArrowDown size={16} /> {loading ? text.loading : text.loadMore}</button></div>
        {/if}
      {:else if loading}
        <p class="empty" aria-live="polite">{text.loadingGallery}</p>
      {:else if !error}
        <section class="empty">
          {#if albumMode}<Album size={32} strokeWidth={1.3} />{:else}<Images size={32} strokeWidth={1.3} />{/if}
          <h2>{albumMode ? text.noAlbums : text.noMedia}</h2>
          {#if query || tags.length || personFilter || kind}
            <button class="secondary" onclick={clearFilters}>{text.resetFilters}</button>
          {:else if !profile && !album}
            <button class="secondary" onclick={() => navigate('import')}>{text.goToImport}</button>
          {/if}
        </section>
      {/if}
    {:else if page === 'people' || page === 'tags'}
      {#key page}
        <TagDirectory {api} revision={coverRevision} {scanRevision}
          peopleOnly={page === 'people'} onopen={openDirectoryTag} oncreate={createTag} />
      {/key}
    {:else if page === 'import'}
      <div class="status-grid">
        <section><h2>{text.mediaSource}</h2><p>{scan?.source_online ? text.sourceAvailable : text.sourceUnavailable}</p></section>
        <section><h2>{text.catalog}</h2><p>{countLabel(text.catalogCount, scan?.files ?? 0)}</p></section>
        <section><h2>{text.lastScan}</h2><p>{states[scan?.state ?? 'idle']}</p><small>{countLabel(text.directoryCount, scan?.directories ?? 0)}</small></section>
      </div>
      {#if scan?.error}<p class="error" role="alert"><CircleAlert size={18} /> {scan.error}</p>{/if}
      <section class="failures">
        <h2>{text.previewFailures}</h2>
        {#if failures.length}
          <button class="secondary" onclick={retry}><RefreshCw size={16} /> {text.retry}</button>
          <ul>{#each failures as entry}<li><strong>{entry[0]}</strong><span>{entry[2]}</span></li>{/each}</ul>
        {:else}<p>{text.noPreviewFailures}</p>{/if}
      </section>
    {/if}
  </main>

  {#if bulkEditorIds}
    <BulkTagEditor ids={bulkEditorIds} {options} {api} onclose={() => bulkEditorIds = null} onapplied={bulkApplied} />
  {/if}

  {#if selected?.target === 'asset'}
    <MediaViewer item={selected} people={options.people} allTags={[...options.tags, ...options.albums]}
      {api} onupdate={refreshOptions} onclose={() => selected = null} onstep={stepMedia}
      onthumbnail={item => thumbnailAsset = item}
      previous={mediaIndex > 0} next={mediaIndex >= 0 && (mediaIndex < viewerItems.length - 1 || !!next)} />
  {:else if selected}
    <dialog bind:this={dialog} onclose={() => selected = null} aria-labelledby="dialog-title">
      <div class="album-dialog">
        <div class="dialog-panel">
          <div class="dialog-heading">
            <h2 id="dialog-title">{selected.name}</h2>
            <button class="icon-button" aria-label={text.close} onclick={() => dialog.close()}><X size={20} /></button>
          </div>
          {#key selected.target + selected.id}
            {#if selected.target === 'tag'}
              <TagEditor tag={selected} {api} onupdate={updateTag} revision={coverRevision} />
            {:else}
              <LabelEditor target={selected.target} id={selected.id} people={options.people} allTags={[...options.tags, ...options.albums]} {api} onupdate={refreshOptions} />
            {/if}
          {/key}
        </div>
      </div>
    </dialog>
  {/if}
  {#if thumbnailAsset}
    <AssignThumbnail asset={thumbnailAsset} {api} onclose={() => thumbnailAsset = null} onsaved={thumbnailSaved} />
  {/if}
{/if}
