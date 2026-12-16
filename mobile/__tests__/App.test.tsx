// The whole app, from launch: nothing is stored, so it opens on the welcome screen.
jest.mock("react-native-keychain", () => ({
  ACCESSIBLE: { WHEN_UNLOCKED_THIS_DEVICE_ONLY: "AccessibleWhenUnlockedThisDeviceOnly" },
  STORAGE_TYPE: { AES_GCM_NO_AUTH: "KeystoreAESGCM_NoAuth" },
  getGenericPassword: jest.fn(async () => false),
  setGenericPassword: jest.fn(async () => false),
  resetGenericPassword: jest.fn(async () => true),
}));
jest.mock("react-native-device-info", () => ({ getDeviceName: async () => "Test phone" }));

import React from "react";
import { render, screen } from "@testing-library/react-native";
import App from "../src/App";

test("shows the app name", async () => {
  await render(<App />);
  expect(await screen.findByText("Scan the code on your computer")).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: "Try the demo" })).toBeOnTheScreen();
});
