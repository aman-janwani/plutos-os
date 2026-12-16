import React, { useState } from "react";
import { Animated, KeyboardAvoidingView, Pressable, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { App, AppState, Tab } from "../state/app";
import { DemoBanner } from "./DemoBanner";
import { IconQuestion, IconScreen, IconTasks, Mark } from "./icons";
import { Button, T } from "./parts";
import { Questions } from "./Questions";
import { ScreenTab } from "./ScreenTab";
import { Tasks } from "./Tasks";
import { color, font, radius, space, type } from "./theme";
import { useBreath } from "./useApp";

type Props = { app: App; state: AppState };

function statusLine(s: AppState): { text: string; live: boolean } {
  // The demo is not a connection: it works offline and never claims to be connected.
  if (s.demo) return { text: "Demo", live: false };
  if (!s.online) return { text: "This phone is offline", live: false };
  switch (s.conn) {
    case "live":
      return { text: "Connected", live: true };
    case "connecting":
      return { text: "Connecting…", live: false };
    case "offline":
      return { text: "Reconnecting…", live: false };
    case "unreachable":
      return { text: "Can't reach it", live: false };
    default:
      return { text: "Removed", live: false };
  }
}

function Pip({ live }: { live: boolean }) {
  const breath = useBreath(live, 2600);
  return (
    <View style={s.pipBox}>
      {live && (
        <Animated.View
          style={[
            s.pipGlow,
            {
              opacity: breath.interpolate({ inputRange: [0, 1], outputRange: [0.5, 0] }),
              transform: [{ scale: breath.interpolate({ inputRange: [0, 1], outputRange: [1, 2.6] }) }],
            },
          ]}
        />
      )}
      <View style={[s.pip, live && s.pipLive]} />
    </View>
  );
}

export function Banner({ app, state }: Props) {
  const [sure, setSure] = useState(false);
  const name = state.computerName || "your computer";
  // In the demo the banner above says what is going on; the network doesn't matter.
  if (state.demo) return null;
  if (!state.online) {
    return (
      <View style={s.banner} accessible accessibilityLiveRegion="polite">
        <T v="small">No connection. This phone will reconnect when the network is back.</T>
      </View>
    );
  }
  if (state.conn === "unreachable") {
    return (
      <View style={[s.banner, s.bannerBad]}>
        <View accessible accessibilityRole="alert">
          <T v="small" style={s.bad}>
            Can't reach {name}. It may be switched off, or this phone may have been removed.
          </T>
        </View>
        <View style={s.row}>
          <Button small kind="soft" label="Try again" onPress={() => app.wake()} />
          {sure ? (
            <Button small kind="danger" label="Forget this computer" onPress={() => app.forget()} />
          ) : (
            <Button small kind="quiet" label="Forget it…" onPress={() => setSure(true)} />
          )}
        </View>
      </View>
    );
  }
  if (state.conn === "offline" || state.conn === "connecting") {
    return (
      <View style={s.banner} accessible accessibilityLiveRegion="polite">
        <T v="small">{state.conn === "offline" ? `Lost the connection to ${name}. Reconnecting…` : `Connecting to ${name}…`}</T>
      </View>
    );
  }
  return null;
}

const TABS: { id: Tab; label: string; Icon: typeof IconTasks }[] = [
  { id: "tasks", label: "Tasks", Icon: IconTasks },
  { id: "questions", label: "Questions", Icon: IconQuestion },
  { id: "screen", label: "Screen", Icon: IconScreen },
];

function TabBar({ app, state }: Props) {
  const inset = useSafeAreaInsets();
  const waiting = state.questions.length;
  return (
    <View style={[s.tabs, { paddingBottom: inset.bottom }]} accessibilityRole="tablist">
      {TABS.map(({ id, label, Icon }) => {
        const on = state.tab === id;
        const count = id === "questions" && waiting > 0 ? waiting : 0;
        return (
          <Pressable
            key={id}
            style={s.tab}
            accessibilityRole="tab"
            accessibilityLabel={count ? `${label}, ${count} waiting` : label}
            accessibilityState={{ selected: on }}
            onPress={() => app.setTab(id)}
          >
            {on && <View style={s.tabMark} />}
            <View>
              <Icon size={24} color={on ? color.ice : color.grey} />
              {count > 0 && (
                <View style={s.badge}>
                  <Text style={s.badgeText} maxFontSizeMultiplier={1.3}>
                    {count}
                  </Text>
                </View>
              )}
            </View>
            <Text style={[s.tabLabel, on && s.tabLabelOn]} maxFontSizeMultiplier={1.4}>
              {label}
            </Text>
          </Pressable>
        );
      })}
    </View>
  );
}

export function Main({ app, state }: Props) {
  const inset = useSafeAreaInsets();
  const [menu, setMenu] = useState(false);
  const line = statusLine(state);
  const viewOnly = state.level === "view_only";
  return (
    // Android draws edge to edge, so the window no longer resizes for the
    // keyboard: the screen makes room itself, as on iOS.
    <KeyboardAvoidingView style={s.app} behavior="padding">
      <View style={[s.top, { paddingTop: inset.top + 10 }]}>
        <Mark size={30} />
        <View style={s.topName} accessible accessibilityRole="header">
          <T style={s.computer} numberOfLines={1}>
            {state.computerName || "Your computer"}
          </T>
          <View style={s.status}>
            <Pip live={line.live} />
            <T v="footnote">
              {line.text}
              {viewOnly ? " · View only" : ""}
            </T>
          </View>
        </View>
        {!state.demo && (
          <Pressable
            style={({ pressed }) => [s.iconBtn, pressed && s.iconBtnPressed]}
            accessibilityRole="button"
            accessibilityLabel="This phone's settings"
            accessibilityState={{ expanded: menu }}
            onPress={() => setMenu(!menu)}
          >
            <View style={s.dots}>
              <View style={s.dotSmall} />
              <View style={s.dotSmall} />
              <View style={s.dotSmall} />
            </View>
          </Pressable>
        )}
      </View>
      {menu && !state.demo && (
        <View style={s.sheet} accessibilityViewIsModal accessibilityLabel="This phone">
          <T>
            Paired with <Text style={s.strong}>{state.computerName || "your computer"}</Text>.{" "}
            {viewOnly ? "This phone can look but not change anything." : "This phone can send tasks and answer questions."}
          </T>
          <Button
            kind="danger"
            label="Forget this computer"
            onPress={() => {
              setMenu(false);
              app.forget();
            }}
          />
          <T v="footnote">This only removes it from this phone. To stop it from the computer's side, remove the phone in Plutos settings.</T>
          <Button small kind="quiet" label="Close" onPress={() => setMenu(false)} />
        </View>
      )}
      {state.demo && <DemoBanner app={app} />}
      <Banner app={app} state={state} />
      <View style={s.content}>
        {state.tab === "tasks" && <Tasks app={app} state={state} />}
        {state.tab === "questions" && <Questions app={app} state={state} />}
        {state.tab === "screen" && <ScreenTab app={app} state={state} />}
      </View>
      <TabBar app={app} state={state} />
    </KeyboardAvoidingView>
  );
}

const s = StyleSheet.create({
  app: { flex: 1, backgroundColor: color.boot },
  top: { flexDirection: "row", alignItems: "center", gap: space.m, paddingHorizontal: space.l, paddingBottom: 10 },
  topName: { flex: 1, minWidth: 0 },
  computer: { fontFamily: font.semibold, letterSpacing: -0.16 },
  status: { flexDirection: "row", alignItems: "center", gap: 7 },
  pipBox: { width: 8, height: 8 },
  pip: { width: 8, height: 8, borderRadius: 4, backgroundColor: color.grey },
  pipLive: { backgroundColor: color.haze },
  pipGlow: { ...StyleSheet.absoluteFill, borderRadius: 4, backgroundColor: color.haze },
  iconBtn: { width: 44, height: 44, borderRadius: 22, alignItems: "center", justifyContent: "center" },
  iconBtnPressed: { backgroundColor: color.moon },
  dots: { gap: 3, alignItems: "center" },
  dotSmall: { width: 4, height: 4, borderRadius: 2, backgroundColor: color.grey },
  sheet: {
    gap: space.m,
    marginHorizontal: space.m,
    marginBottom: space.s,
    padding: space.l,
    borderRadius: 18,
    backgroundColor: color.moon,
    borderWidth: 1,
    borderColor: color.line,
    shadowColor: "#000",
    shadowOpacity: 0.5,
    shadowRadius: 20,
    shadowOffset: { width: 0, height: 12 },
    elevation: 12,
  },
  strong: { fontFamily: font.semibold },
  banner: { gap: 10, marginHorizontal: space.l, marginBottom: 6, paddingVertical: 10, paddingHorizontal: 14, borderRadius: radius.field, backgroundColor: color.moon },
  bannerBad: { backgroundColor: color.badFill },
  bad: { color: color.bad },
  row: { flexDirection: "row", flexWrap: "wrap", gap: 10, alignItems: "center" },
  content: { flex: 1, minHeight: 0 },
  tabs: { flexDirection: "row", backgroundColor: color.raise, borderTopWidth: 1, borderTopColor: color.line },
  tab: { flex: 1, alignItems: "center", gap: 3, paddingTop: 10, paddingBottom: 9, minHeight: 56 },
  tabMark: { position: "absolute", top: -1, width: 30, height: 3, borderBottomLeftRadius: 3, borderBottomRightRadius: 3, backgroundColor: color.rustLight },
  tabLabel: { ...type.caption, fontFamily: font.medium, color: color.grey },
  tabLabelOn: { color: color.ice },
  badge: {
    position: "absolute",
    top: -6,
    left: 14,
    minWidth: 18,
    minHeight: 18,
    paddingHorizontal: 5,
    borderRadius: 9,
    backgroundColor: color.rustLight,
    alignItems: "center",
    justifyContent: "center",
  },
  badgeText: { fontFamily: font.bold, fontSize: 11, lineHeight: 14, color: color.boot },
});
