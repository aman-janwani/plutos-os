// Home: what typed text becomes a job draft. A question or a remark is
// asked, not drafted as a job (#416).
import { expect, test } from "@playwright/test";
import { draftFrom } from "../src/surfaces/home/model";

test("an ordinary question or remark is asked, not drafted as a job", () => {
  for (const said of [
    "How many people visit Paris every day?",
    "What do cats do every night?",
    "how many people visit Paris every day",
    "Keep in mind that I am vegetarian",
    "Keep it short: what is a black hole?",
  ]) {
    expect(draftFrom(said), said).toBeNull();
  }
  // Asking for a standing job is still one, as a question too.
  for (const said of [
    "Can you check my bills every day?",
    "Could you tidy my downloads every Sunday evening?",
    "Keep my Downloads tidy",
    "Keep the desktop clean",
    "Keep an eye on my disk space",
    "Please keep track of my bills",
  ]) {
    expect(draftFrom(said), said).not.toBeNull();
  }
});
