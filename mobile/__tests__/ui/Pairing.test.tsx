import React from "react";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { Invite, PairFailed, Pairing } from "../../src/ui/Pairing";
import { fake, states } from "../../tests/ui/fixtures";

test("at the code stage it shows the four digits and the computer's name", async () => {
  const f = fake(states["pairing-code"]);
  await render(<Pairing app={f.app} state={f.state} />);
  expect(screen.getByText("Does Dell XPS show this code?")).toBeOnTheScreen();
  const code = screen.getByRole("image", { name: "Code 4 8 2 1" });
  expect(code).toHaveTextContent("4821");
  expect(screen.getByText(/If it matches, choose Allow on the computer/)).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: "Cancel" }));
  expect(f.calls.cancelPairing).toHaveBeenCalled();
});

test("while connecting it says so and can be cancelled", async () => {
  const f = fake(states["pairing-connecting"]);
  await render(<Pairing app={f.app} state={f.state} />);
  expect(screen.getByText("Reaching your computer")).toBeOnTheScreen();
  expect(screen.getByText("Setting up a private channel…")).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: "Cancel" }));
  expect(f.calls.cancelPairing).toHaveBeenCalled();
});

test("the invite names the phone and pairs it", async () => {
  const f = fake(states["invite-replaces"]);
  await render(<Invite app={f.app} state={f.state} />);
  expect(screen.getByText("Pair with this computer?")).toBeOnTheScreen();
  expect(screen.getByText("This phone is paired with Dell XPS. Pairing again replaces it.")).toBeOnTheScreen();
  await fireEvent.changeText(screen.getByLabelText("Name this phone"), "Aman's phone");
  expect(f.calls.setPhoneName).toHaveBeenCalledWith("Aman's phone");
  await fireEvent.press(screen.getByRole("button", { name: "Pair this phone" }));
  expect(f.calls.startPairing).toHaveBeenCalled();
  await fireEvent.press(screen.getByRole("button", { name: "Not now" }));
  expect(f.calls.dismissPairFailure).toHaveBeenCalled();
});

test("the invite can't pair a phone with no name", async () => {
  const f = fake({ ...states.invite, phoneName: "  " });
  await render(<Invite app={f.app} state={f.state} />);
  expect(screen.getByRole("button", { name: "Pair this phone" })).toBeDisabled();
});

test("a failure says why, and offers Try again only when it can help", async () => {
  const f = fake(states["pair-failed"]);
  const { rerender } = await render(<PairFailed app={f.app} state={f.state} />);
  expect(screen.getByText("Pairing didn't work")).toBeOnTheScreen();
  expect(screen.getByRole("alert")).toHaveTextContent(/The computer didn't answer/);
  expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
  await fireEvent.press(screen.getByRole("button", { name: "Back" }));
  expect(f.calls.dismissPairFailure).toHaveBeenCalled();
  f.set({ boot: { name: "pair-failed", reason: "Couldn't reach the relay.", again: true } });
  await rerender(<PairFailed app={f.app} state={f.state} />);
  await fireEvent.press(screen.getByRole("button", { name: "Try again" }));
  expect(f.calls.retryPairing).toHaveBeenCalled();
});
