<script setup lang="ts">
import { ref } from "vue";
import type { Progress } from "../api";
import { formatNumber, formatSize, t } from "../i18n";

defineProps<{ path: string; progress: Progress }>();
const emit = defineEmits<{ cancel: [] }>();

const cancelling = ref(false);

function cancel() {
  cancelling.value = true;
  emit("cancel");
}
</script>

<template>
  <section class="scanning">
    <h1>{{ t("scan.title", { path }) }}</h1>
    <p class="scan-size">{{ formatSize(progress.sizeOnDisk) }}</p>
    <div class="activity" role="progressbar" :aria-label="t('scan.title', { path })"></div>
    <p class="muted">
      {{
        t("scan.progress", {
          files: formatNumber(progress.files),
          folders: formatNumber(progress.directories),
        })
      }}
    </p>
    <button type="button" :disabled="cancelling" @click="cancel">
      {{ t(cancelling ? "scan.cancelling" : "scan.cancel") }}
    </button>
  </section>
</template>
