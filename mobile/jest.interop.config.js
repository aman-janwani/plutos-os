// The interop tests start the real pikko-linkd and the real plutos-relay.
module.exports = {
  preset: '@react-native/jest-preset',
  testEnvironment: 'node',
  testMatch: ['<rootDir>/tests/interop/**/*.test.ts'],
  // The first run compiles the relay and the link.
  testTimeout: 120000,
  transformIgnorePatterns: [
    'node_modules/(?!((jest-)?react-native|@react-native(-community)?|@noble)/)',
  ],
  maxWorkers: 1,
};
