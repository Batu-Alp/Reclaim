<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowReactive, shallowRef } from "vue";
import {
  folderTrail,
  queryEntries,
  revealInExplorer,
  ROOT_ID,
  skippedLocations,
  type Crumb,
  type Filter,
  type Query,
  type Row,
  type Skipped,
  type Sort,
  type SortKey,
  type Summary,
} from "../api";
import { formatDate, formatNumber, formatSize, t } from "../i18n";
import type { MessageKey } from "../messages";
import { isDialogOpen, isTyping } from "../shortcuts";
import DeleteDialog from "./DeleteDialog.vue";
import EntryIcon from "./EntryIcon.vue";
import FilterBar from "./FilterBar.vue";
import SuggestionsView from "./SuggestionsView.vue";
import TreemapView from "./TreemapView.vue";
import VirtualList from "./VirtualList.vue";

const props = defineProps<{ summary: Summary }>();
const emit = defineEmits<{ newScan: []; rescan: []; error: [error: unknown] }>();

type ListTab = "explore" | "files" | "folders";
type Tab = ListTab | "suggestions" | "skipped";
const tabs: Tab[] = ["explore", "suggestions", "files", "folders", "skipped"];
const columns: { key: SortKey; label: MessageKey }[] = [
  { key: "name", label: "list.name" },
  { key: "size", label: "list.size" },
  { key: "modified", label: "list.modified" },
];

/** Smaller gaps are normal while files are changing. */
const MIN_GAP_SHARE = 0.01;

const tab = ref<Tab>("explore");
const asMap = ref(false);
const filters = ref<{ files: Filter; folders: Filter }>({ files: {}, folders: {} });
const largestFirst: Sort = { key: "size", descending: true };
// Kept per tab, so "Largest files" never opens sorted by name.
const sorts = ref<Record<ListTab, Sort>>({
  explore: largestFirst,
  files: largestFirst,
  folders: largestFirst,
});
const listTab = computed<ListTab>(() =>
  tab.value === "files" || tab.value === "folders" ? tab.value : "explore",
);
const sort = computed(() => sorts.value[listTab.value]);
const trail = shallowRef<Crumb[]>([
  { id: ROOT_ID, name: props.summary.path, sizeOnDisk: props.summary.sizeOnDisk },
]);
const folder = computed(() => trail.value[trail.value.length - 1]!);

const filterBar = ref<InstanceType<typeof FilterBar>>();

/** Always starts empty. Only the user adds something. */
const selected = shallowReactive(new Set<number>());
const reviewing = shallowRef<number[]>();
/** Goes up when something was moved, so everything on screen reloads. */
const version = ref(0);

function toggle(id: number) {
  if (!selected.delete(id)) selected.add(id);
}

function closeReview(changed: boolean) {
  reviewing.value = undefined;
  if (!changed) return;
  selected.clear();
  version.value += 1;
}

const query = computed<Query>(() => {
  if (tab.value === "files" || tab.value === "folders") {
    return { view: { kind: tab.value }, filter: filters.value[tab.value], sort: sort.value };
  }
  return { view: { kind: "children", parent: folder.value.id }, filter: {}, sort: sort.value };
});

const gap = computed(() => {
  const drive = props.summary.drive;
  if (!drive) return undefined;
  const used = drive.totalBytes - drive.freeBytes;
  const missing = used - props.summary.sizeOnDisk;
  return missing > used * MIN_GAP_SHARE ? { used, missing } : undefined;
});

// A new function for every query is what tells the list to reload.
const loadEntries = computed(() => {
  const current = query.value;
  void version.value;
  return (offset: number, limit: number) =>
    queryEntries(props.summary.scanId, current, offset, limit);
});
const loadSkipped = (offset: number, limit: number) =>
  skippedLocations(props.summary.scanId, offset, limit);

function sortBy(key: SortKey) {
  const descending = sort.value.key === key ? !sort.value.descending : key !== "name";
  sorts.value[listTab.value] = { key, descending };
}

function ariaSort(key: SortKey) {
  if (sort.value.key !== key) return "none";
  return sort.value.descending ? "descending" : "ascending";
}

async function openFolder(id: number) {
  try {
    trail.value = await folderTrail(props.summary.scanId, id);
    tab.value = "explore";
  } catch (error) {
    emit("error", error);
  }
}

async function search() {
  if (tab.value !== "files" && tab.value !== "folders") tab.value = "files";
  await nextTick();
  filterBar.value?.focus();
}

function onKey(event: KeyboardEvent) {
  if (event.ctrlKey && !event.altKey && event.key.toLowerCase() === "f") {
    // The search of the browser engine would only see the rows on screen.
    event.preventDefault();
    if (!isDialogOpen()) search();
  } else if (event.key === "Backspace" && tab.value === "explore") {
    const above = trail.value.at(-2);
    if (above && !isDialogOpen() && !isTyping(event)) openFolder(above.id);
  }
}
onMounted(() => window.addEventListener("keydown", onKey));
onBeforeUnmount(() => window.removeEventListener("keydown", onKey));

function reveal(id: number) {
  revealInExplorer(props.summary.scanId, id).catch((error) => emit("error", error));
}

function tag(row: Row): { text: string; help?: string } | undefined {
  if (row.moved) return { text: t("tag.moved") };
  if (row.kind === "cloudFile") return { text: t("tag.cloud") };
  if (row.kind === "link") return { text: t("tag.link") };
  if (row.kind === "excluded") return { text: t("tag.excluded") };
  if (row.incomplete) return { text: t("tag.incomplete") };
  if (row.countedElsewhere) return { text: t("tag.shared"), help: t("tag.shared.help") };
  return undefined;
}

/** A folder nobody looked into has an unknown size, not an empty one. */
const isUnknown = (row: Row) =>
  row.kind === "excluded" || (row.incomplete && row.fileCount === 0);

function details(row: Row): string {
  if (tab.value !== "explore") return row.location;
  return row.kind === "directory" && !isUnknown(row) ? t("list.files", { count: formatNumber(row.fileCount) }) : "";
}

function share(row: Row): number {
  const total = folder.value.sizeOnDisk;
  return total === 0 || row.countedElsewhere ? 0 : row.sizeOnDisk / total;
}

function skipReason({ reason }: Skipped): string {
  return reason.kind === "os"
    ? t("skipped.os", { code: reason.code })
    : t(`skipped.${reason.kind}`);
}
</script>

<template>
  <section class="results">
    <div class="results-head">
      <div>
        <h1>{{ summary.path }}</h1>
        <p>
          {{
            t("results.found", {
              size: formatSize(summary.sizeOnDisk),
              files: formatNumber(summary.fileCount),
            })
          }}
        </p>
      </div>
      <div class="head-actions">
        <button type="button" title="F5" @click="emit('rescan')">{{ t("results.rescan") }}</button>
        <button type="button" @click="emit('newScan')">{{ t("results.new") }}</button>
      </div>
    </div>
    <p v-if="gap" class="note">
      {{
        t(summary.excludedCount > 0 ? "results.gapExcluded" : "results.gap", {
          used: formatSize(gap.used),
          gap: formatSize(gap.missing),
        })
      }}
    </p>

    <p v-if="summary.excludedCount > 0" class="note">
      {{ t("results.excluded", { count: formatNumber(summary.excludedCount) }) }}
    </p>

    <nav class="tabs">
      <button
        v-for="name in tabs"
        :key="name"
        type="button"
        :aria-current="tab === name ? 'page' : undefined"
        @click="tab = name"
      >
        {{ t(`results.tab.${name}`, { count: formatNumber(summary.skippedCount) }) }}
      </button>
    </nav>

    <!-- Kept alive so the open explanations are still open on return. -->
    <KeepAlive>
      <SuggestionsView
        v-if="tab === 'suggestions'"
        :scan-id="summary.scanId"
        :selected="selected"
        :version="version"
        @error="emit('error', $event)"
      />
    </KeepAlive>

    <VirtualList
      v-if="tab === 'skipped'"
      key="skipped"
      :load="loadSkipped"
      :empty-text="t('list.emptySkipped')"
      @error="emit('error', $event)"
    >
      <template #row="{ row }: { row: Skipped }">
        <div class="row skipped-row">
          <span class="path" :title="row.path">{{ row.path }}</span>
          <span class="muted">{{ skipReason(row) }}</span>
        </div>
      </template>
    </VirtualList>

    <template v-else-if="tab !== 'suggestions'">
      <div v-if="tab === 'explore'" class="explore-head">
        <ol class="trail">
          <li v-for="crumb in trail" :key="crumb.id">
            <button
              type="button"
              class="quiet"
              :aria-current="crumb.id === folder.id ? 'location' : undefined"
              @click="openFolder(crumb.id)"
            >
              {{ crumb.name }}
            </button>
          </li>
        </ol>
        <div class="switch">
          <button type="button" :aria-pressed="!asMap" @click="asMap = false">
            {{ t("results.asList") }}
          </button>
          <button type="button" :aria-pressed="asMap" @click="asMap = true">
            {{ t("results.asMap") }}
          </button>
        </div>
      </div>
      <FilterBar v-else ref="filterBar" :key="tab" v-model="filters[tab]" :files="tab === 'files'" />

      <TreemapView
        v-if="tab === 'explore' && asMap"
        :scan-id="summary.scanId"
        :folder="folder.id"
        :version="version"
        @open="openFolder"
        @error="emit('error', $event)"
      />
      <VirtualList
        v-else
        :key="tab"
        :load="loadEntries"
        :empty-text="t(tab === 'explore' ? 'list.emptyFolder' : 'list.emptyFilter')"
        :show-count="tab !== 'explore'"
        :note="tab === 'folders' ? t('results.foldersNote') : undefined"
        @error="emit('error', $event)"
      >
        <template #head>
          <div class="row list-head">
            <span></span>
            <span></span>
            <button
              v-for="column in columns"
              :key="column.key"
              type="button"
              class="quiet"
              :class="[column.key, ariaSort(column.key)]"
              :aria-pressed="sort.key === column.key"
              @click="sortBy(column.key)"
            >
              {{ t(column.label) }}
            </button>
            <span></span>
          </div>
        </template>
        <template #row="{ row }: { row: Row }">
          <div class="row" :class="{ explore: tab === 'explore' }">
            <span v-if="row.moved"></span>
            <svg
              v-else-if="row.blocked"
              class="lock"
              viewBox="0 0 16 16"
              width="16"
              height="16"
              role="img"
            >
              <title>{{ t(`blocked.${row.blocked}`) }}</title>
              <path d="M4 7.5h8v6H4zM5.5 7.5V5a2.5 2.5 0 0 1 5 0v2.5" />
            </svg>
            <input
              v-else
              type="checkbox"
              :checked="selected.has(row.id)"
              :aria-label="t('select.item', { name: row.name })"
              @change="toggle(row.id)"
            />
            <EntryIcon :kind="row.kind" />
            <div class="name">
              <div class="name-line">
                <button
                  v-if="row.kind === 'directory'"
                  type="button"
                  class="folder-name"
                  :title="row.name"
                  @click="openFolder(row.id)"
                >
                  {{ row.name }}
                </button>
                <span v-else class="file-name" :title="row.name">{{ row.name }}</span>
                <span v-if="tag(row)" class="tag" :title="tag(row)?.help">{{ tag(row)?.text }}</span>
              </div>
              <span class="muted details" :title="details(row)">{{ details(row) }}</span>
            </div>
            <div class="size">
              <span>{{ isUnknown(row) ? "–" : formatSize(row.sizeOnDisk) }}</span>
              <div v-if="tab === 'explore'" class="meter">
                <div :style="{ width: `${share(row) * 100}%` }"></div>
              </div>
            </div>
            <span class="modified muted">{{ formatDate(row.modified) }}</span>
            <button
              type="button"
              class="quiet reveal"
              :title="t('list.reveal', { name: row.name })"
              :aria-label="t('list.reveal', { name: row.name })"
              @click="reveal(row.id)"
            >
              <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
                <path d="M6 3H3v10h10v-3M9 3h4v4M13 3 7.5 8.5" />
              </svg>
            </button>
          </div>
        </template>
      </VirtualList>
    </template>

    <div v-if="selected.size > 0" class="selection-bar">
      <span role="status">{{ t("select.count", { count: formatNumber(selected.size) }) }}</span>
      <button type="button" class="quiet" @click="selected.clear()">{{ t("select.none") }}</button>
      <button type="button" class="primary" @click="reviewing = [...selected]">
        {{ t("select.review") }}
      </button>
    </div>
    <DeleteDialog
      v-if="reviewing"
      :scan-id="summary.scanId"
      :ids="reviewing"
      @close="closeReview"
      @error="emit('error', $event)"
    />
  </section>
</template>
