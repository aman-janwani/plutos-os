import React from "react";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { ScreenTab } from "../../src/ui/ScreenTab";
import { fake, states, T0 } from "../../tests/ui/fixtures";

beforeEach(() => {
  jest.useFakeTimers({ now: T0 });
});
afterEach(() => {
  jest.useRealTimers();
});

test("shows the picture with a label, and Refresh asks for a new one", async () => {
  const f = fake(states["screen-ready"]);
  await render(<ScreenTab app={f.app} state={f.state} />);
  const pic = screen.getByRole("image", { name: "The computer's screen. Private parts are covered." });
  expect(pic.props.source).toEqual({ uri: "data:image/jpeg;base64,AAAA" });
  expect(screen.getByText("Taken 12 seconds ago. Private parts are covered.")).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: "Refresh" }));
  expect(f.calls.refreshScreen).toHaveBeenCalledWith();
});

test("with no picture yet it offers to take one", async () => {
  const f = fake(states["screen-empty"]);
  await render(<ScreenTab app={f.app} state={f.state} />);
  expect(screen.getByText("No picture yet.")).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: "Take a picture" }));
  expect(f.calls.refreshScreen).toHaveBeenCalled();
});

test("says why there is no picture, and can't refresh while away or busy", async () => {
  const f = fake(states["screen-error"]);
  const { rerender } = await render(<ScreenTab app={f.app} state={f.state} />);
  expect(screen.getByText("Screen access is off on your computer. Turn it on in Plutos settings.")).toBeOnTheScreen();
  f.set({ shot: { status: "loading" } });
  await rerender(<ScreenTab app={f.app} state={f.state} />);
  expect(screen.getByRole("button", { name: "Taking a picture…" })).toBeDisabled();
  f.set({ shot: { status: "none" }, conn: "offline" });
  await rerender(<ScreenTab app={f.app} state={f.state} />);
  expect(screen.getByRole("button", { name: "Take a picture" })).toBeDisabled();
});
