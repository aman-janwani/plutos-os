// PAP's web provider: Plutos's web apps publish their DOM and ARIA as a live
// tree of named nodes (snapshot, then diffs) for the agent to read and act
// on by name, and register app verbs it can call. types.ts is the page <->
// host JSON contract.
export { startProvider, VIEWPORT_ROWS, type Provider, type ProviderOptions } from "./observe";
export {
  registerVerb,
  registerUndoVerb,
  UNDO_NAMESPACES,
  MAX_UNDO_TOKEN_BYTES,
  type ParamSpec,
  type UndoNamespace,
  type VerbDescriptor,
  type VerbResult,
} from "./verbs";
export * from "./types";
export { expectFromNode, type InvokeExpect } from "./outside";
