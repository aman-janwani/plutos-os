// Node's WebSocket for the interop tests: the app's own code takes the
// WebSocket constructor as an option (WS), so no global is patched.
import WebSocket from "ws";

export const WebSocket_ = WebSocket as unknown as typeof globalThis.WebSocket;
export { WebSocket_ as WebSocket };
