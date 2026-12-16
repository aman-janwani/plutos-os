/* eslint-env jest */
// Screen tests run with no notch and with reduced motion, so nothing loops.
jest.mock('react-native-safe-area-context', () => require('react-native-safe-area-context/jest/mock').default);

const { AccessibilityInfo } = require('react-native');
jest.spyOn(AccessibilityInfo, 'isReduceMotionEnabled').mockResolvedValue(true);

// The camera is native: tests get a camera that is allowed and sees nothing.
// The scanner's own test replaces this with one it can feed codes to.
jest.mock('react-native-vision-camera', () => ({
  Camera: () => null,
  useCameraDevice: () => ({ id: 'back' }),
  useCameraPermission: () => ({ hasPermission: true, canRequestPermission: false, requestPermission: async () => true }),
  VisionCamera: { createObjectOutput: () => ({ setOnObjectsScannedCallback: () => {} }) },
  isScannedCode: () => true,
}));
jest.mock('react-native-vision-camera-barcode-scanner', () => ({
  createBarcodeScannerOutput: () => ({}),
}));
