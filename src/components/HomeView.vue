<script setup lang="ts">
import { onMounted, ref } from "vue";
import { listDrives, pickFolder, type Drive } from "../api";
import { formatSize, t } from "../i18n";

const emit = defineEmits<{ scan: [path: string]; error: [error: unknown] }>();

const drives = ref<Drive[]>();

onMounted(async () => {
  try {
    drives.value = await listDrives();
  } catch (error) {
    drives.value = [];
    emit("error", error);
  }
});

async function chooseFolder() {
  try {
    const path = await pickFolder();
    if (path) emit("scan", path);
  } catch (error) {
    emit("error", error);
  }
}

const usedShare = (drive: Drive) => 1 - drive.freeBytes / drive.totalBytes;

const driveName = (drive: Drive) =>
  drive.label || t(drive.kind === "removable" ? "home.removable" : "home.localDisk");
</script>

<template>
  <section class="home">
    <h1>{{ t("home.title") }}</h1>
    <p class="intro">{{ t("home.intro") }}</p>

    <div class="section-head">
      <h2>{{ t("home.drives") }}</h2>
      <button type="button" @click="chooseFolder">{{ t("home.chooseFolder") }}</button>
    </div>
    <p v-if="drives?.length === 0" class="muted">{{ t("home.noDrives") }}</p>
    <ul class="drives">
      <li v-for="drive in drives" :key="drive.path">
        <div class="drive-name">
          <strong>{{ drive.path.replace("\\", "") }}</strong>
          <span>{{ driveName(drive) }}</span>
        </div>
        <div class="drive-usage">
          <div class="meter" :class="{ full: usedShare(drive) > 0.9 }">
            <div :style="{ width: `${usedShare(drive) * 100}%` }"></div>
          </div>
          <span class="muted">
            {{
              t("home.free", {
                free: formatSize(drive.freeBytes),
                total: formatSize(drive.totalBytes),
              })
            }}
          </span>
        </div>
        <button
          type="button"
          class="primary"
          :aria-label="`${t('home.scan')} ${drive.path}`"
          @click="emit('scan', drive.path)"
        >
          {{ t("home.scan") }}
        </button>
      </li>
    </ul>
  </section>
</template>
