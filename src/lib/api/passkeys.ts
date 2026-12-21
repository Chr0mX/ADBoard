/**
 * Browser side of passkeys: converts between the agent's JSON (WebAuthn binary fields as base64url text)
 * and what `navigator.credentials` wants, and turns the browser's errors into plain sentences.
 * No network calls here; see auth.ts.
 */

export function b64urlToBytes(text: string): Uint8Array<ArrayBuffer> {
  const padded = text.replace(/-/g, "+").replace(/_/g, "/").padEnd(Math.ceil(text.length / 4) * 4, "=");
  const binary = atob(padded);
  const bytes = new Uint8Array(new ArrayBuffer(binary.length));
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

export function bytesToB64url(data: ArrayBuffer | ArrayBufferView): string {
  const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

interface WireDescriptor {
  id: string;
  type: string;
  transports?: string[];
}

interface WireCreation {
  publicKey: Record<string, unknown> & {
    challenge: string;
    user: { id: string; name: string; displayName: string };
    excludeCredentials?: WireDescriptor[];
  };
}

interface WireRequest {
  publicKey: Record<string, unknown> & { challenge: string; allowCredentials?: WireDescriptor[] };
}

function descriptors(list: WireDescriptor[] | undefined): PublicKeyCredentialDescriptor[] | undefined {
  return list?.map((item) => ({ ...item, id: b64urlToBytes(item.id) }) as PublicKeyCredentialDescriptor);
}

export function decodeCreationOptions(wire: WireCreation): PublicKeyCredentialCreationOptions {
  const key = wire.publicKey;
  return {
    ...key,
    challenge: b64urlToBytes(key.challenge),
    user: { ...key.user, id: b64urlToBytes(key.user.id) },
    excludeCredentials: descriptors(key.excludeCredentials),
  } as unknown as PublicKeyCredentialCreationOptions;
}

export function decodeRequestOptions(wire: WireRequest): PublicKeyCredentialRequestOptions {
  const key = wire.publicKey;
  return {
    ...key,
    challenge: b64urlToBytes(key.challenge),
    allowCredentials: descriptors(key.allowCredentials),
  } as unknown as PublicKeyCredentialRequestOptions;
}

interface RawCredential {
  id: string;
  rawId: ArrayBuffer;
  type: string;
  response: Record<string, unknown>;
}

/** What the agent's `RegisterPublicKeyCredential` reads. */
export function encodeRegistration(credential: PublicKeyCredential) {
  const response = credential.response as AuthenticatorAttestationResponse;
  return {
    id: credential.id,
    rawId: bytesToB64url(credential.rawId),
    type: credential.type,
    extensions: {},
    response: {
      attestationObject: bytesToB64url(response.attestationObject),
      clientDataJSON: bytesToB64url(response.clientDataJSON),
      transports: typeof response.getTransports === "function" ? response.getTransports() : undefined,
    },
  };
}

/** What the agent's `PublicKeyCredential` (an assertion) reads. */
export function encodeAssertion(credential: PublicKeyCredential) {
  const response = credential.response as AuthenticatorAssertionResponse;
  return {
    id: credential.id,
    rawId: bytesToB64url(credential.rawId),
    type: credential.type,
    extensions: {},
    response: {
      authenticatorData: bytesToB64url(response.authenticatorData),
      clientDataJSON: bytesToB64url(response.clientDataJSON),
      signature: bytesToB64url(response.signature),
      userHandle: response.userHandle ? bytesToB64url(response.userHandle) : null,
    },
  };
}

export type { RawCredential };

/** Passkeys need a secure context (https or localhost) and a browser with WebAuthn. */
export function passkeysSupported(): boolean {
  return typeof window !== "undefined" && window.isSecureContext && typeof window.PublicKeyCredential === "function" && !!navigator.credentials;
}

export function passkeyUnavailableReason(): string | null {
  if (typeof window === "undefined") return null;
  if (!window.isSecureContext) return "Passkeys only work on https:// or localhost. Open ADBoard through its https address.";
  if (typeof window.PublicKeyCredential !== "function") return "This browser does not support passkeys.";
  return null;
}

/** A sentence for what the browser reported. `cancelled` is true when the person closed the prompt. */
export function passkeyError(error: unknown): { message: string; cancelled: boolean } {
  const name = error instanceof DOMException ? error.name : error instanceof Error ? error.name : "";
  if (name === "NotAllowedError" || name === "AbortError") {
    return { message: "The passkey prompt was closed or timed out.", cancelled: true };
  }
  if (name === "InvalidStateError") return { message: "This device already has a passkey for ADBoard.", cancelled: false };
  if (name === "SecurityError") return { message: "This address cannot use passkeys. Open ADBoard through its https address.", cancelled: false };
  if (name === "NotSupportedError") return { message: "This device cannot make this kind of passkey.", cancelled: false };
  return { message: error instanceof Error && error.message ? error.message : "The passkey did not work.", cancelled: false };
}
