import React from "react";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { Main } from "../../src/ui/Main";
import { fake, states } from "../../tests/ui/fixtures";

test("three tabs, the current one selected, and Questions counts what is waiting", async () => {
  const f = fake({ ...states["questions-two"], tab: "tasks" });
  await render(<Main app={f.app} state={f.state} />);
  expect(screen.getAllByRole("tab")).toHaveLength(3);
  expect(screen.getByRole("tab", { name: "Tasks" })).toBeSelected();
  const q = screen.getByRole("tab", { name: "Questions, 2 waiting" });
  expect(q).not.toBeSelected();
  expect(q).toHaveTextContent(/2/);
  await fireEvent.press(q);
  expect(f.calls.setTab).toHaveBeenCalledWith("questions");
  await fireEvent.press(screen.getByRole("tab", { name: "Screen" }));
  expect(f.calls.setTab).toHaveBeenCalledWith("screen");
});

test("the header names the computer and how the link is", async () => {
  const f = fake();
  await render(<Main app={f.app} state={f.state} />);
  expect(screen.getByText("Dell XPS")).toBeOnTheScreen();
  expect(screen.getByText("Connected")).toBeOnTheScreen();
});

test("the settings menu can forget this computer", async () => {
  const f = fake();
  await render(<Main app={f.app} state={f.state} />);
  await fireEvent.press(screen.getByRole("button", { name: "This phone's settings" }));
  expect(screen.getByText(/This phone can send tasks and answer questions/)).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: "Forget this computer" }));
  expect(f.calls.forget).toHaveBeenCalled();
});

test("connection banners", async () => {
  const f = fake(states["banner-offline"]);
  const { rerender } = await render(<Main app={f.app} state={f.state} />);
  expect(screen.getByText("No connection. This phone will reconnect when the network is back.")).toBeOnTheScreen();
  f.set({ online: true, conn: "offline" });
  await rerender(<Main app={f.app} state={f.state} />);
  expect(screen.getByText("Lost the connection to Dell XPS. Reconnecting…")).toBeOnTheScreen();
  f.set({ conn: "unreachable" });
  await rerender(<Main app={f.app} state={f.state} />);
  expect(screen.getByText(/Can't reach Dell XPS/)).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: "Try again" }));
  expect(f.calls.wake).toHaveBeenCalled();
  await fireEvent.press(screen.getByRole("button", { name: "Forget it…" }));
  await fireEvent.press(screen.getByRole("button", { name: "Forget this computer" }));
  expect(f.calls.forget).toHaveBeenCalled();
});
