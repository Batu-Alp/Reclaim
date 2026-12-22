// Decides when snow may fall. Drawing is in SnowLayer.vue.
import { onScopeDispose, readonly, ref, type Ref } from "vue";
import { onMinimized } from "./api";

export type PauseReason = "minimized" | "animations" | "battery";

interface Battery extends EventTarget {
  charging: boolean;
}

/** Why snow has to pause right now, kept up to date while the component lives. */
export function useSnowPause(): Readonly<Ref<PauseReason | undefined>> {
  const reason = ref<PauseReason>();
  // Windows turns this on when its animation effects are switched off.
  const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
  let battery: Battery | undefined;
  let minimized = false;
  let disposed = false;

  const update = () => {
    if (minimized) reason.value = "minimized";
    else if (reducedMotion.matches) reason.value = "animations";
    else reason.value = battery && !battery.charging ? "battery" : undefined;
  };
  update();
  const listening = onMinimized((value) => {
    minimized = value;
    update();
  });
  reducedMotion.addEventListener("change", update);
  // A computer without a battery reports that it is charging.
  (navigator as { getBattery?: () => Promise<Battery> }).getBattery?.().then(
    (found) => {
      if (disposed) return;
      battery = found;
      battery.addEventListener("chargingchange", update);
      update();
    },
    () => {},
  );

  onScopeDispose(() => {
    disposed = true;
    listening.then((stop) => stop()).catch(console.error);
    reducedMotion.removeEventListener("change", update);
    battery?.removeEventListener("chargingchange", update);
  });
  return readonly(reason);
}
