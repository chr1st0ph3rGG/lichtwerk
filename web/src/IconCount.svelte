<script>
  import { countLabel, formatNumber } from './i18n.js';

  let { icon: Icon, labels, count } = $props();
  const label = $derived(countLabel(labels, count));
</script>

<span class="icon-count" role="img" aria-label={label} title={label}>
  <Icon size={14} aria-hidden="true" />
  <span aria-hidden="true">{formatNumber(count)}</span>
</span>
