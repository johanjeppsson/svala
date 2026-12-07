<script lang="ts">
  let { name, color, size = 40 }: { name: string; color: string; size?: number } = $props();
</script>

<span class="av" style:background={color} style:width="{size}px" style:height="{size}px" style:font-size="{size * 0.42}px"
  >{(name[0] ?? '?').toUpperCase()}</span
>

<style>
  .av { display: inline-grid; place-items: center; border-radius: 28%; color: #0d0f14; font-weight: 750; flex: none; }
</style>
