module.exports = {
  preset: '@react-native/jest-preset',
  setupFiles: ['<rootDir>/jest.setup.js'],
  // The interop tests need the real link and relay; they run as test:interop.
  testPathIgnorePatterns: ['/node_modules/', '<rootDir>/tests/interop/'],
  // The @noble packages ship as ES modules; let Babel compile them.
  transformIgnorePatterns: [
    'node_modules/(?!((jest-)?react-native|@react-native(-community)?|@noble|react-native-svg)/)',
  ],
};
