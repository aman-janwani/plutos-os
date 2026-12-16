// The pieces every screen is built from: text in the brand's faces, the
// buttons, a notice, and the page the first screens sit on.
import React from "react";
import {
  KeyboardAvoidingView,
  Pressable,
  ScrollView,
  StyleSheet,
  Text,
  View,
  type AccessibilityRole,
  type PressableProps,
  type StyleProp,
  type TextProps,
  type TextStyle,
  type ViewStyle,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { IconWarn } from "./icons";
import { color, font, radius, space, type } from "./theme";

// ------------------------------------------------------------------ text

type Variant = "body" | "small" | "footnote" | "caption" | "bootTitle" | "emptyTitle" | "cardTitle" | "label";

const variants: Record<Variant, TextStyle> = {
  body: { ...type.body, fontFamily: font.regular, color: color.ice },
  small: { ...type.small, fontFamily: font.regular, color: color.ice },
  footnote: { ...type.footnote, fontFamily: font.regular, color: color.grey },
  caption: { ...type.caption, fontFamily: font.medium, color: color.grey },
  bootTitle: { ...type.bootTitle, fontFamily: font.heading, color: color.ice },
  emptyTitle: { ...type.title, fontFamily: font.headingMedium, color: color.ice },
  cardTitle: { ...type.title, fontFamily: font.semibold, color: color.ice },
  label: { ...type.small, fontFamily: font.medium, color: color.grey },
};

export function T({ v = "body", style, ...rest }: TextProps & { v?: Variant }) {
  return <Text {...rest} style={[variants[v], style]} />;
}

// --------------------------------------------------------------- buttons

type Kind = "primary" | "outline" | "quiet" | "danger" | "soft";

export interface ButtonProps extends Omit<PressableProps, "children" | "style"> {
  label: string;
  /** What a screen reader says, when it should differ from the words shown. */
  a11y?: string;
  kind?: Kind;
  small?: boolean;
  icon?: React.ComponentType<{ color: string; size: number }>;
  style?: StyleProp<ViewStyle>;
}

const ink: Record<Kind, string> = {
  primary: color.boot,
  outline: color.ice,
  quiet: color.grey,
  danger: color.bad,
  soft: color.ice,
};

export function Button({ label, a11y, kind = "quiet", small, icon: Icon, style, disabled, ...rest }: ButtonProps) {
  const c = ink[kind];
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={a11y ?? label}
      accessibilityState={{ disabled: !!disabled }}
      disabled={disabled}
      hitSlop={small ? 4 : 0}
      style={({ pressed }) => [
        b.base,
        small && b.small,
        b[kind],
        small && kind === "quiet" && b.smallQuiet,
        disabled && b.disabled,
        pressed && !disabled && b.pressed,
        style,
      ]}
      {...rest}
    >
      {Icon && <Icon color={c} size={small ? 18 : 20} />}
      <Text style={[b.text, small && b.textSmall, { color: c }]}>{label}</Text>
    </Pressable>
  );
}

const b = StyleSheet.create({
  base: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    gap: space.s,
    minHeight: 52,
    paddingHorizontal: space.xl,
    paddingVertical: space.s,
    borderRadius: radius.button,
    borderWidth: 1,
    borderColor: "transparent",
  },
  small: { minHeight: 40, paddingHorizontal: 14, borderRadius: radius.small, backgroundColor: "rgba(244, 230, 210, 0.08)" },
  primary: { backgroundColor: color.rustLight },
  outline: { borderColor: color.lineStrong },
  quiet: {},
  smallQuiet: { backgroundColor: "transparent" },
  danger: { backgroundColor: color.badFill, borderColor: color.badLine },
  soft: { backgroundColor: "rgba(244, 230, 210, 0.08)" },
  disabled: { opacity: 0.45 },
  pressed: { transform: [{ scale: 0.97 }], opacity: 0.9 },
  text: { ...type.body, fontFamily: font.semibold, letterSpacing: -0.08, textAlign: "center", flexShrink: 1 },
  textSmall: { ...type.small, fontFamily: font.semibold },
});

// ---------------------------------------------------------------- notice

export function Notice({ children, bad, role }: { children: React.ReactNode; bad?: boolean; role?: AccessibilityRole }) {
  return (
    <View style={[n.box, bad && n.bad]} accessible accessibilityRole={role ?? (bad ? "alert" : "text")}>
      {bad && <IconWarn size={20} color={color.bad} />}
      <T v="small" style={[n.text, bad && { color: color.bad }]}>
        {children}
      </T>
    </View>
  );
}

const n = StyleSheet.create({
  box: { flexDirection: "row", gap: 10, alignItems: "flex-start", paddingVertical: space.m, paddingHorizontal: 14, borderRadius: radius.field, backgroundColor: color.moon, alignSelf: "stretch" },
  bad: { backgroundColor: color.badFill },
  text: { flex: 1 },
});

// ------------------------------------------------------------------ page

/** The first screens: one column, centred, scrolling when the text is large. */
export function Page({ label, children }: { label: string; children: React.ReactNode }) {
  const inset = useSafeAreaInsets();
  // The keyboard pushes the page up on both platforms (Android draws edge to
  // edge, so its window doesn't resize for the keyboard).
  return (
    <KeyboardAvoidingView style={p.page} behavior="padding">
      <ScrollView
        style={p.page}
        contentContainerStyle={[p.content, { paddingTop: inset.top + 32, paddingBottom: inset.bottom + 32 }]}
        accessibilityLabel={label}
        keyboardShouldPersistTaps="handled"
      >
        <View style={p.column}>{children}</View>
      </ScrollView>
    </KeyboardAvoidingView>
  );
}

const p = StyleSheet.create({
  page: { flex: 1, backgroundColor: color.boot },
  content: { flexGrow: 1, justifyContent: "center", paddingHorizontal: space.xxl },
  column: { width: "100%", maxWidth: 480, alignSelf: "center", alignItems: "flex-start", gap: 18 },
});
