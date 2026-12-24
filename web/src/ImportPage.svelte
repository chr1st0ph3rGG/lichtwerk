<script>
  import { CircleAlert, RefreshCw } from 'lucide-svelte';
  import { countLabel, text } from './i18n.js';
  import PreviewSettings from './PreviewSettings.svelte';

  let { scan, monitor } = $props();
  const states = text.scanState;
</script>

<div class="status-grid">
  <section>
    <h2>{text.mediaSource}</h2>
    <p>{scan?.source_online ? text.sourceAvailable : text.sourceUnavailable}</p>
  </section>
  <section>
    <h2>{text.catalog}</h2>
    <p>{countLabel(text.catalogCount, scan?.files ?? 0)}</p>
  </section>
  <section>
    <h2>{scan?.rebuild ? text.rebuildCatalog : text.lastScan}</h2>
    <p>{states[scan?.state ?? 'idle']}</p>
    <small>{countLabel(text.directoryCount, scan?.directories ?? 0)}</small>
  </section>
</div>
<PreviewSettings />
{#if scan?.error}<p class="error" role="alert"><CircleAlert size={18} /> {scan.error}</p>{/if}
{#if scan?.skipped?.length}
  <section class="failures">
    <h2>{text.skippedFolders}</h2>
    <ul>
      {#each scan.skipped as entry (entry.path + entry.error)}<li>
          <strong>{entry.path || '/'}</strong><span>{entry.error}</span>
        </li>{/each}
    </ul>
  </section>
{/if}
<section class="failures">
  <h2>{text.previewFailures}</h2>
  {#if monitor.failures.length}
    <button class="secondary" onclick={monitor.retry}><RefreshCw size={16} /> {text.retry}</button>
    <ul>
      {#each monitor.failures as entry, index (index + ':' + entry[0] + ':' + entry[1])}<li>
          <strong>{entry[0]}</strong><span>{entry[2]}</span>
        </li>{/each}
    </ul>
  {:else}<p>{text.noPreviewFailures}</p>{/if}
</section>
