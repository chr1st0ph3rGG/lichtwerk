<script>
  import { text } from './i18n.js';
  let { value = '', onchange, dateAdded = false } = $props();
</script>

<label class="sort-select">
  <span>{text.sortBy}</span>
  <select
    value={value || 'default'}
    onchange={(event) => {
      const selection = event.currentTarget.value;
      onchange(selection === 'default' ? '' : selection);
    }}
  >
    <option value="default">{text.sortDefault}</option>
    <option value="name_asc">{text.sortNameAsc}</option>
    <option value="name_desc">{text.sortNameDesc}</option>
    <option value="date_desc">{dateAdded ? text.sortAddedDesc : text.sortDateDesc}</option>
    <option value="date_asc">{dateAdded ? text.sortAddedAsc : text.sortDateAsc}</option>
  </select>
</label>
