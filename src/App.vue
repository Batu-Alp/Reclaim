<script setup lang="ts">
import { ref, shallowRef } from "vue";
import { cancelScan, startScan, toCommandError, type Progress, type Summary } from "./api";
import HomeView from "./components/HomeView.vue";
import ResultsView from "./components/ResultsView.vue";
import ScanView from "./components/ScanView.vue";
import SettingsDialog from "./components/SettingsDialog.vue";
import { t } from "./i18n";

// Served from public/, because an inlined image would be blocked by the CSP.
const iconUrl = "/icon.svg";

const scanningPath = ref<string>();
const progress = shallowRef<Progress>({ files: 0, directories: 0, sizeOnDisk: 0 });
const summary = shallowRef<Summary>();
const errorText = ref("");
const settingsOpen = ref(false);

async function scan(path: string) {
  if (scanningPath.value !== undefined) return;
  errorText.value = "";
  summary.value = undefined;
  progress.value = { files: 0, directories: 0, sizeOnDisk: 0 };
  scanningPath.value = path;
  try {
    summary.value = await startScan(path, (update) => (progress.value = update));
  } catch (error) {
    showError(error);
  } finally {
    scanningPath.value = undefined;
  }
}

function showError(raw: unknown) {
  const error = toCommandError(raw);
  if (error.kind === "cancelled") return;
  if (error.kind === "outdated") summary.value = undefined;
  errorText.value = t(`error.${error.kind}`, { message: error.message ?? "" });
}
</script>

<template>
  <header class="topbar">
    <img :src="iconUrl" alt="" width="24" height="24" />
    <span class="brand">Reclaim</span>
    <button
      type="button"
      class="quiet icon-button"
      :title="t('settings.title')"
      :aria-label="t('settings.title')"
      @click="settingsOpen = true"
    >
      <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
        <circle cx="12" cy="12" r="3.2" />
        <path
          d="M10.3 3h3.4l.5 2.5 1.9 1.1 2.4-.8 1.7 2.9-1.9 1.7v2.2l1.9 1.7-1.7 2.9-2.4-.8-1.9 1.1-.5 2.5h-3.4l-.5-2.5-1.9-1.1-2.4.8-1.7-2.9 1.9-1.7v-2.2L3.800 8.700l1.7-2.9 2.4.8 1.9-1.1z"
        />
      </svg>
    </button>
  </header>
  <SettingsDialog v-if="settingsOpen" @close="settingsOpen = false" @error="showError" />

  <div v-if="errorText" class="error" role="alert">
    <span>{{ errorText }}</span>
    <button type="button" class="quiet" @click="errorText = ''">{{ t("error.dismiss") }}</button>
  </div>

  <main>
    <ScanView
      v-if="scanningPath !== undefined"
      :path="scanningPath"
      :progress="progress"
      @cancel="cancelScan().catch(showError)"
    />
    <ResultsView
      v-else-if="summary"
      :key="summary.scanId"
      :summary="summary"
      @new-scan="summary = undefined"
      @error="showError"
    />
    <HomeView v-else @scan="scan" @error="showError" />
  </main>
</template>
