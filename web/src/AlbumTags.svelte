<script>
  import { text } from './i18n.js';
  import { api } from './api.svelte.js';
  import { openDirectoryTag } from './router.svelte.js';
  import { Tag } from 'lucide-svelte';
  import TagLabel from './TagLabel.svelte';
  import { tagNamespaceStyle, tagTone } from './tagAppearance.js';

  let { albumId, revision = 0, site = null } = $props();
  let groups = $state([]);

  $effect(() => {
    const controller = new AbortController();
    // Refresh the tag summary after a scan imports new assignments.
    revision;
    groups = [];
    const path =
      site === null || site === undefined ? `/albums/${albumId}/tags` : `/sites/${site}/albums/${albumId}/tags`;
    api(path, { signal: controller.signal })
      .then((result) => {
        if (!controller.signal.aborted) groups = result;
      })
      .catch(() => {});
    return () => controller.abort();
  });

  function label(namespace) {
    // Styled namespaces already carry their icon and tone on the chip, so
    // their group needs no extra text label.
    if (tagNamespaceStyle(namespace)) return null;
    if (namespace === '') return text.tags;
    return namespace;
  }
</script>

{#if groups.length}
  <div class="album-tags">
    {#each groups as group (group.namespace)}
      <div class="album-tag-group">
        {#if label(group.namespace)}<span class="album-tag-label">{label(group.namespace)}</span>{/if}
        <div class="chips">
          {#each group.tags as tag (tag.id)}
            <button class="chip" data-tag-tone={tagTone(group.namespace)} onclick={() => openDirectoryTag(tag)}>
              <TagLabel {tag} icon={Tag} showNamespace={!label(group.namespace)} />
            </button>
          {/each}
        </div>
      </div>
    {/each}
  </div>
{/if}
