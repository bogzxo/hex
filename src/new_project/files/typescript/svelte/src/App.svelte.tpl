<script lang="ts">
  let count = $state(0);

  function add() {
    count += 1;
  }
</script>

<main>
  <h1>{{html}}</h1>
  <button onclick={add}>Clicks: {count}</button>
</main>
