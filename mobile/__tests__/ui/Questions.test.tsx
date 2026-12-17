import React from "react";
import { fireEvent, render, screen, within } from "@testing-library/react-native";
import { Questions } from "../../src/ui/Questions";
import { fake, states, T0 } from "../../tests/ui/fixtures";

beforeEach(() => {
  jest.useFakeTimers({ now: T0 });
});
afterEach(() => {
  jest.useRealTimers();
});

test("a question shows its summary, details, where it runs and both answers", async () => {
  const f = fake(states["questions-two"]);
  await render(<Questions app={f.app} state={f.state} />);
  const card = screen.getByLabelText("Delete 5 files?");
  expect(within(card).getByRole("header")).toHaveTextContent("Delete 5 files?");
  expect(within(card).getByText("old-installer.iso")).toBeOnTheScreen();
  expect(within(card).getByText("…and 3 more")).toBeOnTheScreen();
  expect(within(card).getByText("On this computer")).toBeOnTheScreen();
  expect(within(card).getByText("8 min left")).toBeOnTheScreen();
  expect(within(screen.getByLabelText("Send the holiday budget to Sam?")).getByText("In the cloud")).toBeOnTheScreen();
  await fireEvent.press(within(card).getByRole("button", { name: "Delete 5 files" }));
  expect(f.calls.answer).toHaveBeenCalledWith("q1", true);
  await fireEvent.press(within(card).getByRole("button", { name: "Decline" }));
  expect(f.calls.answer).toHaveBeenLastCalledWith("q1", false);
});

test("while an answer is on its way both buttons are disabled", async () => {
  const two = states["questions-two"].questions!;
  const f = fake({ ...states["questions-two"], questions: [{ ...two[0]!, busy: "approve" }] });
  await render(<Questions app={f.app} state={f.state} />);
  expect(screen.getByRole("button", { name: "Decline" })).toBeDisabled();
  const approve = screen.getByRole("button", { name: "Working…" });
  expect(approve).toBeDisabled();
  await fireEvent.press(approve);
  expect(f.calls.answer).not.toHaveBeenCalled();
});

test("an answer that didn't go through says why", async () => {
  const two = states["questions-two"].questions!;
  const f = fake({ ...states["questions-two"], questions: [{ ...two[0]!, error: "That question is no longer open." }] });
  await render(<Questions app={f.app} state={f.state} />);
  expect(screen.getByRole("alert")).toHaveTextContent("That question is no longer open.");
});

test("nothing waiting, and a view-only phone cannot answer", async () => {
  const f = fake(states["questions-empty"]);
  const { rerender } = await render(<Questions app={f.app} state={f.state} />);
  expect(screen.getByText("Nothing is waiting for you")).toBeOnTheScreen();
  f.set({ ...states["questions-two"], level: "view_only" });
  await rerender(<Questions app={f.app} state={f.state} />);
  expect(screen.queryByRole("button", { name: "Decline" })).toBeNull();
  expect(screen.getAllByText("This phone can look but not answer. Answer on your computer.")).toHaveLength(2);
});

test("a key that can never sign again offers to pair again, which forgets this computer", async () => {
  const two = states["questions-two"].questions!;
  const f = fake({
    ...states["questions-two"],
    questions: [{ ...two[0]!, error: "Your phone's security settings changed. Pair this phone again.", pairAgain: true }, two[1]!],
  });
  await render(<Questions app={f.app} state={f.state} />);
  expect(screen.getByRole("alert")).toHaveTextContent("Your phone's security settings changed. Pair this phone again.");
  expect(screen.getAllByRole("button", { name: "Pair again" })).toHaveLength(1);
  await fireEvent.press(screen.getByRole("button", { name: "Pair again" }));
  expect(f.calls.forget).toHaveBeenCalled();
});

test("other errors don't offer to pair again", async () => {
  const two = states["questions-two"].questions!;
  const f = fake({ ...states["questions-two"], questions: [{ ...two[0]!, error: "Your phone couldn't confirm it's you. Try again." }] });
  await render(<Questions app={f.app} state={f.state} />);
  expect(screen.queryByRole("button", { name: "Pair again" })).toBeNull();
});
