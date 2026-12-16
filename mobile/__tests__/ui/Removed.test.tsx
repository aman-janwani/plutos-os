import React from "react";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { Removed } from "../../src/ui/Removed";
import { fake, states } from "../../tests/ui/fixtures";

test("says the phone was removed, and Pair again forgets this computer", async () => {
  const f = fake(states.removed);
  await render(<Removed app={f.app} state={f.state} />);
  expect(screen.getByRole("header")).toHaveTextContent("This phone was removed from your computer");
  expect(screen.getByText(/Dell XPS no longer lets this phone control it/)).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: "Pair again" }));
  expect(f.calls.forget).toHaveBeenCalledTimes(1);
});
