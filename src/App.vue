<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import { cancelScan, startScan, toCommandError, type Progress, type Summary } from "./api";
import HistoryDialog from "./components/HistoryDialog.vue";
import HomeView from "./components/HomeView.vue";
import ResultsView from "./components/ResultsView.vue";
import ScanView from "./components/ScanView.vue";
import SettingsDialog from "./components/SettingsDialog.vue";
import SnowLayer from "./components/SnowLayer.vue";
import { t } from "./i18n";
import { settings } from "./settings";
import { isDialogOpen } from "./shortcuts";

const scanningPath = ref<string>();
const progress = shallowRef<Progress>({ files: 0, directories: 0, sizeOnDisk: 0 });
const summary = shallowRef<Summary>();
/** As it was chosen. The path in the summary is only for reading. */
let lastPath = "";
const errorText = ref("");
const settingsOpen = ref(false);
const historyOpen = ref(false);

async function scan(path: string) {
  if (scanningPath.value !== undefined) return;
  lastPath = path;
  errorText.value = "";
  summary.value = undefined;
  progress.value = { files: 0, directories: 0, sizeOnDisk: 0 };
  scanningPath.value = path;
  try {
    summary.value = await startScan(path, settings.value.excluded, (update) => (progress.value = update));
  } catch (error) {
    showError(error);
  } finally {
    scanningPath.value = undefined;
  }
}

function onKey(event: KeyboardEvent) {
  const reload = event.key === "F5" || (event.ctrlKey && event.key.toLowerCase() === "r");
  if (!reload) return;
  // The browser engine would reload the page and lose the results.
  event.preventDefault();
  if (summary.value && !event.repeat && !isDialogOpen()) scan(lastPath);
}
onMounted(() => window.addEventListener("keydown", onKey));
onBeforeUnmount(() => window.removeEventListener("keydown", onKey));

function showError(raw: unknown) {
  const error = toCommandError(raw);
  if (error.kind === "cancelled") return;
  if (error.kind === "outdated") summary.value = undefined;
  errorText.value = t(`error.${error.kind}`, { message: error.message ?? "" });
}
</script>

<template>
  <SnowLayer v-if="settings.snow" />
  <HistoryDialog v-if="historyOpen" @close="historyOpen = false" @error="showError" />
  <SettingsDialog v-if="settingsOpen" @close="settingsOpen = false" @error="showError" />

  <div v-if="errorText" class="error" role="alert">
    <span>{{ errorText }}</span>
    <button type="button" class="quiet" @click="errorText = ''">{{ t("error.dismiss") }}</button>
  </div>

  <!-- No name or logo here: the window's title bar already shows both. -->
  <div class="content">
    <button
      type="button"
      class="quiet icon-button open-history"
      :title="t('history.title')"
      :aria-label="t('history.title')"
      @click="historyOpen = true"
    >
      <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
        <path d="M4 12a8 8 0 1 0 2.5-5.8M4 4v4h4M12 8v4.5l3 1.8" />
      </svg>
    </button>
    <button
      type="button"
      class="quiet icon-button open-settings"
      :title="t('settings.title')"
      :aria-label="t('settings.title')"
      @click="settingsOpen = true"
    >
      <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
        <circle cx="12" cy="12" r="3.2" />
        <path
          d="M10.3 3h3.4l.5 2.5 1.9 1.1 2.4-.8 1.7 2.9-1.9 1.7v2.2l1.9 1.7-1.7 2.9-2.4-.8-1.9 1.1-.5 2.5h-3.4l-.5-2.5-1.9-1.1-2.4.8-1.7-2.9 1.9-1.7v-2.2L3.8 8.7l1.7-2.9 2.4.8 1.9-1.1z"
        />
      </svg>
    </button>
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
        @rescan="scan(lastPath)"
        @error="showError"
      />
      <HomeView v-else @scan="scan" @error="showError" />
    </main>
  </div>
</template>
