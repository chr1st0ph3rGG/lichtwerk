<script>
  import { text } from './i18n.js';
  import { api } from './api.svelte.js';
  import { remember, refreshOptions, bumpCover } from './tagStore.svelte.js';
  import CoverEditor from './CoverEditor.svelte';
  import TagThumbnail from './TagThumbnail.svelte';

  let { tag, revision, site = null } = $props();
  let description = $state('');
  let descriptionReady = $state(false);
  let error = $state('');

  $effect(() => {
    const request = new AbortController();
    descriptionReady = false;
    api(`/tags/${tag.id}`, { signal: request.signal })
      .then((result) => {
        if (request.signal.aborted) return;
        description = result.description ?? '';
        descriptionReady = true;
      })
      .catch((cause) => {
        if (!request.signal.aborted) error = cause.message;
      });
    return () => request.abort();
  });

  async function saveDescription(event) {
    event.preventDefault();
    if (!descriptionReady) return;
    error = '';
    try {
      remember(await api(`/tags/${tag.id}`, { body: { description } }));
      bumpCover();
      await refreshOptions();
    } catch (cause) {
      error = cause.message;
    }
  }

  async function reset() {
    const suffix = site === null || site === undefined ? '' : '?site=' + site;
    await api('/tags/' + tag.id + '/cover/reset' + suffix, { body: {} });
    await updateCover();
  }

  async function updateCover() {
    remember(await api('/tags/' + tag.id));
    bumpCover();
    await refreshOptions();
  }
</script>

<form class="tag-description-editor" onsubmit={saveDescription}>
  <label for="tag-description">{text.description}</label>
  <textarea id="tag-description" rows="3" maxlength="4000" bind:value={description} disabled={!descriptionReady}
  ></textarea>
  <button class="secondary" disabled={!descriptionReady}>{text.saveDescription}</button>
</form>

<section class="tag-cover-editor">
  <h3>{text.thumbnail}</h3>
  <CoverEditor tagId={tag.id} onsaved={updateCover} onreset={reset} {site}>
    <div class="current-cover"><TagThumbnail id={tag.id} {revision} {site} /></div>
  </CoverEditor>
</section>
{#if error}<p class="error" role="alert">{error}</p>{/if}
