import React from "react";
import { Linking, Platform } from "react-native";
import { act, fireEvent, render, screen } from "@testing-library/react-native";
import { Scanner } from "../../src/ui/Scanner";
import { fake } from "../../tests/ui/fixtures";

// The camera is native; stand in for the pieces the scanner uses. iOS scans
// with the camera's object output, Android with the barcode scanner output.
type Code = { value?: string };
type Barcode = { rawValue?: string };
const mockCam = {
  permission: { hasPermission: true, canRequestPermission: false, requestPermission: jest.fn(async () => true) },
  device: { id: "back" } as object | undefined,
  onScanned: undefined as undefined | ((o: Code[]) => void),
  onBarcodes: undefined as undefined | ((b: Barcode[]) => void),
  objectOutput: jest.fn(),
  barcodeOutput: jest.fn(),
  cameraFails: false,
};
jest.mock("react-native-vision-camera", () => {
  const { View } = require("react-native");
  return {
    Camera: (p: object) => {
      if (mockCam.cameraFails) throw new Error("camera view failed");
      return <View testID="camera" {...p} />;
    },
    useCameraDevice: () => mockCam.device,
    useCameraPermission: () => mockCam.permission,
    VisionCamera: { createObjectOutput: (o: object) => mockCam.objectOutput(o) },
    isScannedCode: (o: object) => "value" in o,
  };
});
jest.mock("react-native-vision-camera-barcode-scanner", () => ({
  createBarcodeScannerOutput: (o: object) => mockCam.barcodeOutput(o),
}));

const notOnAndroid = () => {
  throw new Error("CameraObjectOutput is not available on Android!");
};

function onPlatform(os: "ios" | "android") {
  jest.replaceProperty(Platform, "OS", os);
}

function inRelease() {
  const g = globalThis as { __DEV__?: boolean };
  const dev = g.__DEV__;
  g.__DEV__ = false;
  return () => {
    g.__DEV__ = dev;
  };
}

beforeEach(() => {
  mockCam.permission = { hasPermission: true, canRequestPermission: false, requestPermission: jest.fn(async () => true) };
  mockCam.device = { id: "back" };
  mockCam.cameraFails = false;
  mockCam.onScanned = undefined;
  mockCam.onBarcodes = undefined;
  mockCam.objectOutput = jest.fn(() => ({
    setOnObjectsScannedCallback: (cb: (o: Code[]) => void) => {
      mockCam.onScanned = cb;
    },
  }));
  mockCam.barcodeOutput = jest.fn((o: { onBarcodeScanned: (b: Barcode[]) => void }) => {
    mockCam.onBarcodes = o.onBarcodeScanned;
    return {};
  });
});

afterEach(() => {
  jest.restoreAllMocks();
});

test("with the camera denied it says so and opens Settings", async () => {
  mockCam.permission = { hasPermission: false, canRequestPermission: false, requestPermission: jest.fn(async () => false) };
  const open = jest.spyOn(Linking, "openSettings").mockResolvedValue();
  const f = fake();
  await render(<Scanner app={f.app} onClose={() => {}} />);
  expect(screen.getByText("Plutos needs the camera to scan the code. Allow it in Settings.")).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: "Open Settings" }));
  expect(open).toHaveBeenCalledTimes(1);
});

test("asks for the camera when it has not been asked yet", async () => {
  mockCam.permission = { hasPermission: false, canRequestPermission: true, requestPermission: jest.fn(async () => true) };
  const f = fake();
  await render(<Scanner app={f.app} onClose={() => {}} />);
  expect(mockCam.permission.requestPermission).toHaveBeenCalledTimes(1);
});

test("a scanned link is used once, even if two codes arrive", async () => {
  const f = fake();
  const onClose = jest.fn();
  await render(<Scanner app={f.app} onClose={onClose} />);
  const link = "https://x/pair#abc";
  await act(async () => {
    mockCam.onScanned?.([{ value: link }, { value: link }]);
    mockCam.onScanned?.([{ value: link }]);
  });
  expect(f.calls.useScannedLink).toHaveBeenCalledTimes(1);
  expect(f.calls.useScannedLink).toHaveBeenCalledWith(link);
  expect(onClose).toHaveBeenCalledTimes(1);
});

test("the paste field is there in debug builds and uses the link", async () => {
  const f = fake();
  await render(<Scanner app={f.app} onClose={() => {}} />);
  await fireEvent.changeText(screen.getByLabelText("Paste a link"), "https://x/pair#abc");
  await fireEvent.press(screen.getByRole("button", { name: "Use this link" }));
  expect(f.calls.useScannedLink).toHaveBeenCalledWith("https://x/pair#abc");
});

test("Cancel closes it", async () => {
  const f = fake();
  const onClose = jest.fn();
  await render(<Scanner app={f.app} onClose={onClose} />);
  await fireEvent.press(screen.getByRole("button", { name: "Cancel" }));
  expect(onClose).toHaveBeenCalledTimes(1);
});

test("there is no paste field in a release build while the camera can scan", async () => {
  const restore = inRelease();
  try {
    const f = fake();
    await render(<Scanner app={f.app} onClose={() => {}} />);
    expect(screen.getByTestId("camera")).toBeOnTheScreen();
    expect(screen.queryByLabelText("Paste a link")).toBeNull();
  } finally {
    restore();
  }
});

test("on iOS it scans with the camera's object output", async () => {
  onPlatform("ios");
  const f = fake();
  await render(<Scanner app={f.app} onClose={() => {}} />);
  expect(mockCam.objectOutput).toHaveBeenCalledWith({ enabledObjectTypes: ["qr"] });
  expect(mockCam.barcodeOutput).not.toHaveBeenCalled();
});

test("on Android it scans with the barcode scanner and uses the first code once", async () => {
  onPlatform("android");
  mockCam.objectOutput = jest.fn(notOnAndroid);
  const f = fake();
  const onClose = jest.fn();
  await render(<Scanner app={f.app} onClose={onClose} />);
  expect(mockCam.objectOutput).not.toHaveBeenCalled();
  expect(mockCam.barcodeOutput).toHaveBeenCalledWith(expect.objectContaining({ barcodeFormats: ["qr-code"] }));
  expect(screen.getByTestId("camera")).toBeOnTheScreen();
  expect(screen.getByText("Point the camera at the code on your computer.")).toBeOnTheScreen();
  const link = "https://x/pair#abc";
  await act(async () => {
    mockCam.onBarcodes?.([{}, { rawValue: link }, { rawValue: "https://x/pair#other" }]);
    mockCam.onBarcodes?.([{ rawValue: link }]);
  });
  expect(f.calls.useScannedLink).toHaveBeenCalledTimes(1);
  expect(f.calls.useScannedLink).toHaveBeenCalledWith(link);
  expect(onClose).toHaveBeenCalledTimes(1);
});

test.each(["ios", "android"] as const)(
  "on %s, if the scan output can't be made, the screen says so and pasting works, even in a release build",
  async (os) => {
    onPlatform(os);
    mockCam.objectOutput = jest.fn(notOnAndroid);
    mockCam.barcodeOutput = jest.fn(() => {
      throw new Error("no scanner");
    });
    const restore = inRelease();
    try {
      const f = fake();
      await render(<Scanner app={f.app} onClose={() => {}} />);
      expect(screen.getByText("This phone can't scan codes here. Paste the link instead.")).toBeOnTheScreen();
      expect(screen.queryByTestId("camera")).toBeNull();
      expect(screen.queryByText("Point the camera at the code on your computer.")).toBeNull();
      await fireEvent.changeText(screen.getByLabelText("Paste a link"), "https://x/pair#abc");
      await fireEvent.press(screen.getByRole("button", { name: "Use this link" }));
      expect(f.calls.useScannedLink).toHaveBeenCalledWith("https://x/pair#abc");
    } finally {
      restore();
    }
  },
);

test("if the camera view itself fails, the paste field takes over", async () => {
  jest.spyOn(console, "error").mockImplementation(() => {});
  mockCam.cameraFails = true;
  const restore = inRelease();
  try {
    const f = fake();
    await render(<Scanner app={f.app} onClose={() => {}} />);
    expect(screen.getByText("This phone can't scan codes here. Paste the link instead.")).toBeOnTheScreen();
    expect(screen.getByLabelText("Paste a link")).toBeOnTheScreen();
  } finally {
    restore();
  }
});

test("with no camera the paste field is there in a release build", async () => {
  mockCam.device = undefined;
  const restore = inRelease();
  try {
    const f = fake();
    await render(<Scanner app={f.app} onClose={() => {}} />);
    expect(screen.getByText("No camera found on this phone.")).toBeOnTheScreen();
    expect(screen.getByLabelText("Paste a link")).toBeOnTheScreen();
  } finally {
    restore();
  }
});

test("on Android a typed link stays while the camera runs and re-renders", async () => {
  onPlatform("android");
  const f = fake();
  const onClose = jest.fn();
  const view = await render(<Scanner app={f.app} onClose={onClose} />);
  await fireEvent.changeText(screen.getByLabelText("Paste a link"), "https://x/pair#abc");
  await act(async () => {
    mockCam.onBarcodes?.([]);
    mockCam.onBarcodes?.([{}]);
  });
  await view.rerender(<Scanner app={f.app} onClose={() => onClose()} />);
  expect(screen.getByLabelText("Paste a link").props.value).toBe("https://x/pair#abc");
  expect(mockCam.barcodeOutput).toHaveBeenCalledTimes(1);
  await fireEvent.press(screen.getByRole("button", { name: "Use this link" }));
  expect(f.calls.useScannedLink).toHaveBeenCalledWith("https://x/pair#abc");
});
