<script>
  import { text } from './i18n.js';
  import { api } from './api.svelte.js';
  import { tagTone } from './tagAppearance.js';

  let { albumId, revision = 0, onopen } = $props();
  let groups = $state([]);

  $effect(() => {
    const controller = new AbortController();
    // Refresh the tag summary after a scan imports new assignments.
    revision;
    groups = [];
    api(`/albums/${albumId}/tags`, { signal: controller.signal })
      .then(result => { if (!controller.signal.aborted) groups = result; })
      .catch(() => {});
    return () => controller.abort();
  });

  function label(namespace) {
    if (namespace === 'person') return text.people;
    if (namespace === '') return text.tags;
    return namespace;
  }
</script>

{#if groups.length}
  <div class="album-tags">
    {#each groups as group (group.namespace)}
      <div class="album-tag-group">
        <span class="album-tag-label">{label(group.namespace)}</span>
        <div class="chips">
          {#each group.tags as tag (tag.id)}
            <button class="chip" data-tag-tone={tagTone(group.namespace)} onclick={() => onopen(tag)}>{tag.name}</button>
          {/each}
        </div>
      </div>
    {/each}
  </div>
{/if}
