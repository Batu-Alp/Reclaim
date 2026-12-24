<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import { loadHistory, openWindowsSetting, type History, type HistoryEntry } from "../api";
import { formatDateTime, formatNumber, formatSize, t } from "../i18n";

const emit = defineEmits<{ close: []; error: [error: unknown] }>();

const dialog = ref<HTMLDialogElement>();
const history = shallowRef<History>();

const hasItemsInBin = computed(() =>
  history.value?.entries.some((entry) => entry.status === "inBin"),
);

async function load() {
  try {
    history.value = await loadHistory();
  } catch (error) {
    emit("error", error);
    dialog.value?.close();
  }
}

onMounted(() => {
  dialog.value!.showModal();
  load();
  // The user may come back from emptying the Recycle Bin.
  window.addEventListener("focus", load);
});
onBeforeUnmount(() => window.removeEventListener("focus", load));

function openBin() {
  openWindowsSetting("recycleBin").catch((error) => emit("error", error));
}

function statusText({ status, reason }: HistoryEntry): string {
  if (!reason) return t(`history.${status}`);
  return reason.kind === "os"
    ? t("left.os", { code: reason.code })
    : t(`left.${reason.kind}`);
}
</script>

<template>
  <dialog
    ref="dialog"
    class="wide"
    aria-labelledby="history-title"
    @close="emit('close')"
    @click.self="dialog!.close()"
  >
    <div class="dialog-body">
      <h2 id="history-title">{{ t("history.title") }}</h2>
      <p v-if="!history" role="status">{{ t("history.loading") }}</p>
      <p v-else-if="history.total === 0">{{ t("history.empty") }}</p>
      <template v-else>
        <dl class="totals">
          <div>
            <dt>{{ t("delete.moved") }}</dt>
            <dd>{{ formatSize(history.movedBytes) }}</dd>
          </div>
          <div>
            <dt>{{ t("delete.freed") }}</dt>
            <dd>{{ formatSize(history.freedBytes) }}</dd>
          </div>
        </dl>
        <ul class="items history">
          <li v-for="(entry, index) in history.entries" :key="index">
            <span class="path" :title="entry.path">{{ entry.path }}</span>
            <span class="item-size">{{ formatSize(entry.bytes) }}</span>
            <span class="muted">{{ formatDateTime(entry.time) }}</span>
            <span :class="{ reason: entry.reason }">{{ statusText(entry) }}</span>
          </li>
        </ul>
        <p v-if="history.total > history.entries.length" class="muted">
          {{ t("suggest.more", { count: formatNumber(history.total - history.entries.length) }) }}
        </p>
        <p class="muted">{{ t("history.explain") }}</p>
      </template>
      <div class="actions">
        <button v-if="hasItemsInBin" type="button" @click="openBin">
          {{ t("setting.recycleBin") }}
        </button>
        <button type="button" class="primary" @click="dialog!.close()">
          {{ t("settings.close") }}
        </button>
      </div>
    </div>
  </dialog>
</template>
