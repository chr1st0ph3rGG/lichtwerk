<script>
  import { CirclePlay, Video } from 'lucide-svelte';
  import { format, formatDuration, mediaTitle, text } from './i18n.js';
  import GalleryCard from './GalleryCard.svelte';
  import VideoPreview from './VideoPreview.svelte';

  let {
    item,
    video,
    duration = undefined,
    onduration = undefined,
    open,
    select = null,
    selected = false,
    move = null,
    moving = false
  } = $props();

  const title = $derived(mediaTitle(item.name));
  const label = $derived(format(select ? text.selectItem : text.openItem, { name: item.name }));
  const videoKey = $derived(video.id + '-' + video.version);
  const time = $derived(duration !== undefined ? formatDuration(duration) : '');
</script>

<GalleryCard {item} {title} tooltip={item.source_path ?? title} {label} {open} {select} {selected} {move} {moving}>
  {#snippet media()}
    {#key videoKey}
      <VideoPreview id={video.id} version={video.version} {onduration} />
    {/key}
    {#if duration !== undefined}
      <span class="image-icon" role="img" aria-label={format(text.videoDuration, { time })}>
        <CirclePlay size={14} aria-hidden="true" />
        <span aria-hidden="true">{time}</span>
      </span>
    {:else}
      <span class="image-icon"><Video size={15} /></span>
    {/if}
  {/snippet}
</GalleryCard>
