<script>
  import Preview from './Preview.svelte';

  let { id, version } = $props();
  let hovering = $state(false);
  let requested = $state(false);
  let startReady = $state(false);
  let middleReady = $state(false);
  let endReady = $state(false);
  let frame = $state(0);

  $effect(() => {
    if (!hovering || !startReady || !middleReady || !endReady) return;
    const interval = setInterval(() => frame = (frame + 1) % 3, 2000);
    return () => clearInterval(interval);
  });
</script>

<div class="video-thumbnail" role="presentation" aria-hidden="true"
  onpointerenter={event => {
    if (event.pointerType === 'touch') return;
    hovering = true;
    requested = true;
  }}
  onpointerleave={() => { hovering = false; frame = 0; }}>
  <div class="video-frame" class:visible={frame === 0}>
    <Preview {id} {version} kind="video" variant="video-start" onready={() => startReady = true} />
  </div>
  {#if requested}
    <div class="video-frame" class:visible={frame === 1}>
      <Preview {id} {version} kind="video" variant="video-middle" onready={() => middleReady = true} />
    </div>
    <div class="video-frame" class:visible={frame === 2}>
      <Preview {id} {version} kind="video" variant="video-end" onready={() => endReady = true} />
    </div>
  {/if}
</div>
