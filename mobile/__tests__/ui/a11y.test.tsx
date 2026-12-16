import React from "react";
import { render, screen } from "@testing-library/react-native";
import { Root } from "../../src/ui/Root";
import { fake, states, T0 } from "../../tests/ui/fixtures";

const CONTROLS = ["button", "tab", "switch", "link", "checkbox", "imagebutton"];

beforeEach(() => {
  jest.useFakeTimers({ now: T0 });
});
afterEach(() => {
  jest.useRealTimers();
});

describe("every control has a label a screen reader can say", () => {
  for (const name of Object.keys(states)) {
    test(name, async () => {
      const f = fake({ ...states[name] });
      await render(<Root app={f.app} />);
      const controls = screen.container.queryAll((n) => typeof n.type === "string" && CONTROLS.includes(n.props.accessibilityRole ?? n.props.role));
      const inputs = screen.container.queryAll((n) => n.type === "RCTSinglelineTextInputView" || n.type === "RCTMultilineTextInputView" || n.type === "TextInput");
      for (const c of [...controls, ...inputs]) {
        expect(typeof c.props.accessibilityLabel).toBe("string");
        expect(c.props.accessibilityLabel.trim()).not.toBe("");
      }
      expect(controls.length).toBeGreaterThan(0);
      // The text fields are checked too: the name field when pairing, the task field on Tasks.
      if (name === "invite" || name === "tasks-empty") expect(inputs.length).toBe(1);
    });
  }
});
