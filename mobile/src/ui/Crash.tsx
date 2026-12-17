import React, { Component, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { Mark } from "./icons";
import { Button, Page, T } from "./parts";
import { color } from "./theme";

/**
 * Stands between a screen that can't be drawn and the whole app closing. It
 * says so and offers to draw it again. Nothing is recorded or sent anywhere.
 */
export class Crash extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  render() {
    if (!this.state.failed) return this.props.children;
    return (
      <View style={s.fill}>
        <Page label="Something went wrong">
          <Mark size={56} dim />
          <T v="bootTitle" accessibilityRole="header">
            Something went wrong
          </T>
          <T style={s.lede}>This screen couldn't be shown. Nothing on your computer was changed by this.</T>
          <Button kind="primary" label="Show it again" onPress={() => this.setState({ failed: false })} style={s.stretch} />
        </Page>
      </View>
    );
  }
}

const s = StyleSheet.create({
  fill: { flex: 1, backgroundColor: color.boot },
  lede: { color: color.grey, maxWidth: 360 },
  stretch: { alignSelf: "stretch" },
});
