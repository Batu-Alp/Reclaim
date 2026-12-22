<script setup lang="ts">
import { computed, shallowRef, watch } from "vue";
import {
  groups,
  loadSuggestions,
  openWindowsSetting,
  revealInExplorer,
  type Group,
  type Suggestion,
} from "../api";
import { formatDate, formatNumber, formatSize, t } from "../i18n";

const props = defineProps<{ scanId: number; selected: Set<number>; version: number }>();
const emit = defineEmits<{ error: [error: unknown] }>();

const suggestions = shallowRef<Suggestion[]>();
const byGroup = computed(() =>
  groups.map((group) => ({
    group,
    items: (suggestions.value ?? []).filter((s) => s.group === group),
  })),
);

async function load() {
  try {
    suggestions.value = await loadSuggestions(props.scanId);
  } catch (error) {
    emit("error", error);
  }
}
// A new version means that something was moved to the Recycle Bin.
watch(() => props.version, load, { immediate: true });

const allSelected = (suggestion: Suggestion) =>
  suggestion.items.every((item) => props.selected.has(item.id));

function toggleShown(suggestion: Suggestion) {
  const clear = allSelected(suggestion);
  for (const { id } of suggestion.items) {
    if (clear) props.selected.delete(id);
    else props.selected.add(id);
  }
}

function toggle(id: number) {
  if (!props.selected.delete(id)) props.selected.add(id);
}

/** Only things Reclaim can delete promise free space. */
function sizeText(suggestion: Suggestion): string {
  const size = formatSize(suggestion.bytes);
  return t(suggestion.deletable ? "suggest.frees" : "suggest.uses", { size });
}

const freeable = (group: Group) =>
  (suggestions.value ?? [])
    .filter((s) => s.group === group && s.deletable)
    .reduce((sum, s) => sum + s.bytes, 0);

const run = (action: Promise<void>) => action.catch((error) => emit("error", error));
</script>

<template>
  <div class="suggestions">
    <p v-if="!suggestions" class="empty" role="status">{{ t("suggest.loading") }}</p>
    <section v-for="{ group, items } in suggestions ? byGroup : []" :key="group" :class="group">
      <header>
        <h2>{{ t(`suggest.group.${group}`) }}</h2>
        <span v-if="freeable(group)" class="group-size">
          {{ t("suggest.frees", { size: formatSize(freeable(group)) }) }}
        </span>
        <p class="muted">{{ t(`suggest.group.${group}.help`) }}</p>
      </header>
      <p v-if="items.length === 0" class="none muted">{{ t("suggest.none") }}</p>
      <details v-for="item in items" :key="item.rule">
        <summary>
          <span class="rule-title">{{ t(`rule.${item.rule}.title`) }}</span>
          <span class="rule-size">{{ sizeText(item) }}</span>
        </summary>
        <dl>
          <dt>{{ t("suggest.what") }}</dt>
          <dd>{{ t(`rule.${item.rule}.what`) }}</dd>
          <dt>{{ t(group === "dontTouch" ? "suggest.whyNot" : "suggest.why") }}</dt>
          <dd>{{ t(`rule.${item.rule}.why`) }}</dd>
          <dt>{{ t(group === "dontTouch" ? "suggest.instead" : "suggest.effect") }}</dt>
          <dd>
            {{ t(`rule.${item.rule}.effect`) }}
            <button
              v-if="item.setting"
              type="button"
              class="setting"
              @click="run(openWindowsSetting(item.setting))"
            >
              {{ t(`setting.${item.setting}`) }}
            </button>
          </dd>
        </dl>
        <button
          v-if="item.deletable && item.items.length > 1"
          type="button"
          class="quiet select-shown"
          @click="toggleShown(item)"
        >
          {{ t(allSelected(item) ? "select.none" : "select.shown") }}
        </button>
        <ul>
          <li v-for="entry in item.items" :key="entry.id" :class="{ selectable: item.deletable }">
            <input
              v-if="item.deletable"
              type="checkbox"
              :checked="selected.has(entry.id)"
              :aria-label="t('select.item', { name: entry.path })"
              @change="toggle(entry.id)"
            />
            <button
              type="button"
              class="path"
              :title="t('list.reveal', { name: entry.path })"
              @click="run(revealInExplorer(scanId, entry.id))"
            >
              {{ entry.path }}
            </button>
            <span class="muted">{{ formatDate(entry.modified) }}</span>
            <span class="item-size">{{ formatSize(entry.bytes) }}</span>
          </li>
        </ul>
        <p v-if="item.itemCount > item.items.length" class="more muted">
          {{ t("suggest.more", { count: formatNumber(item.itemCount - item.items.length) }) }}
        </p>
      </details>
    </section>
  </div>
</template>
