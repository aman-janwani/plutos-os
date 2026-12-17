import React from "react";
import { Text } from "react-native";
import { fireEvent, render, screen } from "@testing-library/react-native";
import { Crash } from "../../src/ui/Crash";

it("shows a way on when a screen can't be drawn, and draws it again", async () => {
  const quiet = jest.spyOn(console, "error").mockImplementation(() => {});
  let broken = true;
  const Screen = () => {
    if (broken) throw new Error("can't draw");
    return <Text>All well</Text>;
  };
  await render(
    <Crash>
      <Screen />
    </Crash>,
  );
  expect(screen.getByText("Something went wrong")).toBeOnTheScreen();
  broken = false;
  await fireEvent.press(screen.getByRole("button", { name: "Show it again" }));
  expect(screen.getByText("All well")).toBeOnTheScreen();
  quiet.mockRestore();
});
