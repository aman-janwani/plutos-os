import React from "react";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { Main } from "../../src/ui/Main";
import { fake, states } from "../../tests/ui/fixtures";

test("Main shows the demo banner in demo mode, and Leave demo leaves it", async () => {
  const f = fake(states.demo);
  await render(<Main app={f.app} state={f.state} />);
  expect(screen.getByText("Demo: not connected to a computer")).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: "Leave demo" }));
  expect(f.calls.leaveDemo).toHaveBeenCalledTimes(1);
  // The demo has nothing stored to forget, so the settings menu is not offered.
  expect(screen.queryByRole("button", { name: "This phone's settings" })).toBeNull();
});

test("no demo banner when connected to a real computer", async () => {
  const f = fake(states["tasks-empty"]);
  await render(<Main app={f.app} state={f.state} />);
  expect(screen.queryByText("Demo: not connected to a computer")).toBeNull();
});

test("the demo header says Demo, never Connected", async () => {
  const f = fake(states.demo);
  await render(<Main app={f.app} state={f.state} />);
  expect(screen.getByText("Demo")).toBeOnTheScreen();
  expect(screen.queryByText("Connected")).toBeNull();
});

test("an offline phone still shows the demo as working, with no offline text", async () => {
  const f = fake({ ...states.demo, online: false });
  await render(<Main app={f.app} state={f.state} />);
  expect(screen.queryByText("This phone is offline")).toBeNull();
  expect(screen.queryByText(/No connection/)).toBeNull();
  expect(screen.getByText("Demo: not connected to a computer")).toBeOnTheScreen();
});
