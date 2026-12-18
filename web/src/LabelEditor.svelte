<script>
  import { text, format } from './i18n.js';
  import { Plus, X } from 'lucide-svelte';
  let { target, id, models, api, onupdate } = $props();
  let labels = $state(null);
  let tag = $state('');
  let model = $state('');
  let busy = $state(false);
  let error = $state('');
  let modelSearch = $state('');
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
    const query = modelSearch.trim();
    if (!query) { matches = null; return; }
    const controller = new AbortController();
    const timer = setTimeout(() => {
      api('/options?q=' + encodeURIComponent(query), { signal: controller.signal })
        .then(result => matches = result.models)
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
      const entry = await api('/models', { body: { name: newName.trim() } });
      labels = await api(`/${target}/${id}/label`, { body: { model_id: entry.id } });
      newName = '';
      await onupdate();
    } catch (cause) {
      error = cause.message;
    } finally { busy = false; }
  }
</script>

{#if labels}
  <section class="label-section">
    <h3>{text.models}</h3>
    <div class="chips">
      <span class="chip" title={text.importedModel}>{labels.inferred_model.name}</span>
      {#each labels.models as entry (entry.id)}
        <span class="chip">{entry.name}<button disabled={busy} aria-label={format(text.removeModel, { name: entry.name })} onclick={() => save({model_id: entry.id, remove: true})}><X size={13} /></button></span>
      {/each}
    </div>
    <input class="editor-search" type="search" placeholder={text.searchModels} aria-label={text.searchModels} bind:value={modelSearch} />
    <form class="editor-row" onsubmit={async event => { event.preventDefault(); if (model) { await save({model_id: Number(model)}); model = ''; } }}>
      <select aria-label={text.selectAnotherModel} bind:value={model}>
        <option value="">{text.selectModel}</option>
        {#each (matches ?? models).filter(entry => entry.id !== labels.inferred_model.id && !labels.models.some(item => item.id === entry.id)) as entry (entry.id)}
          <option value={entry.id}>{entry.name}</option>
        {/each}
      </select>
      <button class="icon-button" disabled={busy || !model} aria-label={text.addModel}><Plus size={18} /></button>
    </form>
    <form class="editor-row" onsubmit={create}>
      <input maxlength="120" placeholder={text.createModel} aria-label={text.createModel} bind:value={newName} />
      <button class="icon-button" disabled={busy || !newName.trim()} aria-label={text.createAndAssignModel}><Plus size={18} /></button>
    </form>
  </section>
  <section class="label-section">
    <h3>{text.tags}</h3>
    {#if labels.tags.length}
      <div class="chips">
        {#each labels.tags as entry (entry.id)}
          <span class="chip">{entry.name}<button disabled={busy} aria-label={format(text.removeTag, { name: entry.name })} onclick={() => save({tag_id: entry.id, remove: true})}><X size={13} /></button></span>
        {/each}
      </div>
    {/if}
    <form class="editor-row" onsubmit={async event => { event.preventDefault(); if (tag.trim()) { await save({tag: tag.trim()}); tag = ''; } }}>
      <input maxlength="80" placeholder={text.addTag} aria-label={text.addTag} bind:value={tag} />
      <button class="icon-button" disabled={busy || !tag.trim()} aria-label={text.saveTag}><Plus size={18} /></button>
    </form>
  </section>
{/if}
{#if error}<p class="error" role="alert">{error}</p>{/if}
