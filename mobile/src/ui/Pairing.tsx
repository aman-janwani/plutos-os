import React from "react";
import { Animated, StyleSheet, TextInput, View } from "react-native";
import type { App, AppState } from "../state/app";
import { Mark } from "./icons";
import { Button, Notice, Page, T } from "./parts";
import { color, font, radius, space, type } from "./theme";
import { useBreath } from "./useApp";

type Props = { app: App; state: AppState };

export function Invite({ app, state }: Props) {
  const replaces = state.boot.name === "invite" ? state.boot.replaces : undefined;
  return (
    <Page label="Pair with this computer">
      <View style={s.mark}>
        <Mark size={56} />
      </View>
      <T v="bootTitle" accessibilityRole="header">
        Pair with this computer?
      </T>
      <T style={s.lede}>Your computer will show a four-digit code. You check it matches, then choose Allow on the computer.</T>
      {replaces && <Notice>This phone is paired with {replaces}. Pairing again replaces it.</Notice>}
      <View style={s.form}>
        <T v="label" nativeID="phone-name-label">
          Name this phone
        </T>
        <TextInput
          style={s.field}
          value={state.phoneName}
          onChangeText={(t) => app.setPhoneName(t)}
          maxLength={40}
          autoCorrect={false}
          autoComplete="off"
          returnKeyType="done"
          accessibilityLabel="Name this phone"
          accessibilityLabelledBy="phone-name-label"
          placeholderTextColor={color.placeholder}
          selectionColor={color.haze}
          cursorColor={color.haze}
        />
        <T v="footnote">Your computer shows this name when the phone asks for something.</T>
        <Button kind="primary" label="Pair this phone" disabled={!state.phoneName.trim()} onPress={() => app.startPairing()} style={s.gapTop} />
        <Button kind="quiet" label="Not now" onPress={() => app.dismissPairFailure()} />
      </View>
    </Page>
  );
}

export function Pairing({ app, state }: Props) {
  const b = state.boot.name === "pairing" ? state.boot : null;
  if (!b || b.stage === "connecting" || !b.code) {
    return (
      <Page label="Pairing">
        <View style={s.mark}>
          <Mark size={56} />
        </View>
        <T v="bootTitle" accessibilityRole="header">
          Reaching your computer
        </T>
        <T style={s.lede} accessibilityLiveRegion="polite">
          Setting up a private channel…
        </T>
        <Button kind="quiet" label="Cancel" onPress={() => app.cancelPairing()} style={s.stretch} />
      </Page>
    );
  }
  return (
    <Page label="Check the code">
      <T v="bootTitle" accessibilityRole="header">
        Does {b.computer || "your computer"} show this code?
      </T>
      <Code code={b.code} />
      <T style={s.lede} accessibilityLiveRegion="polite">
        If it matches, choose Allow on the computer. If it doesn't, choose Deny, and don't pair.
      </T>
      <Button kind="quiet" label="Cancel" onPress={() => app.cancelPairing()} style={s.stretch} />
    </Page>
  );
}

/** The compare code: the one moment this app is about. */
function Code({ code }: { code: string }) {
  const breath = useBreath(true, 3200);
  const digits = code.split("");
  return (
    <View style={s.code} accessible accessibilityRole="image" accessibilityLabel={`Code ${digits.join(" ")}`}>
      <Animated.View
        style={[
          s.ring,
          {
            opacity: breath.interpolate({ inputRange: [0, 1], outputRange: [0.5, 0.12] }),
            transform: [{ scale: breath.interpolate({ inputRange: [0, 1], outputRange: [1, 1.03] }) }],
          },
        ]}
      />
      {digits.map((d, i) => (
        <View key={i} style={s.digit}>
          <T style={s.digitText} maxFontSizeMultiplier={1.2}>
            {d}
          </T>
        </View>
      ))}
    </View>
  );
}

export function PairFailed({ app, state }: Props) {
  const b = state.boot.name === "pair-failed" ? state.boot : { reason: "", again: false };
  return (
    <Page label="Pairing didn't work">
      <T v="bootTitle" accessibilityRole="header">
        Pairing didn't work
      </T>
      <Notice bad>{b.reason}</Notice>
      <View style={s.form}>
        {b.again && <Button kind="primary" label="Try again" onPress={() => app.retryPairing()} />}
        <Button kind="quiet" label="Back" onPress={() => app.dismissPairFailure()} />
      </View>
    </Page>
  );
}

const s = StyleSheet.create({
  mark: { marginBottom: 6 },
  lede: { color: color.grey, maxWidth: 360 },
  form: { alignSelf: "stretch", gap: 10 },
  gapTop: { marginTop: 6 },
  stretch: { alignSelf: "stretch" },
  field: {
    minHeight: 52,
    paddingHorizontal: space.l,
    paddingVertical: space.m,
    borderRadius: radius.field,
    borderWidth: 1,
    borderColor: color.line,
    backgroundColor: color.moon,
    color: color.ice,
    fontFamily: font.regular,
    ...type.body,
    lineHeight: undefined,
  },
  code: { flexDirection: "row", gap: 10, padding: 18, marginVertical: space.s, alignSelf: "center" },
  ring: { ...StyleSheet.absoluteFill, borderRadius: 30, borderWidth: 1.5, borderColor: color.haze },
  digit: {
    minWidth: 62,
    minHeight: 84,
    paddingHorizontal: 4,
    borderRadius: 18,
    backgroundColor: color.moon,
    borderWidth: 1,
    borderColor: color.line,
    alignItems: "center",
    justifyContent: "center",
  },
  digitText: { fontFamily: font.headingBold, fontSize: 46, lineHeight: 54, color: color.ice, fontVariant: ["tabular-nums"] },
});
