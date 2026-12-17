import React, { useEffect, useRef, useState } from "react";
import { Animated, Pressable, ScrollView, StyleSheet, TextInput, View } from "react-native";
import type { App, AppState, Task } from "../state/app";
import { IconCheck, IconSend, IconStop } from "./icons";
import { Button, T } from "./parts";
import { color, font, radius, space, type } from "./theme";
import { useBreath } from "./useApp";

const IDEAS = ["Tidy my Downloads folder", "Put my bills in one folder", "Add up my holiday budget"];

function Step({ text, done, now, last }: { text: string; done: boolean; now: boolean; last: boolean }) {
  const breath = useBreath(now);
  return (
    <View
      style={[s.step, last && s.stepLast]}
      accessible
      accessibilityLabel={`${text}${done ? ", done" : now ? ", now" : ""}`}
      accessibilityState={{ checked: done, busy: now }}
    >
      {!last && <View style={s.rail} />}
      <View style={[s.dot, done && s.dotDone, now && s.dotNow]}>
        {done && <IconCheck size={14} color={color.boot} />}
        {now && <Animated.View style={[s.dotGlow, { opacity: breath.interpolate({ inputRange: [0, 1], outputRange: [0.9, 0.2] }) }]} />}
      </View>
      <T style={[s.stepText, done && s.stepTextDone]}>{text}</T>
    </View>
  );
}

function Thinking() {
  const breath = useBreath();
  return (
    <View style={s.thinking} accessible accessibilityLiveRegion="polite" accessibilityLabel="Working on it">
      <Animated.View style={[s.thinkDot, { opacity: breath.interpolate({ inputRange: [0, 1], outputRange: [1, 0.35] }) }]} />
      <T style={s.grey}>Working on it</T>
    </View>
  );
}

function TaskBlock({ app, task, last }: { app: App; task: Task; last: boolean }) {
  const working = task.status === "working";
  const failed = task.status === "failed";
  return (
    <View style={s.task}>
      {task.mode === "computer" ? (
        <T v="footnote">{task.text}</T>
      ) : (
        <View style={s.me}>
          <T style={s.meText}>{task.text}</T>
        </View>
      )}
      <View style={s.reply}>
        {task.steps.length > 0 && (
          <View style={s.steps} accessibilityRole="list">
            {task.steps.map((st, i) => (
              <Step key={st.n} text={st.text} done={st.done} now={working && !st.done && i === task.steps.length - 1} last={i === task.steps.length - 1} />
            ))}
          </View>
        )}
        {working && task.steps.length === 0 && <Thinking />}
        {task.result ? (
          <View style={s.result} accessible accessibilityRole={failed ? "alert" : "text"}>
            <T style={failed && s.bad}>{task.result}</T>
          </View>
        ) : task.status === "done" ? (
          <View style={s.result}>
            <T>Done.</T>
          </View>
        ) : null}
        {working && last && (
          <Button small kind="quiet" label="Stop" icon={IconStop} onPress={() => app.stopTask()} />
        )}
      </View>
    </View>
  );
}

export function Tasks({ app, state }: { app: App; state: AppState }) {
  const [text, setText] = useState("");
  // Phone tasks use the screen unless the person turns it off and just asks.
  const [screen, setScreen] = useState(true);
  const thread = useRef<React.ComponentRef<typeof ScrollView>>(null);
  const can = state.level === "view_and_approve";
  const live = state.conn === "live";
  useEffect(() => {
    if (state.tasks.length) thread.current?.scrollToEnd({ animated: true });
  }, [state.tasks]);
  const ready = !!text.trim() && live;
  const send = () => {
    if (!ready || !can) return;
    app.sendTask(text, screen ? "do" : "ask");
    setText("");
  };
  return (
    <View style={s.tasks}>
      <ScrollView ref={thread} style={s.flex} contentContainerStyle={s.thread} keyboardShouldPersistTaps="handled">
        {state.tasks.length === 0 ? (
          <View style={s.empty}>
            <T v="emptyTitle" accessibilityRole="header">
              What should Plutos do?
            </T>
            <T style={s.grey}>Type a task. You'll see each step as it happens.</T>
            {can && (
              <View style={s.ideas}>
                {IDEAS.map((i) => (
                  <Pressable
                    key={i}
                    style={({ pressed }) => [s.chip, pressed && s.pressed]}
                    accessibilityRole="button"
                    accessibilityLabel={i}
                    onPress={() => setText(i)}
                  >
                    <T v="small">{i}</T>
                  </Pressable>
                ))}
              </View>
            )}
          </View>
        ) : (
          state.tasks.map((t, i) => <TaskBlock key={t.id} app={app} task={t} last={i === state.tasks.length - 1} />)
        )}
      </ScrollView>
      {can ? (
        <View style={s.composer}>
          <TextInput
            style={s.input}
            value={text}
            onChangeText={setText}
            placeholder={live ? "Ask Plutos to do something" : "Waiting for your computer…"}
            placeholderTextColor={color.placeholder}
            selectionColor={color.haze}
            cursorColor={color.haze}
            multiline
            maxLength={4000}
            accessibilityLabel="Task"
            submitBehavior="submit"
            returnKeyType="send"
            onSubmitEditing={send}
          />
          <View style={s.row}>
            <Pressable
              style={s.toggle}
              accessibilityRole="switch"
              accessibilityLabel="Use the screen"
              accessibilityState={{ checked: screen }}
              onPress={() => setScreen(!screen)}
              hitSlop={4}
            >
              <View style={[s.knobTrack, screen && s.knobTrackOn]}>
                <View style={[s.knob, screen && s.knobOn]} />
              </View>
              <T v="small" style={screen ? undefined : s.grey}>
                Use the screen
              </T>
            </Pressable>
            <Pressable
              style={({ pressed }) => [s.send, !ready && s.sendOff, pressed && ready && s.pressed]}
              accessibilityRole="button"
              accessibilityLabel="Send task"
              accessibilityState={{ disabled: !ready }}
              disabled={!ready}
              onPress={send}
            >
              <IconSend color={color.boot} size={22} />
            </Pressable>
          </View>
        </View>
      ) : (
        <View style={s.off}>
          <T v="small" style={s.grey}>
            This phone can look but not send tasks. You can change that in Plutos settings.
          </T>
        </View>
      )}
    </View>
  );
}

const s = StyleSheet.create({
  flex: { flex: 1 },
  tasks: { flex: 1 },
  thread: { flexGrow: 1, paddingTop: space.s, paddingHorizontal: space.l, paddingBottom: space.l, gap: space.xl },
  grey: { color: color.grey },
  bad: { color: color.bad },
  pressed: { transform: [{ scale: 0.96 }], opacity: 0.9 },
  empty: { marginVertical: "auto", gap: 10, paddingHorizontal: 6, alignItems: "flex-start" },
  ideas: { flexDirection: "row", flexWrap: "wrap", gap: space.s, marginTop: space.s },
  chip: {
    minHeight: 40,
    justifyContent: "center",
    paddingHorizontal: 14,
    paddingVertical: 6,
    borderRadius: 20,
    borderWidth: 1,
    borderColor: color.line,
    backgroundColor: color.moon,
  },
  task: { gap: space.m },
  me: { alignSelf: "flex-end", maxWidth: "86%", paddingVertical: 11, paddingHorizontal: space.l, borderRadius: 20, borderBottomRightRadius: 6, backgroundColor: color.rust },
  meText: { color: color.ice },
  reply: { gap: 10, alignItems: "flex-start", maxWidth: "94%" },
  // The steps take the reply's full width, so a long sentence wraps beside its dot.
  steps: { alignSelf: "stretch" },
  step: { flexDirection: "row", gap: space.m, paddingBottom: 14 },
  stepLast: { paddingBottom: 2 },
  rail: { position: "absolute", left: 10, top: 25, bottom: 2, width: 2, borderRadius: 1, backgroundColor: color.moon },
  dot: { width: 22, height: 22, marginTop: 1, borderRadius: 11, borderWidth: 2, borderColor: color.moon, alignItems: "center", justifyContent: "center" },
  dotDone: { backgroundColor: color.haze, borderColor: color.haze },
  dotNow: { borderColor: color.haze },
  dotGlow: { width: 8, height: 8, borderRadius: 4, backgroundColor: color.haze },
  stepText: { flex: 1 },
  stepTextDone: { color: color.grey },
  thinking: { flexDirection: "row", alignItems: "center", gap: 10 },
  thinkDot: { width: 10, height: 10, borderRadius: 5, backgroundColor: color.haze },
  result: { paddingVertical: space.m, paddingHorizontal: 14, borderRadius: radius.button, borderBottomLeftRadius: 6, backgroundColor: color.moon },
  composer: {
    gap: space.s,
    marginHorizontal: space.m,
    marginBottom: 10,
    paddingTop: space.m,
    paddingBottom: 10,
    paddingLeft: space.l,
    paddingRight: space.m,
    borderRadius: radius.composer,
    backgroundColor: color.moon,
    borderWidth: 1,
    borderColor: color.line,
  },
  input: { ...type.body, fontFamily: font.regular, color: color.ice, minHeight: 26, maxHeight: 140, padding: 0, textAlignVertical: "top" },
  row: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  toggle: { flexDirection: "row", alignItems: "center", gap: space.s, minHeight: 44, flexShrink: 1 },
  knobTrack: { width: 36, height: 22, borderRadius: 11, backgroundColor: color.boot, borderWidth: 1, borderColor: "rgba(244, 230, 210, 0.25)", justifyContent: "center" },
  knobTrackOn: { backgroundColor: "rgba(140, 203, 234, 0.25)", borderColor: "transparent" },
  knob: { width: 16, height: 16, borderRadius: 8, marginLeft: 2, backgroundColor: color.grey },
  knobOn: { marginLeft: 16, backgroundColor: color.haze },
  send: { width: 44, height: 44, borderRadius: 22, backgroundColor: color.rustLight, alignItems: "center", justifyContent: "center" },
  sendOff: { opacity: 0.35 },
  off: { marginHorizontal: space.l, marginBottom: 14, paddingVertical: space.m, paddingHorizontal: 14, borderRadius: radius.field, backgroundColor: color.moon },
});
