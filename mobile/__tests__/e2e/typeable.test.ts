import { parseQr } from "../../src/link/qrlink";
import { typeableLink } from "../../e2e/typeable";

const room = "00112233445566778899aabbccddeeff";
const fragment = `v=1&r=${room}&k=${"a".repeat(64)}&s=${"b".repeat(64)}&u=ws%3A%2F%2F127.0.0.1%3A40123%2Fws`;

test("decodes the values into a bare fragment the app still reads", () => {
  const link = typeableLink(fragment);
  expect(link).toBe(`v=1&r=${room}&k=${"a".repeat(64)}&s=${"b".repeat(64)}&u=ws://127.0.0.1:40123/ws`);
  const q = parseQr(link, { allowLocalWs: true });
  expect(q.ok && q.link.relay).toBe("ws://127.0.0.1:40123/ws");
});

test("refuses a link with characters that can't be typed", () => {
  expect(() => typeableLink(`${fragment}&x=a%20b`)).toThrow(/can't type/);
  expect(() => typeableLink("v=1&broken")).toThrow(/unexpected part/);
});
