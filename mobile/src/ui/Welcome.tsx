import React from "react";
import { StyleSheet, View } from "react-native";
import type { App, AppState } from "../state/app";
import { Mark } from "./icons";
import { Button, Notice, Page, T } from "./parts";
import { color, font, space } from "./theme";

const PROBLEMS: Record<string, string> = {
  unreadable: "That link isn't a Plutos pairing link. Scan the QR again, or make a new one.",
  unpaired: "Pairing didn't finish, so this phone isn't paired any more. Scan the code on your computer again.",
  newer: "That link is from a newer version of Plutos. Update this app, then scan again.",
};

const HOW = [
  "On your computer, open Settings, then Control from your phone.",
  "Choose Pair another phone. A QR appears.",
  "Scan it with this phone, using the button below.",
];

export function Welcome({ app, state, onScan }: { app: App; state: AppState; onScan?: () => void }) {
  const problem = state.boot.name === "welcome" ? state.boot.problem : undefined;
  return (
    <Page label="Welcome">
      <View style={s.mark}>
        <Mark size={56} />
      </View>
      <T v="bootTitle" accessibilityRole="header">
        Control your computer from here
      </T>
      <T style={s.lede}>Send a task, answer a question, see the screen. Everything is sealed between this phone and your computer.</T>
      {problem && <Notice bad>{PROBLEMS[problem] ?? PROBLEMS.unreadable}</Notice>}
      <View style={s.how} accessibilityRole="list">
        {HOW.map((text, i) => (
          <View key={i} style={s.step} accessible accessibilityLabel={`${i + 1}. ${text}`}>
            <View style={s.num}>
              <T style={s.numText} maxFontSizeMultiplier={1.4}>
                {i + 1}
              </T>
            </View>
            <T style={s.stepText}>{text}</T>
          </View>
        ))}
      </View>
      <View style={s.actions}>
        <Button kind="primary" label="Scan the code on your computer" onPress={onScan} />
        <Button kind="outline" label="Try the demo" onPress={() => app.startDemo()} />
      </View>
    </Page>
  );
}

const s = StyleSheet.create({
  mark: { marginBottom: 6 },
  lede: { color: color.grey, maxWidth: 360 },
  how: { gap: 14, alignSelf: "stretch" },
  step: { flexDirection: "row", gap: space.m, alignItems: "flex-start" },
  num: { width: 30, height: 30, borderRadius: 15, backgroundColor: color.moon, alignItems: "center", justifyContent: "center" },
  numText: { fontFamily: font.heading, fontSize: 13, lineHeight: 16, color: color.rustLight },
  stepText: { flex: 1, paddingTop: 3 },
  actions: { alignSelf: "stretch", gap: 10, marginTop: 6 },
});
