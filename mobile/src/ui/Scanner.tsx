// Scans the QR code the computer shows. The first code ends the scan: it goes
// to the app once, then the scanner closes. iOS scans with the camera's own
// object output; Android has none, so it uses the barcode scanner output
// (ML Kit). If neither can run here, the screen says so and the paste field
// takes over: the screen itself never fails.
import React, { Component, useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Linking, Platform, StyleSheet, TextInput, View } from "react-native";
import { Camera, isScannedCode, useCameraDevice, useCameraPermission, VisionCamera, type CameraOutput, type ScannedObject } from "react-native-vision-camera";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { App } from "../state/app";
import { Button, T } from "./parts";
import { color, radius, space } from "./theme";

type ScannerPackage = typeof import("react-native-vision-camera-barcode-scanner");

// The output that reports QR codes on this platform, or null when it can't be
// made here. The barcode scanner package is loaded only on Android: it is not
// linked into the iOS app.
export function makeScanOutput(onCode: (text: string) => void): CameraOutput | null {
  try {
    if (Platform.OS === "android") {
      const { createBarcodeScannerOutput } = require("react-native-vision-camera-barcode-scanner") as ScannerPackage;
      return createBarcodeScannerOutput({
        barcodeFormats: ["qr-code"],
        outputResolution: "preview",
        onBarcodeScanned(codes) {
          for (const c of codes) {
            if (c.rawValue) {
              onCode(c.rawValue);
              return;
            }
          }
        },
        // A frame that fails to scan is skipped; the next one is tried.
        onError() {},
      });
    }
    const output = VisionCamera.createObjectOutput({ enabledObjectTypes: ["qr"] });
    output.setOnObjectsScannedCallback((objects: ScannedObject[]) => {
      for (const o of objects) {
        if (isScannedCode(o) && o.value) {
          onCode(o.value);
          return;
        }
      }
    });
    return output;
  } catch {
    return null;
  }
}

// Anything the camera view throws ends the scan, not the screen.
class Guard extends Component<{ onFail(): void; children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  componentDidCatch() {
    this.props.onFail();
  }
  render() {
    return this.state.failed ? null : this.props.children;
  }
}

export function Scanner({ app, onClose }: { app: App; onClose(): void }) {
  const inset = useSafeAreaInsets();
  const { hasPermission, canRequestPermission, requestPermission } = useCameraPermission();
  const device = useCameraDevice("back");
  const done = useRef(false);
  const [link, setLink] = useState("");

  useEffect(() => {
    if (!hasPermission && canRequestPermission) requestPermission().catch(() => {});
    // Ask once, when the scanner opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const use = useCallback(
    (text: string) => {
      if (done.current) return;
      done.current = true;
      app.useScannedLink(text);
      onClose();
    },
    [app, onClose],
  );

  const latestUse = useRef(use);
  latestUse.current = use;
  // Made once per scanner; a failure here only turns scanning off.
  const output = useMemo(() => makeScanOutput((text) => latestUse.current(text)), []);
  const [failed, setFailed] = useState(false);
  const canScan = hasPermission && !!device && !!output && !failed;

  return (
    <View style={s.fill} accessibilityViewIsModal>
      {hasPermission ? (
        device ? (
          output && !failed ? (
            <Guard onFail={() => setFailed(true)}>
              <Camera style={s.fill} device={device} isActive outputs={[output]} />
            </Guard>
          ) : (
            <View style={s.center}>
              <T style={s.msg}>This phone can't scan codes here. Paste the link instead.</T>
            </View>
          )
        ) : (
          <View style={s.center}>
            <T style={s.msg}>No camera found on this phone.</T>
          </View>
        )
      ) : (
        <View style={s.center}>
          <T style={s.msg}>Plutos needs the camera to scan the code. Allow it in Settings.</T>
          <Button kind="primary" label="Open Settings" onPress={() => Linking.openSettings().catch(() => {})} />
        </View>
      )}
      <View style={[s.bar, { paddingTop: inset.top + space.m, paddingBottom: inset.bottom + space.m }]} pointerEvents="box-none">
        {canScan && <T style={s.hint}>Point the camera at the code on your computer.</T>}
        {/* Debug builds always offer it (emulator flows need it); release
            builds offer it whenever the camera can't scan. */}
        {(__DEV__ || !canScan) && (
          <View style={s.paste}>
            <TextInput
              style={s.input}
              value={link}
              onChangeText={setLink}
              placeholder="Paste a link"
              placeholderTextColor={color.grey}
              accessibilityLabel="Paste a link"
              autoCapitalize="none"
              autoCorrect={false}
            />
            <Button kind="soft" small label="Use this link" onPress={() => link.trim() && use(link)} />
          </View>
        )}
        <Button kind="outline" label="Cancel" onPress={onClose} />
      </View>
    </View>
  );
}

const s = StyleSheet.create({
  fill: { ...StyleSheet.absoluteFill, backgroundColor: color.boot },
  center: { flex: 1, alignItems: "center", justifyContent: "center", gap: 18, paddingHorizontal: space.xxl },
  msg: { textAlign: "center" },
  bar: { position: "absolute", left: 0, right: 0, bottom: 0, gap: 12, paddingHorizontal: space.xxl, backgroundColor: "rgba(0,0,0,0.45)" },
  hint: { textAlign: "center" },
  paste: { gap: 8 },
  input: { minHeight: 48, borderRadius: radius.field, borderWidth: 1, borderColor: color.lineStrong, paddingHorizontal: 14, color: color.ice },
});
