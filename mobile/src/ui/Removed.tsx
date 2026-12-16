import React from "react";
import { StyleSheet, View } from "react-native";
import type { App, AppState } from "../state/app";
import { Mark } from "./icons";
import { Button, Page, T } from "./parts";
import { color } from "./theme";

export function Removed({ app, state }: { app: App; state: AppState }) {
  return (
    <Page label="This phone was removed">
      <View style={s.mark}>
        <Mark size={56} dim />
      </View>
      <T v="bootTitle" accessibilityRole="header">
        This phone was removed from your computer
      </T>
      <T style={s.lede}>{state.computerName || "Your computer"} no longer lets this phone control it. Nothing from this phone will be answered.</T>
      <Button kind="primary" label="Pair again" onPress={() => app.forget()} style={s.stretch} />
    </Page>
  );
}

const s = StyleSheet.create({
  mark: { marginBottom: 6 },
  lede: { color: color.grey, maxWidth: 360 },
  stretch: { alignSelf: "stretch" },
});
