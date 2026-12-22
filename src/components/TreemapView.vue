<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { loadTreemap, type MapNode } from "../api";
import { formatNumber, formatSize, locale, t } from "../i18n";
import { settings } from "../settings";
import { cellAt, HEADER_HEIGHT, layout, type Cell } from "../treemap";

/** `version` goes up when something was moved to the Recycle Bin. */
const props = defineProps<{ scanId: number; folder: number; version: number }>();
const emit = defineEmits<{ open: [id: number]; error: [error: unknown] }>();

const kinds = ["media", "document", "archive", "program", "other", "folder"] as const;
const LABEL_FONT = '12px "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif';

const canvas = ref<HTMLCanvasElement>();
const legend = ref<HTMLElement>();
const nodes = shallowRef<MapNode[]>();
const size = shallowRef({ width: 0, height: 0, scale: 1 });
const pointer = shallowRef<{ x: number; y: number }>();
const themeChanges = ref(0);

const cells = computed(() => layout(nodes.value ?? [], size.value.width, size.value.height));
const hovered = computed(
  () => pointer.value && cellAt(cells.value, pointer.value.x, pointer.value.y),
);
/** What a click opens: the folder under the pointer or the one around the file. */
const target = computed(() => {
  const all = nodes.value;
  if (!all || !hovered.value) return undefined;
  const { node } = hovered.value;
  const folder = node.kind === "folder" ? node : all[node.parent]!;
  return folder === all[0] || folder.moved ? undefined : folder;
});
const share = computed(() => {
  const total = nodes.value?.[0]?.bytes;
  if (!total || !hovered.value) return "";
  return new Intl.NumberFormat(locale.value, { style: "percent", maximumFractionDigits: 1 }).format(
    hovered.value.node.bytes / total,
  );
});
/** Not part of the drawing, so moving the pointer stays cheap on large maps. */
const outlineStyle = computed(() => {
  const { x, y, width, height } = hovered.value ?? { x: 0, y: 0, width: 0, height: 0 };
  return { left: `${x}px`, top: `${y}px`, width: `${width}px`, height: `${height}px` };
});
/** Stays inside the map: right of the pointer in the left half, else left of it. */
const tooltipStyle = computed(() => {
  const { x, y } = pointer.value ?? { x: 0, y: 0 };
  const { width, height } = size.value;
  return {
    ...(x < width / 2 ? { left: `${x + 14}px` } : { right: `${width - x + 14}px` }),
    ...(y < height / 2 ? { top: `${y + 14}px` } : { bottom: `${height - y + 14}px` }),
  };
});

const nameOf = (node: MapNode) =>
  node.kind === "rest" ? t("map.rest", { count: formatNumber(node.count) }) : node.name;

let generation = 0;
watch(
  () => [props.folder, props.version],
  async () => {
    const current = ++generation;
    try {
      const loaded = await loadTreemap(props.scanId, props.folder);
      // The user may have opened another folder in the meantime.
      if (current === generation) nodes.value = loaded;
    } catch (error) {
      if (current === generation) emit("error", error);
    }
  },
  { immediate: true },
);

function openAt(event: MouseEvent) {
  pointer.value = { x: event.offsetX, y: event.offsetY };
  if (target.value) emit("open", target.value.id!);
}

/** Dark or light text, whichever is easier to read on this colour. */
function inkOn(color: string): string {
  const [red = 0, green = 0, blue = 0] = (color.match(/[\d.]+/g) ?? []).map((value) => {
    const channel = Number(value) / 255;
    return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
  });
  const luminance = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
  return luminance > 0.2 ? "#101b20" : "#ffffff";
}

/** Shortens the text until it fits. Empty if not even a few letters do. */
function fit(context: CanvasRenderingContext2D, text: string, width: number): string {
  if (context.measureText(text).width <= width) return text;
  let low = 0;
  let high = Math.min(text.length, 200);
  while (low < high) {
    const middle = Math.ceil((low + high) / 2);
    if (context.measureText(`${text.slice(0, middle)}…`).width <= width) low = middle;
    else high = middle - 1;
  }
  return low < 3 ? "" : `${text.slice(0, low)}…`;
}

function draw() {
  const context = canvas.value?.getContext("2d");
  if (!context || !legend.value) return;
  const { width, height, scale } = size.value;
  canvas.value!.width = Math.round(width * scale);
  canvas.value!.height = Math.round(height * scale);
  context.setTransform(scale, 0, 0, scale, 0, 0);
  context.font = LABEL_FONT;
  context.textBaseline = "middle";

  // The canvas cannot read light-dark(), so the legend resolves the colours.
  const swatches = legend.value.querySelectorAll("i");
  const colors = new Map<string, string>(
    kinds.map((kind, i) => [kind, getComputedStyle(swatches[i]!).backgroundColor]),
  );
  colors.set("rest", colors.get("folder")!);
  const { color: text, backgroundColor: surface } = getComputedStyle(canvas.value!);

  for (const cell of cells.value) drawCell(context, cell, colors, surface, text);
}

function drawCell(
  context: CanvasRenderingContext2D,
  { x, y, width, height, node, hasHeader, isOpen }: Cell,
  colors: Map<string, string>,
  surface: string,
  text: string,
) {
  const color = colors.get(node.kind)!;
  // A gap in the surface colour separates neighbours. Tiny cells need the space.
  const gap = Math.min(width, height) > 6 ? 1 : 0.25;
  context.fillStyle = surface;
  context.fillRect(x, y, width, height);
  context.globalAlpha = node.moved ? 0.35 : 1;
  context.fillStyle = color;
  context.fillRect(x + gap, y + gap, width - 2 * gap, height - 2 * gap);
  context.globalAlpha = 1;

  const room = width - 14;
  if ((isOpen && !hasHeader) || room < 30 || height < HEADER_HEIGHT) return;
  context.fillStyle = node.moved ? text : inkOn(color);
  const line = (value: string, middle: number) =>
    context.fillText(fit(context, value, room), x + 7, middle);
  const bytes = formatSize(node.bytes);
  if (hasHeader) {
    line(`${nameOf(node)}  ${bytes}`, y + HEADER_HEIGHT / 2 + 1);
  } else {
    line(nameOf(node), y + 12);
    if (height >= 40) line(bytes, y + 28);
  }
}

watch([cells, locale, () => settings.value.theme, themeChanges], draw, { flush: "post" });

const windowsTheme = matchMedia("(prefers-color-scheme: dark)");
const onThemeChange = () => (themeChanges.value += 1);
let observer: ResizeObserver | undefined;
onMounted(() => {
  observer = new ResizeObserver(([entry]) => {
    const { width, height } = entry!.contentRect;
    pointer.value = undefined;
    size.value = { width, height, scale: devicePixelRatio };
  });
  // Unlike the size in CSS pixels, this also changes with the display scale.
  observer.observe(canvas.value!, { box: "device-pixel-content-box" });
  windowsTheme.addEventListener("change", onThemeChange);
});
onBeforeUnmount(() => {
  generation += 1;
  observer?.disconnect();
  windowsTheme.removeEventListener("change", onThemeChange);
});
</script>

<template>
  <div class="map">
    <ul ref="legend" class="legend">
      <li v-for="kind in kinds" :key="kind">
        <i :class="kind" aria-hidden="true"></i>{{ t(`map.${kind}`) }}
      </li>
    </ul>
    <div class="map-area">
      <!-- The list shows the same items to people who cannot use the map. -->
      <canvas
        ref="canvas"
        role="img"
        :aria-label="t('map.label', { name: nodes?.[0]?.name ?? '' })"
        :class="{ clickable: target }"
        @pointermove="pointer = { x: $event.offsetX, y: $event.offsetY }"
        @pointerleave="pointer = undefined"
        @click="openAt"
      ></canvas>
      <p v-if="nodes?.length === 1" class="empty">{{ t("map.empty") }}</p>
      <div v-if="hovered" class="outline" :style="outlineStyle"></div>
      <div v-if="hovered" class="tooltip" :style="tooltipStyle">
        <strong>{{ nameOf(hovered.node) }}</strong>
        <span>{{ t("map.share", { size: formatSize(hovered.node.bytes), share }) }}</span>
        <span v-if="hovered.node.moved">{{ t("tag.moved") }}</span>
        <span v-else-if="target" class="muted">{{ t("map.open", { name: target.name }) }}</span>
      </div>
    </div>
  </div>
</template>
