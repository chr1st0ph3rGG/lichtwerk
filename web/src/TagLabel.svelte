<script>
  import { text } from './i18n.js';
  import { tagNamespaceLabel, tagNamespaceStyle } from './tagAppearance.js';

  let { tag, icon: fallbackIcon = null, iconSize = 13, showNamespace = true } = $props();
  const style = $derived(tagNamespaceStyle(tag.namespace));
  const Icon = $derived(style?.icon ?? fallbackIcon);
</script>

<span class="tag-label" data-tag-tone={style?.tone}>
  {#if Icon}<Icon class="tag-label-icon" size={iconSize} strokeWidth={1.8} aria-hidden="true" />{/if}{#if style}<span
      class="sr-only"
    >
      {tagNamespaceLabel(tag.namespace, text)}
    </span>{:else if tag.namespace && showNamespace}{tag.namespace}::{/if}{tag.name}
</span>
