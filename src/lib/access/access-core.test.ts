import assert from "node:assert/strict";
import test from "node:test";
import {
  NO_CAPABILITIES,
  NO_GROUP,
  OPEN_CAPABILITIES,
  ago,
  atLeast,
  canAdminister,
  canControl,
  canView,
  groupChoices,
  isViewOnly,
  lockoutReason,
  matchesGroup,
  passwordProblem,
  readableOn,
  sectionAllowed,
  setupLinkUrl,
  setupTokenFrom,
  sortUsers,
  sourceText,
  type Effective,
  type PhoneAccess,
  type UserRow,
} from "./access-core.ts";

const lab = { id: "g_lab", name: "Lab", color: "#4aa3ff" };
const office = { id: "g_office", name: "Office", color: "#ff9f43" };
const phone = (level: Effective["level"] | null, groups = [lab]): PhoneAccess => ({
  groups,
  access: level ? { level, source: { kind: "phone" } } : undefined,
});

test("what each level lets the page enable", () => {
  assert.deepEqual([canView(phone("view")), canControl(phone("view")), canAdminister(phone("view"))], [true, false, false]);
  assert.deepEqual([canView(phone("control")), canControl(phone("control")), canAdminister(phone("control"))], [true, true, false]);
  assert.deepEqual([canView(phone("admin")), canControl(phone("admin")), canAdminister(phone("admin"))], [true, true, true]);
  assert.deepEqual([canView(phone("none")), canControl(phone("none")), canAdminister(phone("none"))], [false, false, false]);
  assert.equal(isViewOnly(phone("view")), true);
  assert.equal(isViewOnly(phone("control")), false);
});

test("a phone without an access field comes from an agent that restricts nothing", () => {
  assert.equal(canControl({}), true);
  assert.equal(canAdminister(undefined), true);
  assert.equal(isViewOnly(null), false);
  assert.equal(atLeast("control", "view"), true);
  assert.equal(atLeast("view", "control"), false);
});

test("where a level comes from reads as a sentence", () => {
  assert.equal(sourceText({ kind: "phone" }), "Set on this phone");
  assert.equal(sourceText({ kind: "groups", groups: [lab] }), "From group Lab");
  assert.equal(sourceText({ kind: "groups", groups: [lab, office] }), "From groups Lab and Office (the highest wins)");
  assert.equal(sourceText({ kind: "default" }), "Nothing grants access");
  assert.match(sourceText({ kind: "global" }), /Global Admin/);
  assert.equal(sourceText(undefined), "");
});

test("badge text picks black or white for the colour behind it", () => {
  assert.equal(readableOn("#ffffff"), "#000000");
  assert.equal(readableOn("#f2c94c"), "#000000");
  assert.equal(readableOn("#000000"), "#ffffff");
  assert.equal(readableOn("#4a2a9a"), "#ffffff");
  assert.equal(readableOn("not a colour"), "#ffffff");
});

test("the group filter: everything, one group, or phones in no group", () => {
  const phones = [phone("view", [lab]), phone("view", [lab, office]), phone("view", [])];
  assert.equal(phones.filter((p) => matchesGroup(p, "")).length, 3);
  assert.equal(phones.filter((p) => matchesGroup(p, "g_lab")).length, 2);
  assert.equal(phones.filter((p) => matchesGroup(p, "g_office")).length, 1);
  assert.equal(phones.filter((p) => matchesGroup(p, NO_GROUP)).length, 1);
  assert.deepEqual(groupChoices(phones).map((g) => g.name), ["Lab", "Office"]);
});

test("pages by role: a Global Admin sees every page, a Standard User only the working ones", () => {
  for (const section of ["control", "manage", "apps", "files", "macros", "automate", "developer", "hosts", "events", "storage", "settings", "users", "groups"]) {
    assert.equal(sectionAllowed(section, true, NO_CAPABILITIES), true, section);
  }
  assert.equal(sectionAllowed("control", false, NO_CAPABILITIES), true);
  assert.equal(sectionAllowed("macros", false, NO_CAPABILITIES), true);
  for (const section of ["manage", "apps", "files", "automate", "developer", "hosts", "events", "storage", "settings", "users"]) {
    assert.equal(sectionAllowed(section, false, NO_CAPABILITIES), false, section);
  }
  // A phone's Full Admin gets the tools for their phones, still nothing server-wide.
  const phoneAdmin = { ...NO_CAPABILITIES, administersPhones: true };
  assert.deepEqual(["manage", "apps"].map((s) => sectionAllowed(s, false, phoneAdmin)), [true, true]);
  assert.deepEqual(["files", "developer", "hosts", "events", "storage", "settings", "users"].map((s) => sectionAllowed(s, false, phoneAdmin)), [false, false, false, false, false, false, false]);
  assert.equal(sectionAllowed("groups", false, NO_CAPABILITIES), false);
  assert.equal(sectionAllowed("groups", false, { ...NO_CAPABILITIES, manageGroups: true }), true);
  assert.equal(sectionAllowed("groups", false, { ...NO_CAPABILITIES, administersPhones: true }), true);
  assert.equal(sectionAllowed("users", false, { ...NO_CAPABILITIES, administersPhones: true }), false, "a phone's Full Admin gets no Users page");
  assert.equal(sectionAllowed("users", false, OPEN_CAPABILITIES), true);
});

const user = (id: string, role: UserRow["role"], status: UserRow["status"], username = id): UserRow => ({
  id, username, displayName: "", notes: "", role, status, mustChangePassword: false, created: "", lastLogin: null, passkeys: 0, sessions: 0, hasPassword: true, setupPending: false,
});

test("the last active Global Admin cannot be removed, disabled or demoted", () => {
  const only = [user("a", "global_admin", "active"), user("b", "standard", "active")];
  for (const change of ["delete", "disable", "demote"] as const) {
    assert.match(lockoutReason(only, "a", change) ?? "", /last active Global Admin/);
    assert.equal(lockoutReason(only, "b", change), null);
  }
  const two = [...only, user("c", "global_admin", "active")];
  assert.equal(lockoutReason(two, "a", "delete"), null);
  // A disabled Global Admin does not count as one who can sign in.
  const oneDisabled = [user("a", "global_admin", "active"), user("c", "global_admin", "disabled")];
  assert.match(lockoutReason(oneDisabled, "a", "disable") ?? "", /last active/);
  assert.equal(lockoutReason(oneDisabled, "c", "delete"), null);
});

test("setup links and passwords", () => {
  assert.equal(setupLinkUrl("https://adboard.example.com/", "a b+c"), "https://adboard.example.com/login/?setup=a%20b%2Bc");
  assert.equal(setupTokenFrom("?setup=abc123&next=%2F"), "abc123");
  assert.equal(setupTokenFrom("?next=%2F"), null);
  assert.equal(setupTokenFrom("?setup="), null);
  assert.match(passwordProblem("short", "short") ?? "", /at least 8/);
  assert.match(passwordProblem("long enough", "long enough!") ?? "", /do not match/);
  assert.equal(passwordProblem("long enough", "long enough"), null);
});

test("last login reads as time since", () => {
  const now = Date.parse("2026-12-21T12:00:00Z");
  assert.equal(ago(null, now), "never");
  assert.equal(ago("2026-12-21T11:59:50Z", now), "just now");
  assert.equal(ago("2026-12-21T11:30:00Z", now), "30 min ago");
  assert.equal(ago("2026-12-21T07:00:00Z", now), "5 h ago");
  assert.equal(ago("2026-12-20T09:00:00Z", now), "yesterday");
  assert.equal(ago("2026-12-10T12:00:00Z", now), "11 days ago");
});

test("the Users table lists Global Admins first, then by name", () => {
  const rows = [user("1", "standard", "active", "zed"), user("2", "global_admin", "active", "root"), user("3", "standard", "active", "amy")];
  assert.deepEqual(sortUsers(rows).map((u) => u.username), ["root", "amy", "zed"]);
});
