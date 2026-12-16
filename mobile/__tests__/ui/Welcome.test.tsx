import React from "react";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { Welcome } from "../../src/ui/Welcome";
import { fake, states } from "../../tests/ui/fixtures";

test("shows both ways in, and Try the demo starts the demo", async () => {
  const f = fake(states.welcome);
  const onScan = jest.fn();
  await render(<Welcome app={f.app} state={f.state} onScan={onScan} />);
  expect(screen.getByText("Control your computer from here")).toBeOnTheScreen();
  const scan = screen.getByRole("button", { name: "Scan the code on your computer" });
  const demo = screen.getByRole("button", { name: "Try the demo" });
  await fireEvent.press(demo);
  expect(f.calls.startDemo).toHaveBeenCalledTimes(1);
  await fireEvent.press(scan);
  expect(onScan).toHaveBeenCalledTimes(1);
});

test("says what was wrong with a scanned code", async () => {
  const f = fake(states["welcome-bad-link"]);
  await render(<Welcome app={f.app} state={f.state} />);
  expect(screen.getByRole("alert")).toHaveTextContent("That link isn't a Plutos pairing link. Scan the QR again, or make a new one.");
});

test("a code from a newer Plutos asks for an update", async () => {
  const f = fake({ boot: { name: "welcome", problem: "newer" } });
  await render(<Welcome app={f.app} state={f.state} />);
  expect(screen.getByText(/That link is from a newer version of Plutos/)).toBeOnTheScreen();
});
