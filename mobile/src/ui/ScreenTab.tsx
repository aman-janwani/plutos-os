import React from "react";
import { Image, ScrollView, StyleSheet, View } from "react-native";
import type { App, AppState } from "../state/app";
import { IconRefresh, IconWarn } from "./icons";
import { Button, T } from "./parts";
import { color, space } from "./theme";
import { useNow } from "./useApp";

function ago(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 5) return "just now";
  if (s < 60) return `${s} seconds ago`;
  const m = Math.round(s / 60);
  return m === 1 ? "a minute ago" : `${m} minutes ago`;
}

export function ScreenTab({ app, state }: { app: App; state: AppState }) {
  const now = useNow(5000);
  const shot = state.shot;
  const url = "url" in shot ? shot.url : undefined;
  const at = "at" in shot ? shot.at : undefined;
  const loading = shot.status === "loading";
  const ratio = shot.status === "ready" && shot.width > 0 && shot.height > 0 ? shot.width / shot.height : 16 / 9;
  return (
    <ScrollView style={s.flex} contentContainerStyle={s.content}>
      <View style={[s.frame, { aspectRatio: ratio }, loading && s.loading]}>
        {url ? (
          <Image
            source={{ uri: url }}
            style={s.picture}
            resizeMode="contain"
            accessible
            accessibilityRole="image"
            accessibilityLabel="The computer's screen. Private parts are covered."
          />
        ) : (
          <View style={s.empty} accessibilityLiveRegion="polite">
            {shot.status === "error" && <IconWarn color={color.bad} />}
            <T style={[s.grey, s.center]}>{shot.status === "error" ? shot.message : loading ? "Looking at the screen…" : "No picture yet."}</T>
          </View>
        )}
      </View>
      {shot.status === "error" && url && (
        <View accessible accessibilityRole="alert">
          <T style={s.bad}>{shot.message}</T>
        </View>
      )}
      <T v="footnote">{at ? `Taken ${ago(now - at)}. Private parts are covered.` : "Private parts of the screen are covered."}</T>
      <Button
        kind="primary"
        label={loading ? "Taking a picture…" : url ? "Refresh" : "Take a picture"}
        icon={IconRefresh}
        disabled={loading || state.conn !== "live"}
        onPress={() => app.refreshScreen()}
      />
    </ScrollView>
  );
}

const s = StyleSheet.create({
  flex: { flex: 1 },
  content: { gap: space.m, paddingTop: space.s, paddingHorizontal: space.l, paddingBottom: space.l },
  grey: { color: color.grey },
  bad: { color: color.bad },
  center: { textAlign: "center" },
  frame: { width: "100%", borderRadius: 18, backgroundColor: color.moon, borderWidth: 1, borderColor: color.line, overflow: "hidden", alignItems: "center", justifyContent: "center" },
  loading: { opacity: 0.55 },
  picture: { width: "100%", height: "100%" },
  empty: { alignItems: "center", gap: space.s, padding: 20 },
});
