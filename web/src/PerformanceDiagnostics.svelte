<script>
  import { onDestroy } from 'svelte';
  import { api } from './api.svelte.js';
  import { text } from './i18n.js';
  import { recentTimings } from './performance.js';

  let samples = $state(recentTimings());
  let active = $state('');
  let controller;
  const labels = {
    albums: text.albums,
    people: text.people,
    sites: text.sites,
    siteAlbums: text.diagnosticSiteAlbums,
    tags: text.tags,
    media: text.media,
    albumMedia: text.diagnosticAlbumMedia
  };
  const sortLabels = {
    default: text.diagnosticDefault,
    name_asc: text.diagnosticNameAsc,
    name_desc: text.diagnosticNameDesc,
    date_asc: text.diagnosticDateAsc,
    date_desc: text.diagnosticDateDesc
  };
  const pageLabel = (page) => (page === 'first' ? text.diagnosticFirst : text.diagnosticNext);
  const checks = [
    ['/albums', text.albums],
    ['/tags?scope=person', text.people],
    ['/sites', text.sites],
    ['/media', text.media]
  ];

  onDestroy(() => controller?.abort());

  function time(value) {
    if (value === null) return text.diagnosticUnavailable;
    return value >= 1000 ? (value / 1000).toFixed(2) + ' s' : Math.round(value) + ' ms';
  }

  async function runChecks() {
    if (active) return;
    controller = new AbortController();
    const { signal } = controller;
    for (const [path, label] of checks) {
      if (signal.aborted) break;
      active = label;
      try {
        await api(path, { signal });
      } catch {
        // Failed requests are also recorded with their HTTP status.
      }
      if (!signal.aborted) samples = recentTimings();
    }
    active = '';
  }
</script>

<section class="performance-settings" aria-labelledby="performance-title">
  <div class="performance-heading">
    <h3 id="performance-title">{text.performanceDiagnostics}</h3>
    <button class="secondary" disabled={!!active} onclick={runChecks}>{text.runDiagnosticChecks}</button>
  </div>
  <p class="performance-hint">{text.diagnosticHint}</p>
  {#if active}
    <p role="status">{text.diagnosticRunning.replace('{name}', active)}</p>
  {/if}
  {#if samples.length}
    <div class="performance-samples">
      {#each samples.slice(0, 6) as sample (sample.id)}
        <div class="timing-card">
          <div class="timing-title">
            <strong>{labels[sample.route]}</strong>
            <span>{sortLabels[sample.sort]} · {pageLabel(sample.page)}</span>
            {#if sample.status !== 200}
              <span class="timing-error">{sample.status || text.diagnosticFailed}</span>
            {/if}
          </div>
          <dl>
            <div>
              <dt>{text.diagnosticBrowser}</dt>
              <dd>{time(sample.browser)}</dd>
            </div>
            <div>
              <dt>{text.diagnosticServer}</dt>
              <dd>{time(sample.server)}</dd>
            </div>
            <div>
              <dt>{text.diagnosticPool}</dt>
              <dd>{time(sample.pool)}</dd>
            </div>
            <div>
              <dt>{text.diagnosticDatabase}</dt>
              <dd>{time(sample.db)}</dd>
            </div>
          </dl>
        </div>
      {/each}
    </div>
  {:else}
    <p class="performance-hint">{text.diagnosticEmpty}</p>
  {/if}
</section>

<style>
  .performance-settings {
    margin-top: 24px;
  }
  .performance-heading {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }
  h3 {
    margin: 0;
    font-size: 15px;
  }
  .performance-hint {
    margin: 8px 0;
    color: var(--muted);
    font-size: 12px;
    line-height: 1.4;
  }
  .performance-samples {
    display: grid;
    gap: 6px;
  }
  .timing-card {
    padding: 9px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--surface-2);
  }
  .timing-title {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
    align-items: baseline;
    font-size: 13px;
  }
  .timing-title span {
    font-size: 11px;
    color: var(--muted);
  }
  .timing-title .timing-error {
    color: var(--error-ink);
  }
  dl {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 4px;
    margin: 7px 0 0;
  }
  dt {
    font-size: 11px;
    color: var(--muted);
  }
  dd {
    margin: 2px 0 0;
    font-size: 14px;
    font-weight: 650;
    font-variant-numeric: tabular-nums;
  }
</style>
