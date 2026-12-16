// The app's fonts (made by scripts/fonts.py), linked into the native projects
// with `npx react-native-asset`.
module.exports = {
  assets: ['./assets/fonts'],
  dependencies: {
    // Android scans QR codes with the barcode scanner (ML Kit); iOS uses the
    // camera's own object output, so the scanner is not linked there.
    'react-native-vision-camera-barcode-scanner': { platforms: { ios: null } },
  },
};
