import assert from "node:assert/strict";
import test from "node:test";
import {
  accountLabel,
  accountNeeded,
  addressNotes,
  changedFields,
  claudeCommand,
  draftOf,
  needsNewToken,
  riskyChanges,
  type McpState,
} from "./mcp-settings-core.ts";

const state = (over: Partial<McpState> = {}): McpState => ({
  enabled: false,
  control: false,
  remote: false,
  account: null,
  accounts: [],
  token: { set: false, createdAt: null },
  sources: { enabled: { kind: "default" }, control: { kind: "default" }, remote: { kind: "default" }, account: { kind: "default" }, token: { kind: "default" } },
  url: "http://127.0.0.1:3848/mcp",
  bind: "all",
  problem: null,
  ...over,
});

test("only what changed is sent, and nothing the environment pins", () => {
  const s = state();
  assert.deepEqual(changedFields(s, draftOf(s)), {});
  assert.deepEqual(changedFields(s, { enabled: true, control: false, remote: true, userId: "u1" }), { enabled: true, remote: true, userId: "u1" });
  const pinned = state({ sources: { ...s.sources, remote: { kind: "env", name: "ADBOARD_MCP_REMOTE" }, account: { kind: "env", name: "ADBOARD_MCP_USER" } } });
  assert.deepEqual(changedFields(pinned, { enabled: true, control: true, remote: true, userId: "u1" }), { enabled: true, control: true });
});

test("switching on needs an account, and makes a token when there is none", () => {
  const s = state();
  assert.equal(accountNeeded(s, { ...draftOf(s), enabled: true }), "Choose the account MCP acts as.");
  assert.equal(accountNeeded(s, { ...draftOf(s), enabled: true, userId: "u1" }), null);
  assert.equal(accountNeeded(s, draftOf(s)), null, "nothing to choose while it is off");
  assert.ok(needsNewToken(s, { ...draftOf(s), enabled: true }));
  assert.ok(!needsNewToken(state({ token: { set: true, createdAt: 1 } }), { ...draftOf(s), enabled: true }));
  const env = state({ sources: { ...s.sources, token: { kind: "env", name: "ADBOARD_MCP_TOKEN" } } });
  assert.ok(!needsNewToken(env, { ...draftOf(s), enabled: true }));
});

test("turning on control or other computers is asked about; turning them off is not", () => {
  assert.deepEqual(riskyChanges({ control: true }), { control: true, remote: false });
  assert.deepEqual(riskyChanges({ remote: true, control: false }), { control: false, remote: true });
  assert.equal(riskyChanges({ control: false, remote: false, enabled: true }), null);
});

test("the address comes with what stops it working", () => {
  assert.deepEqual(addressNotes(state()), ["Only programs on the ADBoard computer can use this address."]);
  assert.match(addressNotes(state({ bind: "192.168.1.5" })).join(" "), /listens on 192\.168\.1\.5 only/);
  const remote = addressNotes(state({ remote: true, bind: "loopback" })).join(" ");
  assert.match(remote, /in place of 127\.0\.0\.1/);
  assert.match(remote, /unencrypted/);
  assert.match(remote, /still cannot connect/);
  assert.deepEqual(addressNotes(state({ remote: true, url: "https://adboard.example.com/mcp" })), []);
});

test("the client command and account names read plainly", () => {
  assert.equal(claudeCommand("http://127.0.0.1:3848/mcp", "abc"), 'claude mcp add --transport http adboard http://127.0.0.1:3848/mcp --header "Authorization: Bearer abc"');
  assert.equal(accountLabel({ id: "1", username: "sam", displayName: "", role: "standard" }), "sam · Standard");
  assert.equal(accountLabel({ id: "1", username: "sam", displayName: "Sam K", role: "global_admin" }), "Sam K (sam) · Global Admin");
});
