<script setup lang="ts">
import type { Row } from "../api";

defineProps<{ kind: Row["kind"] }>();

const FOLDER = "M1.5 4.5v8h13v-7H8l-1.5-2h-5z";
const paths: Record<Row["kind"], string> = {
  directory: FOLDER,
  excluded: FOLDER,
  file: "M3.5 1.5h6l3 3v10h-9zM9.5 1.5v3h3",
  cloudFile: "M4.5 12.5a3 3 0 0 1-.3-6 4 4 0 0 1 7.6.8 2.6 2.6 0 0 1-.3 5.2z",
  link: "M6.5 9.5l3-3M7 5l1.5-1.5a2.5 2.5 0 0 1 4 4L11 9M9 11l-1.500 1.500a2.500 2.500 0 0 1-4-4L5 7",
};
</script>

<template>
  <svg class="entry-icon" :class="kind" viewBox="0 0 16 16" width="18" height="18" aria-hidden="true">
    <path :d="paths[kind]" />
  </svg>
</template>
