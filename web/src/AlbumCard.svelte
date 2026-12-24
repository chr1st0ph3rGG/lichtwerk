<script>
  import { Globe, Images } from 'lucide-svelte';
  import { format, text } from './i18n.js';
  import GalleryCard from './GalleryCard.svelte';
  import IconCount from './IconCount.svelte';
  import TagThumbnail from './TagThumbnail.svelte';

  let { item, open, select = null, selected = false, move = null, moving = false, revision = 0 } = $props();

  function cardLabel() {
    let name = item.name;
    if (item.site_name) name += ' · ' + item.site_name;
    if (item.source_path) name += ' · ' + item.source_path;
    return format(select ? text.selectItem : text.openItem, { name });
  }
</script>

<GalleryCard
  {item}
  title={item.name}
  tooltip={item.source_path ?? item.name}
  label={cardLabel()}
  {open}
  {select}
  {selected}
  {move}
  {moving}
>
  {#snippet media()}
    <TagThumbnail id={item.id} {revision} site={item.site_id ?? null} />
    <span class="image-icon">
      <IconCount icon={Images} labels={text.photoTotal} count={item.media_count} />
    </span>
  {/snippet}
  {#snippet meta()}
    {#if item.site_name}
      <span class="site-name">
        <Globe size={13} aria-hidden="true" /><span>{item.site_name}</span>
      </span>
    {/if}
  {/snippet}
</GalleryCard>
