import assert from "node:assert/strict";
import test from "node:test";
import { b64urlToBytes, bytesToB64url, decodeCreationOptions, decodeRequestOptions, encodeAssertion, encodeRegistration, passkeyError } from "./passkeys.ts";

const bytes = (...values: number[]) => new Uint8Array(values);

test("base64url round-trips every byte value, without padding", () => {
  const all = new Uint8Array(256).map((_, i) => i);
  const text = bytesToB64url(all);
  assert.ok(!/[+/=]/.test(text));
  assert.deepEqual([...b64urlToBytes(text)], [...all]);
  assert.equal(bytesToB64url(bytes(251, 255)), "-_8");
  assert.deepEqual([...b64urlToBytes("-_8")], [251, 255]);
  assert.equal(bytesToB64url(new ArrayBuffer(0)), "");
});

test("the agent's creation options become binary fields", () => {
  const options = decodeCreationOptions({
    publicKey: {
      challenge: bytesToB64url(bytes(1, 2, 3)),
      rp: { name: "ADBoard", id: "adboard.example.com" },
      user: { id: bytesToB64url(bytes(9, 9)), name: "admin", displayName: "admin" },
      excludeCredentials: [{ id: bytesToB64url(bytes(7)), type: "public-key" }],
      pubKeyCredParams: [{ type: "public-key", alg: -7 }],
    },
  });
  assert.deepEqual([...new Uint8Array(options.challenge as ArrayBuffer)], [1, 2, 3]);
  assert.deepEqual([...new Uint8Array(options.user.id as ArrayBuffer)], [9, 9]);
  assert.deepEqual([...new Uint8Array(options.excludeCredentials![0].id as ArrayBuffer)], [7]);
  assert.equal(options.rp.id, "adboard.example.com");
  assert.equal(options.user.name, "admin");
});

test("the agent's request options become binary fields", () => {
  const options = decodeRequestOptions({
    publicKey: { challenge: bytesToB64url(bytes(5)), rpId: "adboard.example.com", allowCredentials: [{ id: bytesToB64url(bytes(4, 4)), type: "public-key", transports: ["internal"] }] },
  });
  assert.deepEqual([...new Uint8Array(options.challenge as ArrayBuffer)], [5]);
  assert.deepEqual([...new Uint8Array(options.allowCredentials![0].id as ArrayBuffer)], [4, 4]);
  assert.deepEqual(options.allowCredentials![0].transports, ["internal"]);
  assert.equal(decodeRequestOptions({ publicKey: { challenge: "AA" } }).allowCredentials, undefined);
});

test("credentials are sent back as base64url text", () => {
  const registration = encodeRegistration({
    id: "abc",
    rawId: bytes(1, 2).buffer,
    type: "public-key",
    response: { attestationObject: bytes(3).buffer, clientDataJSON: bytes(4).buffer, getTransports: () => ["internal"] },
  } as unknown as PublicKeyCredential);
  assert.deepEqual(registration.response, { attestationObject: "Aw", clientDataJSON: "BA", transports: ["internal"] });
  assert.equal(registration.rawId, "AQI");
  const assertion = encodeAssertion({
    id: "abc",
    rawId: bytes(1).buffer,
    type: "public-key",
    response: { authenticatorData: bytes(5).buffer, clientDataJSON: bytes(6).buffer, signature: bytes(7).buffer, userHandle: null },
  } as unknown as PublicKeyCredential);
  assert.deepEqual(assertion.response, { authenticatorData: "BQ", clientDataJSON: "Bg", signature: "Bw", userHandle: null });
});

test("browser errors become plain sentences", () => {
  const closed = passkeyError(new DOMException("x", "NotAllowedError"));
  assert.equal(closed.cancelled, true);
  assert.match(closed.message, /closed|timed out/);
  assert.equal(passkeyError(new DOMException("x", "InvalidStateError")).cancelled, false);
  assert.match(passkeyError(new DOMException("x", "SecurityError")).message, /https/);
  assert.equal(passkeyError("nothing useful").message, "The passkey did not work.");
});
