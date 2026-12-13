// Push notifications: the interface only. Nothing here talks to a push
// service, holds a key or has an account.
//
// The plan (design record, section 7): content-free web push. A message
// carries no words, only a one-letter kind, so the push service and the
// relay learn nothing but "something happened":
//   "q"  Plutos has a question     "t"  A task finished
// The app opens and fetches the real question over the relay. The service
// worker (sw.js) turns the kind into a fixed sentence.
//
// What a real implementation needs, left for a later change on purpose:
//   - a VAPID key pair held by whoever sends (never committed here);
//   - the phone's PushSubscription handed to the computer inside the
//     encrypted channel, and the computer (or a small Plutos service)
//     posting to it when a question opens or a task ends.

export type PushResult =
  | { status: "unavailable"; reason: string }
  | { status: "denied" }
  | { status: "subscribed"; subscription: unknown };

export interface PushService {
  /** Whether this browser can do web push at all. */
  supported(): boolean;
  /** Asks permission and subscribes. The stub never does. */
  subscribe(): Promise<PushResult>;
}

/** The only implementation today: push is not switched on. */
export const noPush: PushService = {
  supported: () => false,
  subscribe: async () => ({ status: "unavailable", reason: "Notifications aren't available yet." }),
};

export type PushKind = "q" | "t";

/** The fixed sentence for a kind. No question text ever goes in a push. */
export function pushSentence(kind: string): { title: string; body: string } {
  if (kind === "q") return { title: "Plutos has a question", body: "Open the app to answer." };
  if (kind === "t") return { title: "Task finished", body: "Open the app to see it." };
  return { title: "Plutos", body: "Open the app." };
}
