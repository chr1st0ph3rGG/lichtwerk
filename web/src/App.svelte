<script>
  import { text, countLabel } from './i18n.js';
  import { onMount, tick } from 'svelte';
  import { Album, ArrowDown, ArrowLeft, ChevronRight, CircleAlert, Database, Download, FolderOpen, Grid2X2, Images, LogOut, Menu, RefreshCw, Search, Settings2, Tag, Users, X } from 'lucide-svelte';
  import GalleryGrid from './GalleryGrid.svelte';
  import LabelEditor from './LabelEditor.svelte';
  import Preview from './Preview.svelte';

  const navigation = [
    { id: 'media', label: text.media, icon: Grid2X2 },
    { id: 'albums', label: text.albums, icon: Album },
    { id: 'models', label: text.models, icon: Users },
    { id: 'import', label: text.import, icon: Database },
  ];
  const states = text.scanState;
  const blankOptions = { models: [], albums: [], tags: [] };
  let auth = $state('loading');
  let password = $state('');
  let loginError = $state('');
  let loginBusy = $state(false);
  let page = $state('media');
  let profile = $state(null);
  let album = $state(null);
  let profileMode = $state('albums');
  let kind = $state('');
  let query = $state('');
  let tags = $state([]);
  let modelFilter = $state(null);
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
  let videoFailed = $state(false);
  let mobileMenu = $state(false);
  let controller;

  const albumMode = $derived((page === 'albums' && !album) || (page === 'models' && profile && !album && profileMode === 'albums'));
  const isGallery = $derived(page === 'media' || page === 'albums' || (page === 'models' && !!profile));
  const title = $derived(album?.name ?? profile?.name ?? ({ media: text.allMedia, albums: text.albums, models: text.models, import: text.import })[page]);
  const displayedOptions = $derived(filterOptions ?? options);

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
    api('/session').then(() => auth = 'active').catch(cause => {
      if (auth === 'loading') { auth = 'signed-out'; loginError = cause.message; }
    });
    return () => controller?.abort();
  });

  async function login(event) {
    event.preventDefault();
    loginError = '';
    loginBusy = true;
    try {
      await api('/login', { body: { password } });
      password = '';
      auth = 'active';
    } catch (cause) { loginError = cause.message; }
    finally { loginBusy = false; }
  }

  async function logout() {
    try {
      await api('/logout', { body: {} });
      auth = 'signed-out';
      selected = null;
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
          refreshOptions().catch(cause => error = cause.message);
          if (isGallery) load(false);
        }
      }).catch(() => {});
    }, 3500);
    refreshStatus().catch(cause => error = cause.message);
    return () => clearInterval(interval);
  });

  function searchParams(append) {
    const params = new URLSearchParams();
    if (profile && !album) params.set('model', profile.id);
    else if (modelFilter) params.set('model', modelFilter.id);
    if (album) params.set('album', album.id);
    if (kind && !albumMode) params.set('kind', kind);
    if (query.trim()) params.set('q', query.trim());
    if (tags.length) params.set('tags', tags.map(tag => tag.id).join(','));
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
    if (auth !== 'active' || !isGallery) return;
    const path = (albumMode ? '/albums?' : '/media?') + searchParams(false);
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
    profileMode = 'albums';
    clearFilters();
    mobileMenu = false;
    error = '';
    if (destination === 'import') refreshStatus().catch(cause => error = cause.message);
    window.scrollTo(0, 0);
  }

  function clearFilters() {
    kind = ''; query = ''; tags = []; modelFilter = null; filterSearch = '';
  }

  function openProfile(model) {
    clearFilters();
    profile = model;
    window.scrollTo(0, 0);
  }

  function open(item) {
    if (albumMode) {
      clearFilters();
      album = item;
      window.scrollTo(0, 0);
    } else {
      show({ ...item, target: 'asset' });
    }
  }

  async function show(item) {
    videoFailed = false;
    selected = item;
    await tick();
    if (dialog && !dialog.open) dialog.showModal();
  }

  function openTags(tag) {
    navigate('media');
    tags = [tag];
  }

  function toggleTag(tag) {
    if (tags.some(entry => entry.id === tag.id)) {
      tags = tags.filter(entry => entry.id !== tag.id);
    } else if (tags.length < 12) { tags = [...tags, tag]; }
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
{:else}
  <header class="topbar">
    <button class="icon-button mobile-toggle" aria-label={text.openMenu} aria-expanded={mobileMenu} onclick={() => mobileMenu = !mobileMenu}><Menu size={21} /></button>
    <button class="brand" onclick={() => navigate('media')}><img src="/mark.svg" alt="" width="36" height="36" />Lichtwerk</button>
    <div class="topbar-actions">
      <button class="connection" class:offline={scan?.source_online === false} onclick={() => navigate('import')}>
        <span></span>{scan?.source_online === false ? text.nasOffline : scan?.source_online ? text.nasConnected : text.nasStatus}
      </button>
      <button class="icon-button logout" title={text.signOut} aria-label={text.signOut} onclick={logout}><LogOut size={18} /></button>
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
          <button onclick={() => openTags(tag)}><Tag size={15} strokeWidth={1.7} />{tag.name}</button>
        {/each}
      </nav>
    {/if}
    <button class="sidebar-source" onclick={() => navigate('import')}>
      <FolderOpen size={19} />
      <span><strong>{text.nasArchive}</strong><small>{scan ? states[scan.state] : text.checkStatus}</small></span>
    </button>
  </aside>

  <main class="content">
    {#if album || profile}
      <button class="back" onclick={() => { if (album) album = null; else profile = null; clearFilters(); }}>
        <ArrowLeft size={17} />{album && profile ? profile.name : album ? text.allAlbums : text.allModels}
      </button>
    {/if}
    <div class="heading-row">
      <div class="heading">
        <h1>{title}</h1>
        {#if page === 'media' && !album}<p>{text.mediaDescription}</p>{/if}
        {#if profile && !album}<p>{text.modelDescription}</p>{/if}
        {#if page === 'import'}<p>{text.importDescription}</p>{/if}
      </div>
      {#if album}
        <button class="secondary" onclick={() => show({ ...album, target: 'album' })}><Tag size={17} /> {text.assignments}</button>
      {:else if page === 'import'}
        <button class="primary" onclick={scanNow} disabled={scanBusy || ['queued','running'].includes(scan?.state)}><RefreshCw size={17} /> {text.startScan}</button>
      {/if}
    </div>

    {#if error}<p class="error" role="alert"><CircleAlert size={18} /> {error}</p>{/if}
    {#if isGallery}
      {#if profile && !album}
        <div class="tabs profile-tabs" aria-label={text.modelView}>
          <button class:active={profileMode === 'albums'} onclick={() => { profileMode = 'albums'; clearFilters(); }}>{text.albums}</button>
          <button class:active={profileMode === 'media'} onclick={() => { profileMode = 'media'; clearFilters(); }}>{text.media}</button>
        </div>
      {/if}
      <div class="toolbar">
        {#if !albumMode}
          <div class="tabs" aria-label={text.mediaType}>
            <button class:active={kind === ''} onclick={() => kind = ''}>{text.all}</button>
            <button class:active={kind === 'image'} onclick={() => kind = 'image'}>{text.photos}</button>
            <button class:active={kind === 'video'} onclick={() => kind = 'video'}>{text.videos}</button>
          </div>
        {/if}
        <label class="search"><Search size={18} /><input type="search" placeholder={albumMode ? text.searchAlbums : text.searchMedia} aria-label={albumMode ? text.searchAlbums : text.searchMedia} bind:value={query} /></label>
        <button class="secondary filters-toggle" class:pressed={filters} aria-expanded={filters} onclick={() => filters = !filters}><Settings2 size={17} /> {text.filters}{tags.length + Number(!!modelFilter) ? ' (' + (tags.length + Number(!!modelFilter)) + ')' : ''}</button>
      </div>
      {#if filters}
        <div class="filter-panel">
          <label class="search"><Search size={17} /><input type="search" placeholder={text.searchTagsModels} aria-label={text.searchTagsModels} bind:value={filterSearch} /></label>
          {#if !profile}
            <label class="model-filter">{text.model}
              <select value={modelFilter?.id ?? ''} onchange={event => {
                const id = Number(event.currentTarget.value);
                modelFilter = displayedOptions.models.find(model => model.id === id) ?? null;
              }}>
                <option value="">{text.allModels}</option>
                {#if modelFilter && !displayedOptions.models.some(model => model.id === modelFilter.id)}
                  <option value={modelFilter.id}>{modelFilter.name}</option>
                {/if}
                {#each displayedOptions.models as model (model.id)}<option value={model.id}>{model.name}</option>{/each}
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
      {#if tags.length || modelFilter}
        <div class="chips selected-filters">
          {#if modelFilter}<button class="chip chosen" onclick={() => modelFilter = null}>{modelFilter.name}<X size={14} /></button>{/if}
          {#each tags as tag (tag.id)}<button class="chip chosen" onclick={() => toggleTag(tag)}>{tag.name}<X size={14} /></button>{/each}
        </div>
      {/if}
      {#if items.length}
        <p class="result-count">{countLabel(albumMode ? text.albumCount : text.mediaCount, items.length)}</p>
        <GalleryGrid {items} {albumMode} {open} />
        {#if next}
          <div class="load-more"><button class="secondary" disabled={loading} onclick={() => load(true)}><ArrowDown size={16} /> {loading ? text.loading : text.loadMore}</button></div>
        {/if}
      {:else if loading}
        <p class="empty" aria-live="polite">{text.loadingGallery}</p>
      {:else if !error}
        <section class="empty">
          {#if albumMode}<Album size={32} strokeWidth={1.3} />{:else}<Images size={32} strokeWidth={1.3} />{/if}
          <h2>{albumMode ? text.noAlbums : text.noMedia}</h2>
          {#if query || tags.length || modelFilter || kind}
            <button class="secondary" onclick={clearFilters}>{text.resetFilters}</button>
          {:else if !profile && !album}
            <button class="secondary" onclick={() => navigate('import')}>{text.goToImport}</button>
          {/if}
        </section>
      {/if}
    {:else if page === 'models'}
      <label class="search model-search"><Search size={18} /><input type="search" placeholder={text.searchModels} aria-label={text.searchModels} bind:value={filterSearch} /></label>
      <div class="model-grid">
        {#each displayedOptions.models as model (model.id)}
          <button onclick={() => openProfile(model)}><span class="avatar">{model.name.slice(0, 2).toUpperCase()}</span><strong>{model.name}</strong><ChevronRight size={17} /></button>
        {:else}<p class="muted">{text.noModels}</p>{/each}
      </div>
    {:else if page === 'import'}
      <div class="status-grid">
        <section><h2>{text.mediaSource}</h2><p>{scan?.source_online ? text.nasConnected : text.nasUnreachable}</p></section>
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

  {#if selected}
    <dialog bind:this={dialog} onclose={() => selected = null} aria-labelledby="dialog-title">
      <div class="dialog-layout" class:album-dialog={selected.target === 'album'}>
        {#if selected.target === 'asset'}
          <div class="viewer">
            {#if selected.kind === 'video' && !videoFailed && /\.(mp4|m4v|webm|mov)$/i.test(selected.name)}
              <video controls playsinline preload="metadata" onerror={() => videoFailed = true} poster={`/api/preview/${selected.id}/${selected.version}/grid`} src={`/api/original/${selected.id}`}>
                <track kind="captions" />
              </video>
            {:else}
              <Preview id={selected.id} version={selected.version} kind={selected.kind} variant={selected.kind === 'video' ? 'grid' : 'large'} />
              {#if selected.kind === 'video'}<p class="video-fallback">{text.videoUnsupported}</p>{/if}
            {/if}
          </div>
        {/if}
        <div class="dialog-panel">
          <div class="dialog-heading">
            <h2 id="dialog-title">{selected.name}</h2>
            <button class="icon-button" aria-label={text.close} onclick={() => dialog.close()}><X size={20} /></button>
          </div>
          {#if selected.target === 'asset'}
            <a class="secondary" href={`/api/original/${selected.id}?download=true`}><Download size={17} /> {text.downloadOriginal}</a>
          {/if}
          {#key selected.target + selected.id}
            <LabelEditor target={selected.target} id={selected.id} models={options.models} {api} onupdate={refreshOptions} />
          {/key}
        </div>
      </div>
    </dialog>
  {/if}
{/if}
