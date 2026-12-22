import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { effectScope, type EffectScope } from "vue";
import { useSnowPause } from "../src/snow";

let scope: EffectScope | undefined;

function watchPause() {
  scope = effectScope();
  return scope.run(useSnowPause)!;
}

function fakeBattery(charging: boolean) {
  const battery = Object.assign(new EventTarget(), { charging });
  vi.stubGlobal("navigator", { getBattery: () => Promise.resolve(battery) });
  return battery;
}

function fakeReducedMotion() {
  const query = Object.assign(new EventTarget(), { matches: false });
  vi.stubGlobal("matchMedia", () => query);
  return query;
}

beforeEach(() => mockIPC(() => {}, { shouldMockEvents: true }));

afterEach(() => {
  scope?.stop();
  clearMocks();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("pauses on battery power and goes on when plugged in", async () => {
  const battery = fakeBattery(false);
  const pause = watchPause();
  await vi.waitFor(() => expect(pause.value).toBe("battery"));
  battery.charging = true;
  battery.dispatchEvent(new Event("chargingchange"));
  expect(pause.value).toBeUndefined();
});

it("pauses while Windows animations are off", () => {
  const motion = fakeReducedMotion();
  const pause = watchPause();
  expect(pause.value).toBeUndefined();
  motion.matches = true;
  motion.dispatchEvent(new Event("change"));
  expect(pause.value).toBe("animations");
});

it("pauses while the window is minimized and stops listening afterwards", async () => {
  const pause = watchPause();
  await vi.waitFor(async () => {
    await emit("minimized", true);
    expect(pause.value).toBe("minimized");
  });
  await emit("minimized", false);
  expect(pause.value).toBeUndefined();
  scope!.stop();
  await new Promise((resolve) => setTimeout(resolve));
  await emit("minimized", true);
  expect(pause.value).toBeUndefined();
});
