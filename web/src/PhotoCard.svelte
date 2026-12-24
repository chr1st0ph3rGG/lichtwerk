<script>
  import { Image } from 'lucide-svelte';
  import { format, mediaTitle, text } from './i18n.js';
  import GalleryCard from './GalleryCard.svelte';
  import Preview from './Preview.svelte';

  let { item, open, select = null, selected = false, move = null, moving = false } = $props();
  const title = $derived(mediaTitle(item.name));
  const label = $derived(format(select ? text.selectItem : text.openItem, { name: item.name }));
</script>

<GalleryCard {item} {title} tooltip={item.source_path ?? title} {label} {open} {select} {selected} {move} {moving}>
  {#snippet media()}
    {#key item.id + '-' + item.version}
      <Preview id={item.id} version={item.version} kind={item.kind} />
    {/key}
    <span class="image-icon"><Image size={15} /></span>
  {/snippet}
</GalleryCard>
