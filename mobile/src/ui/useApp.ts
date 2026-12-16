import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { AccessibilityInfo, Animated, Easing } from "react-native";
import type { App, AppState } from "../state/app";
import { motion } from "./theme";

/** The app's state, kept current: the screen redraws whenever it changes. */
export function useAppState(app: App): AppState {
  return useSyncExternalStore(app.subscribe, app.get);
}

/** A clock that ticks every `ms`, for "12 seconds ago" and the question timers. */
export function useNow(ms = 1000): number {
  const [t, setT] = useState(() => Date.now());
  useEffect(() => {
    const id = setInterval(() => setT(Date.now()), ms);
    return () => clearInterval(id);
  }, [ms]);
  return t;
}

/**
 * A slow breath from 0 to 1 and back, for a working dot or the code's ring.
 * It stays still at 0 when the phone asks for reduced motion.
 */
export function useBreath(on = true, period: number = motion.loop * 2): Animated.Value {
  const v = useRef(new Animated.Value(0)).current;
  useEffect(() => {
    if (!on) return;
    let loop: Animated.CompositeAnimation | null = null;
    let alive = true;
    const start = (reduce: boolean) => {
      loop?.stop();
      loop = null;
      v.setValue(0);
      if (reduce || !alive) return;
      const half = { duration: period / 2, easing: Easing.inOut(Easing.ease), useNativeDriver: true };
      loop = Animated.loop(Animated.sequence([Animated.timing(v, { toValue: 1, ...half }), Animated.timing(v, { toValue: 0, ...half })]));
      loop.start();
    };
    AccessibilityInfo.isReduceMotionEnabled().then(start, () => start(true));
    const sub = AccessibilityInfo.addEventListener("reduceMotionChanged", start);
    return () => {
      alive = false;
      sub.remove();
      loop?.stop();
    };
  }, [on, period, v]);
  return v;
}
