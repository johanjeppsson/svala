<script lang="ts">
  import { LANGUAGES, languageName } from '../lib/languages';

  let {
    value = $bindable(),
    defaultLabel,
    label = 'Metadata language',
  }: {
    /** A locale like `sv-SE`; '' for the default (when `defaultLabel` is given). */
    value: string;
    /** Offer a "use the default" choice with this label. */
    defaultLabel?: string;
    label?: string;
  } = $props();

  const options = $derived(
    [...LANGUAGES, ...(value && !LANGUAGES.includes(value) ? [value] : [])]
      .map((code) => ({ code, name: languageName(code) }))
      .sort((a, b) => a.name.localeCompare(b.name)),
  );
</script>

<select bind:value aria-label={label}>
  {#if defaultLabel !== undefined}<option value="">{defaultLabel}</option>{/if}
  {#each options as o (o.code)}<option value={o.code}>{o.name}</option>{/each}
</select>
