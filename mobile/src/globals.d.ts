// Hermes provides these; React Native's types do not declare them.
declare class TextEncoder {
  encode(input?: string): Uint8Array;
}
declare class TextDecoder {
  constructor(label?: string, options?: { fatal?: boolean });
  decode(input?: Uint8Array): string;
}
interface MessageEvent {
  data?: any;
}
interface WebSocket {
  binaryType: string;
}
