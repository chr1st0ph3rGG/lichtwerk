<script>
  import { untrack } from 'svelte';
  import { Album, ArrowDown, ChevronRight, CirclePlay, Images, Plus, Search } from 'lucide-svelte';
  import { text } from './i18n.js';
  import { api } from './api.svelte.js';
  import { openDirectoryTag } from './router.svelte.js';
  import { peopleDirectory } from './peopleDirectory.svelte.js';
  import IconCount from './IconCount.svelte';
  import SortSelect from './SortSelect.svelte';
  import TagThumbnail from './TagThumbnail.svelte';

  let { revision, scanRevision, peopleOnly = false, oncreate } = $props();
  const scopes = [
    { id: '', label: text.all },
    { id: 'general', label: text.generalTags },
    { id: 'person', label: text.people },
    { id: 'album', label: text.albums }
  ];
  const initials = [...'ABCDEFGHIJKLMNOPQRSTUVWXYZ', '#'];
  // A profile holds the people directory in peopleDirectory; keep the saved
  // listing when the catalog has not changed since it was captured.
  const restoring = untrack(() => peopleOnly && peopleDirectory.scroll !== null);
  const reuseEntries = restoring && untrack(() => peopleDirectory.scanRevision === scanRevision);
  let query = $state(restoring ? peopleDirectory.query : '');
  let scope = $state('');
  let initial = $state(restoring ? peopleDirectory.initial : '');
  let sort = $state(restoring ? peopleDirectory.sort : '');
  let entries = $state(reuseEntries ? peopleDirectory.entries : []);
  let next = $state(reuseEntries ? peopleDirectory.next : null);
  let restoreScroll = restoring ? peopleDirectory.scroll : null;
  let restoringEntries = reuseEntries;
  let loading = $state(!restoringEntries);
  let error = $state('');
  let creating = $state(false);
  let newName = $state('');
  let createBusy = $state(false);
  let createError = $state('');
  let nameInput = $state();
  let request;
  const searchLabel = $derived(peopleOnly ? text.searchPeople : text.searchDirectory);

  async function load(search, namespace, letter, order, cursor, signal) {
    loading = true;
    error = '';
    try {
      const params = new URLSearchParams();
      if (search) params.set('q', search);
      if (namespace) params.set('scope', namespace);
      if (letter) params.set('initial', letter);
      if (order) params.set('sort', order);
      if (cursor) params.set('cursor', cursor);
      const result = await api('/tags?' + params, { signal });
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
    if (restoreScroll === null || loading) return;
    const target = restoreScroll;
    restoreScroll = null;
    window.scrollTo(0, target);
  });

  $effect(() => {
    if (!peopleOnly) return;
    peopleDirectory.query = query;
    peopleDirectory.initial = initial;
    peopleDirectory.sort = sort;
    peopleDirectory.entries = entries;
    peopleDirectory.next = next;
    peopleDirectory.scanRevision = scanRevision;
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
  {#if !peopleOnly}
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
{#if !peopleOnly}
  <div class="tabs directory-scopes" role="group" aria-label={text.directoryScope}>
    {#each scopes as entry (entry.id)}
      <button class:active={scope === entry.id} aria-pressed={scope === entry.id} onclick={() => (scope = entry.id)}>
        {entry.label}
      </button>
    {/each}
  </div>
{/if}
{#if error}<p class="error" role="alert">{error}</p>{/if}
{#if peopleOnly}
  <div class="person-grid">
    {#each entries as person (person.id)}
      <button onclick={() => openDirectoryTag(person)}>
        <span class="avatar">
          <TagThumbnail id={person.id} {revision} initials={person.name.slice(0, 2).toUpperCase()} />
        </span>
        <span class="directory-card-copy">
          <strong>{person.name}</strong>
          {@render personCounts(person)}
        </span>
        <ChevronRight size={17} />
      </button>
    {/each}
  </div>
{:else}
  <ul class="directory-grid">
    {#each entries as entry (entry.id)}
      <li>
        <button class="directory-card" onclick={() => openDirectoryTag(entry)}>
          <span class="directory-thumbnail">
            <TagThumbnail
              id={entry.id}
              {revision}
              initials={entry.namespace === 'person' ? entry.name.slice(0, 2).toUpperCase() : undefined}
            />
          </span>
          <span class="directory-card-copy">
            <strong title={entry.source_path ?? entry.name}>{entry.name}</strong>
            {#if entry.namespace === 'person'}
              {@render personCounts(entry)}
            {:else if entry.namespace === 'album'}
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
      {query.trim() || initial ? text.noSearchResults : peopleOnly ? text.noPeople : text.noTags}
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
