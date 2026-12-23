<script>
  import { tick, untrack } from 'svelte';
  import { Album, ArrowDown, ChevronRight, CirclePlay, Images, Plus, Search } from 'lucide-svelte';
  import { text } from './i18n.js';
  import { api } from './api.svelte.js';
  import { historyNavigation, openDirectoryTag, restoreScrollForEntry, route } from './router.svelte.js';
  import { peopleDirectory, sitesDirectory, tagDirectory } from './directoryState.svelte.js';
  import IconCount from './IconCount.svelte';
  import SortSelect from './SortSelect.svelte';
  import TagThumbnail from './TagThumbnail.svelte';

  let { revision, scanRevision, peopleOnly = false, sitesOnly = false, oncreate } = $props();
  const scopes = [
    { id: '', label: text.all },
    { id: 'general', label: text.generalTags },
    { id: 'person', label: text.people },
    { id: 'album', label: text.albums }
  ];
  const initials = [...'ABCDEFGHIJKLMNOPQRSTUVWXYZ', '#'];
  const stateStore = untrack(() => (peopleOnly ? peopleDirectory : sitesOnly ? sitesDirectory : tagDirectory));
  // Keep the saved listing when the catalog has not changed since it was captured.
  const restoring = untrack(() => stateStore.scroll !== null);
  const reuseEntries = restoring && untrack(() => stateStore.scanRevision === scanRevision);
  let query = $state(restoring ? stateStore.query : '');
  let scope = $state(restoring ? stateStore.scope : '');
  let initial = $state(restoring ? stateStore.initial : '');
  let sort = $state(restoring ? stateStore.sort : '');
  let entries = $state(reuseEntries ? stateStore.entries : []);
  let next = $state(reuseEntries ? stateStore.next : null);
  let restoreScroll = restoring ? stateStore.scroll : null;
  let restoringEntries = reuseEntries;
  let loading = $state(!restoringEntries);
  let error = $state('');
  let creating = $state(false);
  let newName = $state('');
  let createBusy = $state(false);
  let createError = $state('');
  let nameInput = $state();
  let request;
  const searchLabel = $derived(peopleOnly ? text.searchPeople : sitesOnly ? text.searchSites : text.searchDirectory);
  const pendingScroll = $derived(historyNavigation.entry === route.entry ? historyNavigation.pendingScroll : null);
  const entryKey = (entry) => `${entry.id}:${entry.site_id ?? ''}`;

  async function load(search, namespace, letter, order, cursor, signal) {
    loading = true;
    error = '';
    try {
      const params = new URLSearchParams();
      if (search) params.set('q', search);
      if (!sitesOnly) {
        if (namespace) params.set('scope', namespace);
        if (letter) params.set('initial', letter);
      }
      if (order) params.set('sort', order);
      if (cursor) params.set('cursor', cursor);
      const result = await api((sitesOnly ? '/sites?' : '/tags?') + params, { signal });
      if (signal.aborted) return;
      entries = cursor ? [...entries, ...result.items] : result.items;
      next = result.next;
    } catch (cause) {
      if (!signal.aborted) error = cause.message;
    } finally {
      if (!signal.aborted) loading = false;
    }
  }

  $effect(() => {
    const search = query.trim();
    const namespace = peopleOnly ? 'person' : scope;
    const letter = peopleOnly ? initial : '';
    const order = sort;
    const current = new AbortController();
    request = current;
    // Refresh the directory after a scan imports new entries.
    scanRevision;
    if (restoringEntries) {
      restoringEntries = false;
      return () => current.abort();
    }
    entries = [];
    next = null;
    loading = true;
    const timer = setTimeout(() => load(search, namespace, letter, order, null, current.signal), search ? 220 : 0);
    return () => {
      clearTimeout(timer);
      current.abort();
    };
  });

  $effect(() => {
    if (loading) return;
    if (restoreScroll === null && pendingScroll === null) return;
    const target = restoreScroll ?? pendingScroll;
    restoreScroll = null;
    const entry = route.entry;
    tick().then(() => restoreScrollForEntry(entry, target));
  });

  $effect(() => {
    stateStore.query = query;
    stateStore.scope = scope;
    stateStore.initial = initial;
    stateStore.sort = sort;
    stateStore.entries = entries;
    stateStore.next = next;
    stateStore.scanRevision = scanRevision;
  });

  $effect(() => {
    if (creating) nameInput?.focus();
  });

  async function submit(event) {
    event.preventDefault();
    if (createBusy || !newName.trim()) return;
    createBusy = true;
    createError = '';
    try {
      await oncreate(newName.trim());
    } catch (cause) {
      createError = cause.message;
    } finally {
      createBusy = false;
    }
  }
</script>

{#snippet personCounts(person)}
  <small class="person-counts">
    {#each [{ icon: Album, label: text.albumTotal, count: person.album_count }, { icon: CirclePlay, label: text.videoTotal, count: person.video_count }, { icon: Images, label: text.photoTotal, count: person.image_count }] as stat (stat.label)}
      <IconCount icon={stat.icon} labels={stat.label} count={stat.count} />
    {/each}
  </small>
{/snippet}

<div class="directory-toolbar">
  <label class="search directory-search">
    <Search size={18} />
    <input type="search" placeholder={searchLabel} aria-label={searchLabel} bind:value={query} />
  </label>
  <SortSelect value={sort} dateAdded onchange={(value) => (sort = value)} />
  {#if !peopleOnly && !sitesOnly}
    <button
      class="primary"
      aria-expanded={creating}
      onclick={() => {
        creating = !creating;
        createError = '';
      }}
    >
      <Plus size={18} />
      {text.addNewTag}
    </button>
  {/if}
</div>
{#if creating}
  <form class="directory-create" onsubmit={submit}>
    <label class="cover-upload">
      {text.tagName}
      <input bind:this={nameInput} maxlength="154" required bind:value={newName} />
    </label>
    <div class="cover-actions">
      <button class="secondary" type="button" disabled={createBusy} onclick={() => (creating = false)}>
        {text.cancel}
      </button>
      <button class="primary" disabled={createBusy || !newName.trim()}>{text.addNewTag}</button>
    </div>
    {#if createError}<p class="error" role="alert">{createError}</p>{/if}
  </form>
{/if}
{#if peopleOnly}
  <div class="people-initials" role="group" aria-label={text.peopleInitialFilter}>
    <button type="button" class:active={!initial} aria-pressed={!initial} onclick={() => (initial = '')}>
      {text.all}
    </button>
    {#each initials as letter (letter)}
      <button
        type="button"
        class:active={initial === letter}
        aria-pressed={initial === letter}
        aria-label={letter === '#' ? text.otherInitials : undefined}
        onclick={() => (initial = letter)}
      >
        {letter}
      </button>
    {/each}
  </div>
{/if}
{#if !peopleOnly && !sitesOnly}
  <div class="tabs directory-scopes" role="group" aria-label={text.directoryScope}>
    {#each scopes as entry (entry.id)}
      <button class:active={scope === entry.id} aria-pressed={scope === entry.id} onclick={() => (scope = entry.id)}>
        {entry.label}
      </button>
    {/each}
  </div>
{/if}
{#if error}<p class="error" role="alert">{error}</p>{/if}
{#if peopleOnly || sitesOnly}
  <div class="person-grid">
    {#each entries as entry (entry.id)}
      <button onclick={() => openDirectoryTag(entry)}>
        <span class="avatar">
          <TagThumbnail
            id={entry.id}
            {revision}
            initials={peopleOnly ? entry.name.slice(0, 2).toUpperCase() : undefined}
          />
        </span>
        <span class="directory-card-copy">
          <strong>{entry.name}</strong>
          {#if peopleOnly}
            {@render personCounts(entry)}
          {:else}
            <small><IconCount icon={Album} labels={text.albumTotal} count={entry.album_count} /></small>
          {/if}
        </span>
        <ChevronRight size={17} />
      </button>
    {/each}
  </div>
{:else}
  <ul class="directory-grid">
    {#each entries as entry (entryKey(entry))}
      <li>
        <button class="directory-card" onclick={() => openDirectoryTag(entry)}>
          <span class="directory-thumbnail">
            <TagThumbnail
              id={entry.id}
              {revision}
              initials={entry.namespace === 'person' ? entry.name.slice(0, 2).toUpperCase() : undefined}
              site={entry.namespace === 'album' ? (entry.site_id ?? null) : null}
            />
          </span>
          <span class="directory-card-copy">
            <strong title={entry.source_path ?? entry.name}>{entry.name}</strong>
            {#if entry.namespace === 'person'}
              {@render personCounts(entry)}
            {:else if entry.namespace === 'album'}
              {#if entry.site_name}<small class="site-name">{entry.site_name}</small>{/if}
              <small><IconCount icon={Images} labels={text.photoTotal} count={entry.media_count} /></small>
            {:else if entry.namespace}
              <small>{entry.namespace}</small>
            {/if}
            {#if entry.description}<span>{entry.description}</span>{/if}
          </span>
          <ChevronRight size={17} />
        </button>
      </li>
    {/each}
  </ul>
{/if}
{#if !entries.length}
  {#if loading}<p class="muted" role="status">{text.loading}</p>
  {:else if !error}<p class="muted">
      {query.trim() || initial
        ? text.noSearchResults
        : peopleOnly
          ? text.noPeople
          : sitesOnly
            ? text.noSites
            : text.noTags}
    </p>{/if}
{/if}
{#if next}
  <div class="load-more">
    <button
      class="secondary"
      disabled={loading}
      onclick={() =>
        load(query.trim(), peopleOnly ? 'person' : scope, peopleOnly ? initial : '', sort, next, request.signal)}
    >
      <ArrowDown size={16} />
      {loading ? text.loading : text.loadMore}
    </button>
  </div>
{/if}
