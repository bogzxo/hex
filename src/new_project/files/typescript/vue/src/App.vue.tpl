<script setup lang="ts">
import { ref } from "vue";

const count = ref(0);

function add() {
  count.value += 1;
}
</script>

<template>
  <main>
    <h1>{{html}}</h1>
    <button @click="add">Clicks: {{ count }}</button>
  </main>
</template>
