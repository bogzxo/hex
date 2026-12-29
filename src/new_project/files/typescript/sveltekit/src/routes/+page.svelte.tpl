<script lang="ts">
  import type { PageProps } from "./$types";

  let { data }: PageProps = $props();
</script>

<h1>{data.text}</h1>
<form>
  <input name="name" placeholder="Name" />
  <button>Greet</button>
</form>
