<script setup lang="ts" generic="T">
import { computed, onBeforeUnmount, onMounted, ref, shallowReactive, watch } from "vue";
import type { Page } from "../api";
import { formatNumber, t } from "../i18n";

/**
 * Renders only the visible rows and loads them page by page. A new `load`
 * function means new contents. Must match `--row-height` in styles.css.
 */
const ROW_HEIGHT = 52;
const PAGE_SIZE = 100;
const OVERSCAN = 6;
/** Browsers limit element height, and nobody scrolls further than this. */
const MAX_ROWS = 10_000;

const props = defineProps<{
  load: (offset: number, limit: number) => Promise<Page<T>>;
  emptyText: string;
  showCount?: boolean;
  note?: string;
}>();
const emit = defineEmits<{ error: [error: unknown] }>();
defineSlots<{ head?(): unknown; row(props: { row: T }): unknown }>();

const viewport = ref<HTMLElement>();
const scrollTop = ref(0);
const height = ref(600);
const total = ref<number>();
const loading = ref(false);
const pages = shallowReactive(new Map<number, T[]>());
const requested = new Set<number>();
let generation = 0;

const shown = computed(() => Math.min(total.value ?? 0, MAX_ROWS));
const first = computed(() => Math.max(0, Math.floor(scrollTop.value / ROW_HEIGHT) - OVERSCAN));
const last = computed(() =>
  Math.min(shown.value, Math.ceil((scrollTop.value + height.value) / ROW_HEIGHT) + OVERSCAN),
);
const visible = computed(() => {
  const rows: { index: number; row?: T }[] = [];
  for (let index = first.value; index < last.value; index++) {
    rows.push({ index, row: pages.get(Math.floor(index / PAGE_SIZE))?.[index % PAGE_SIZE] });
  }
  return rows;
});

async function loadPage(page: number, reset = false) {
  if (requested.has(page)) return;
  requested.add(page);
  const current = generation;
  try {
    const result = await props.load(page * PAGE_SIZE, PAGE_SIZE);
    if (current !== generation) return;
    // Old rows stay on screen until the new ones are here, to avoid flicker.
    if (reset) {
      loading.value = false;
      pages.clear();
      scrollTop.value = 0;
      if (viewport.value) viewport.value.scrollTop = 0;
    }
    total.value = result.total;
    pages.set(page, result.rows);
  } catch (error) {
    if (current !== generation) return;
    requested.delete(page);
    loading.value = false;
    emit("error", error);
  }
}

watch(
  () => props.load,
  () => {
    generation += 1;
    requested.clear();
    loading.value = true;
    loadPage(0, true);
  },
  { immediate: true },
);

watch([first, last], () => {
  if (last.value === 0) return;
  const lastPage = Math.floor((last.value - 1) / PAGE_SIZE);
  for (let page = Math.floor(first.value / PAGE_SIZE); page <= lastPage; page++) loadPage(page);
});

let observer: ResizeObserver | undefined;
onMounted(() => {
  observer = new ResizeObserver(([entry]) => {
    if (entry && entry.contentRect.height > 0) height.value = entry.contentRect.height;
  });
  observer.observe(viewport.value!);
});
onBeforeUnmount(() => {
  generation += 1;
  observer?.disconnect();
});
</script>

<template>
  <div class="list">
    <p v-if="total && (showCount || total > shown)" class="muted list-count">
      {{
        t(total > shown ? "results.limited" : "results.count", {
          count: formatNumber(total),
          shown: formatNumber(shown),
        })
      }}
      <template v-if="note">· {{ note }}</template>
    </p>
    <slot v-if="total" name="head"></slot>
    <div ref="viewport" class="viewport" :aria-busy="loading" @scroll="scrollTop = viewport!.scrollTop">
      <p v-if="total === 0" class="empty">{{ emptyText }}</p>
      <ul :style="{ height: `${shown * ROW_HEIGHT}px` }">
        <li
          v-for="item in visible"
          :key="item.index"
          :style="{ transform: `translateY(${item.index * ROW_HEIGHT}px)` }"
        >
          <slot v-if="item.row" name="row" :row="item.row"></slot>
        </li>
      </ul>
    </div>
  </div>
</template>
