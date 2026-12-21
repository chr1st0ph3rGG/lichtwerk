<script>
  import { text, format } from './i18n.js';
  import { api } from './api.svelte.js';
  import { Plus, X } from 'lucide-svelte';
  let { target, id, people, allTags, onupdate, onopen } = $props();
  let labels = $state(null);
  let tag = $state('');
  let person = $state('');
  let busy = $state(false);
  let error = $state('');
  let personSearch = $state('');
  let matches = $state(null);
  let newName = $state('');

  $effect(() => {
    const controller = new AbortController();
    api(`/${target}/${id}/label`, { signal: controller.signal })
      .then(result => labels = result)
      .catch(cause => { if (!controller.signal.aborted) error = cause.message; });
    return () => controller.abort();
  });

  $effect(() => {
    const query = personSearch.trim();
    if (!query) { matches = null; return; }
    const controller = new AbortController();
    const timer = setTimeout(() => {
      api('/options?q=' + encodeURIComponent(query), { signal: controller.signal })
        .then(result => matches = result.people)
        .catch(cause => { if (!controller.signal.aborted) error = cause.message; });
    }, 250);
    return () => { clearTimeout(timer); controller.abort(); };
  });

  async function save(change) {
    if (busy) return;
    busy = true;
    error = '';
    try {
      labels = await api(`/${target}/${id}/label`, { body: change });
      await onupdate();
    } catch (cause) {
      error = cause.message;
    } finally { busy = false; }
  }

  async function create(event) {
    event.preventDefault();
    if (!newName.trim() || busy) return;
    busy = true;
    error = '';
    try {
      const entry = await api('/people', { body: { name: newName.trim() } });
      labels = await api(`/${target}/${id}/label`, { body: { person_id: entry.id } });
      newName = '';
      await onupdate();
    } catch (cause) {
      error = cause.message;
    } finally { busy = false; }
  }
</script>

{#if labels}
  <section class="label-section">
    <h3>{text.people}</h3>
    <div class="chips">
      {#if labels.inferred_person}<span class="chip" title={text.importedPerson}><button class="chip-link" onclick={() => onopen?.(labels.inferred_person)}>{labels.inferred_person.name}</button></span>{/if}
      {#each labels.people as entry (entry.id)}
        <span class="chip"><button class="chip-link" onclick={() => onopen?.(entry)}>{entry.name}</button><button disabled={busy} aria-label={format(text.removePerson, { name: entry.name })} onclick={() => save({person_id: entry.id, remove: true})}><X size={13} /></button></span>
      {/each}
    </div>
    <input class="editor-search" type="search" placeholder={text.searchPeople} aria-label={text.searchPeople} bind:value={personSearch} />
    <form class="editor-row" onsubmit={async event => { event.preventDefault(); if (person) { await save({person_id: Number(person)}); person = ''; } }}>
      <select aria-label={text.selectAnotherPerson} bind:value={person}>
        <option value="">{text.selectPerson}</option>
        {#each (matches ?? people).filter(entry => entry.id !== labels.inferred_person?.id && !labels.people.some(item => item.id === entry.id)) as entry (entry.id)}
          <option value={entry.id}>{entry.name}</option>
        {/each}
      </select>
      <button class="icon-button" disabled={busy || !person} aria-label={text.addPerson}><Plus size={18} /></button>
    </form>
    <form class="editor-row" onsubmit={create}>
      <input maxlength="120" placeholder={text.createPerson} aria-label={text.createPerson} bind:value={newName} />
      <button class="icon-button" disabled={busy || !newName.trim()} aria-label={text.createAndAssignPerson}><Plus size={18} /></button>
    </form>
  </section>
  <section class="label-section">
    <h3>{text.tags}</h3>
    {#if labels.tags.length}
      <div class="chips">
        {#each labels.tags as entry (entry.id)}
          <span class="chip" title={entry.imported ? text.importFolder : undefined}>
            <button class="chip-link" onclick={() => onopen?.(entry)}>{entry.namespace ? entry.namespace + '::' : ''}{entry.name}</button>
            {#if !entry.imported}<button disabled={busy} aria-label={format(text.removeTag, { name: entry.name })} onclick={() => save({tag_id: entry.id, remove: true})}><X size={13} /></button>{/if}
          </span>
        {/each}
      </div>
    {/if}
    <label class="existing-tag">
      <select aria-label={text.chooseExistingTag} onchange={event => {
        const id = Number(event.currentTarget.value);
        event.currentTarget.value = '';
        if (id) save({ tag_id: id });
      }} disabled={busy}>
        <option value="">{text.chooseExistingTag}</option>
        {#each allTags.filter(entry => entry.id !== (target === 'album' ? id : null) && !labels.tags.some(tag => tag.id === entry.id)) as entry (entry.id)}
          <option value={entry.id}>{entry.namespace ? entry.namespace + '::' : ''}{entry.name}{entry.source_path ? ' · ' + entry.source_path : ''}</option>
        {/each}
      </select>
    </label>
    <form class="editor-row" onsubmit={async event => { event.preventDefault(); if (tag.trim()) { await save({tag: tag.trim()}); tag = ''; } }}>
      <input maxlength="154" placeholder={text.addTag} aria-label={text.addTag} bind:value={tag} />
      <button class="icon-button" disabled={busy || !tag.trim()} aria-label={text.saveTag}><Plus size={18} /></button>
    </form>
  </section>
{/if}
{#if error}<p class="error" role="alert">{error}</p>{/if}
