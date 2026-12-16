import React from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import type { App, AppState, Question } from "../state/app";
import { Button, T } from "./parts";
import { color, font, radius, space } from "./theme";
import { useNow } from "./useApp";

const TOTAL = 10 * 60_000;

function left(ms: number): string {
  const s = Math.max(0, Math.ceil(ms / 1000));
  const m = Math.floor(s / 60);
  return m > 0 ? `${m} min ${s % 60 ? `${s % 60} s` : ""}`.trim() : `${s} s`;
}

function Card({ app, q, now, can }: { app: App; q: Question; now: number; can: boolean }) {
  const remaining = q.deadline - now;
  const fraction = Math.min(1, Math.max(0, remaining / TOTAL));
  const busy = q.busy !== undefined;
  return (
    <View style={s.card} accessibilityLabel={q.summary}>
      <View style={s.meta}>
        {q.where && (
          <View style={[s.place, q.where === "cloud" && s.placeCloud]}>
            <T v="footnote" style={[s.placeText, q.where === "cloud" && s.placeCloudText]}>
              {q.where === "cloud" ? "In the cloud" : "On this computer"}
            </T>
          </View>
        )}
        <T v="footnote" style={s.left}>
          {left(remaining)} left
        </T>
      </View>
      <T v="cardTitle" accessibilityRole="header">
        {q.summary}
      </T>
      {q.details.length > 0 && (
        <View style={s.details} accessibilityRole="list">
          {q.details.map((d, i) => (
            <T key={i} v="small" style={s.grey}>
              {d}
            </T>
          ))}
        </View>
      )}
      <View style={s.timer} importantForAccessibility="no-hide-descendants" accessibilityElementsHidden>
        <View style={[s.timerFill, { width: `${fraction * 100}%` }]} />
      </View>
      {q.error && (
        <View accessible accessibilityRole="alert">
          <T style={s.bad}>{q.error}</T>
        </View>
      )}
      {q.pairAgain && <Button kind="soft" label="Pair again" onPress={() => app.forget()} />}
      {can ? (
        <View style={s.answers}>
          <Button
            kind="outline"
            label={q.busy === "decline" ? "Declining…" : "Decline"}
            disabled={busy}
            onPress={() => app.answer(q.id, false)}
            style={s.decline}
          />
          <Button
            kind="primary"
            label={q.busy === "approve" ? "Working…" : q.approveLabel}
            disabled={busy}
            onPress={() => app.answer(q.id, true)}
            style={s.approve}
          />
        </View>
      ) : (
        <T v="footnote">This phone can look but not answer. Answer on your computer.</T>
      )}
    </View>
  );
}

export function Questions({ app, state }: { app: App; state: AppState }) {
  const now = useNow(1000);
  const can = state.level === "view_and_approve";
  return (
    <ScrollView style={s.flex} contentContainerStyle={s.list}>
      {state.questions.length === 0 ? (
        <View style={s.empty}>
          <View style={s.calm} importantForAccessibility="no-hide-descendants" accessibilityElementsHidden>
            <View style={s.calmDot} />
          </View>
          <T v="emptyTitle" accessibilityRole="header" style={s.center}>
            Nothing is waiting for you
          </T>
          <T style={[s.grey, s.center]}>When Plutos needs a yes or no, it shows up here.</T>
        </View>
      ) : (
        state.questions.map((q) => <Card key={q.id} app={app} q={q} now={now} can={can} />)
      )}
    </ScrollView>
  );
}

const s = StyleSheet.create({
  flex: { flex: 1 },
  list: { flexGrow: 1, paddingTop: space.s, paddingHorizontal: space.l, paddingBottom: space.l, gap: 14 },
  grey: { color: color.grey },
  bad: { color: color.bad },
  center: { textAlign: "center" },
  empty: { marginVertical: "auto", alignItems: "center", gap: 10, paddingHorizontal: 24 },
  calm: { width: 64, height: 64, marginBottom: space.s, borderRadius: 32, borderWidth: 2, borderColor: color.moon, alignItems: "center", justifyContent: "center" },
  calmDot: { width: 16, height: 16, borderRadius: 8, backgroundColor: color.haze, opacity: 0.8 },
  card: { gap: space.m, padding: 18, borderRadius: radius.card, backgroundColor: color.moon, borderWidth: 1, borderColor: color.line },
  meta: { flexDirection: "row", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between", gap: space.s },
  place: { paddingVertical: 3, paddingHorizontal: 10, borderRadius: 10, backgroundColor: color.hazeFill },
  placeCloud: { backgroundColor: color.cloudFill },
  placeText: { color: color.haze, fontFamily: font.medium },
  placeCloudText: { color: color.cloudText },
  left: { marginLeft: "auto" },
  details: { gap: space.xs, paddingVertical: 10, paddingHorizontal: 14, borderRadius: radius.small, backgroundColor: color.boot },
  timer: { height: 3, borderRadius: 2, backgroundColor: "rgba(244, 230, 210, 0.1)", overflow: "hidden" },
  timerFill: { height: "100%", backgroundColor: color.haze },
  answers: { flexDirection: "row", gap: 10 },
  decline: { flex: 1, paddingHorizontal: space.m },
  approve: { flex: 1.5, paddingHorizontal: space.m },
});
