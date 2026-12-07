<script lang="ts">
  import DeviceList from '../components/DeviceList.svelte';
</script>

<div class="page" style="max-width:820px">
  <h2>Your devices</h2>
  <p class="dim">
    Where you're signed in. Sign out a device you no longer use, or one you don't recognise. Naming devices (e.g. “Living
    room TV”) makes them easier to tell apart here and on the admin dashboard.
  </p>
  <DeviceList />
</div>

<style>
  p { margin: 6px 0 20px; }
</style>
