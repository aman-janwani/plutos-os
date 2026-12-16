import React from "react";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { Tasks } from "../../src/ui/Tasks";
import { fake, states } from "../../tests/ui/fixtures";

test("typing a task and Send sends it as a screen task", async () => {
  const f = fake(states["tasks-empty"]);
  await render(<Tasks app={f.app} state={f.state} />);
  expect(screen.getByText("What should Plutos do?")).toBeOnTheScreen();
  await fireEvent.changeText(screen.getByLabelText("Task"), "Make my timetable");
  await fireEvent.press(screen.getByRole("button", { name: "Send task" }));
  expect(f.calls.sendTask).toHaveBeenCalledWith("Make my timetable", "do");
  expect(screen.getByLabelText("Task")).toHaveDisplayValue("");
});

test("with Use the screen off, the task is asked in words", async () => {
  const f = fake(states["tasks-empty"]);
  await render(<Tasks app={f.app} state={f.state} />);
  const toggle = screen.getByRole("switch", { name: "Use the screen" });
  expect(toggle).toBeChecked();
  await fireEvent.press(toggle);
  expect(toggle).not.toBeChecked();
  await fireEvent.press(screen.getByRole("button", { name: "Make my timetable" }));
  expect(screen.getByLabelText("Task")).toHaveDisplayValue("Make my timetable");
  await fireEvent.press(screen.getByRole("button", { name: "Send task" }));
  expect(f.calls.sendTask).toHaveBeenCalledWith("Make my timetable", "ask");
});

test("steps show as sentences, and the done ones say so to a screen reader", async () => {
  const f = fake(states["tasks-working"]);
  await render(<Tasks app={f.app} state={f.state} />);
  expect(screen.getByText("Make my timetable for next week")).toBeOnTheScreen();
  const first = screen.getByLabelText("Opening your calendar, done");
  expect(first.props.accessibilityState).toEqual(expect.objectContaining({ checked: true }));
  expect(screen.getByLabelText("Reading this week's lessons, done").props.accessibilityState).toEqual(expect.objectContaining({ checked: true }));
  const now = screen.getByLabelText("Laying out the timetable, now");
  expect(now.props.accessibilityState).toEqual(expect.objectContaining({ checked: false, busy: true }));
});

test("Stop stops the working task", async () => {
  const f = fake(states["tasks-working"]);
  await render(<Tasks app={f.app} state={f.state} />);
  await fireEvent.press(screen.getByRole("button", { name: "Stop" }));
  expect(f.calls.stopTask).toHaveBeenCalledTimes(1);
});

test("finished tasks show their result, and no Stop", async () => {
  const f = fake(states["tasks-finished"]);
  await render(<Tasks app={f.app} state={f.state} />);
  expect(screen.getByText("Your timetable is saved in Documents as timetable.pdf.")).toBeOnTheScreen();
  expect(screen.getByText("I can't reach the Downloads folder right now.")).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
});

test("cannot send while not connected, and a view-only phone has no composer", async () => {
  const f = fake({ conn: "offline" });
  const { rerender } = await render(<Tasks app={f.app} state={f.state} />);
  await fireEvent.changeText(screen.getByLabelText("Task"), "hello");
  expect(screen.getByRole("button", { name: "Send task" })).toBeDisabled();
  f.set({ conn: "live", level: "view_only" });
  await rerender(<Tasks app={f.app} state={f.state} />);
  expect(screen.queryByLabelText("Task")).toBeNull();
  expect(screen.getByText(/This phone can look but not send tasks/)).toBeOnTheScreen();
});
