// Serves the interop rig for the emulator flow (e2e/run-paired.sh).
module.exports = {
  preset: '@react-native/jest-preset',
  testEnvironment: 'node',
  testMatch: ['<rootDir>/e2e/rig-serve.e2e.ts'],
  testTimeout: 1800000,
  transformIgnorePatterns: [
    'node_modules/(?!((jest-)?react-native|@react-native(-community)?|@noble)/)',
  ],
  maxWorkers: 1,
};
