import { post } from "./sessionApi";

export type UnlockOptions = { challenge: string; rpId: string; credentialIds: string[] };
export type RegistrationOptions = {
  challenge: string;
  rpId: string;
  userId: string;
  excludeCredentialIds: string[];
};

/** A request the server refused, named by a code the lock screen explains. */
/** Challenges last five minutes on the PC, so options are fetched again before then. */
export const OPTIONS_REFRESH_MS = 240_000;

export class PasskeyRequestError extends Error {}

function fromBase64Url(value: string): Uint8Array<ArrayBuffer> {
  const base64 = value
    .replace(/-/g, "+")
    .replace(/_/g, "/")
    .padEnd(Math.ceil(value.length / 4) * 4, "=");
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index++) bytes[index] = binary.charCodeAt(index);
  return bytes;
}

function toBase64Url(buffer: ArrayBuffer): string {
  let binary = "";
  for (const byte of new Uint8Array(buffer)) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

async function send(path: string, body: object): Promise<unknown> {
  const response = await post(path, body);
  if (response.status === 401) throw new PasskeyRequestError("unauthorized");
  if (response.status === 403) throw new PasskeyRequestError("rejected");
  if (response.status === 409) {
    const result: unknown = await response.json();
    if (result && typeof result === "object" && "error" in result && typeof result.error === "string") {
      throw new PasskeyRequestError(result.error);
    }
  }
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  return response.json();
}

function isStringArray(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((item) => typeof item === "string");
}

export async function unlockOptions(): Promise<UnlockOptions> {
  const result = await send("/api/unlock/options", {});
  if (
    !result ||
    typeof result !== "object" ||
    !("challenge" in result) ||
    typeof result.challenge !== "string" ||
    !("rpId" in result) ||
    typeof result.rpId !== "string" ||
    !("credentialIds" in result) ||
    !isStringArray(result.credentialIds)
  ) {
    throw new Error("Invalid unlock options");
  }
  return { challenge: result.challenge, rpId: result.rpId, credentialIds: result.credentialIds };
}

export async function registrationOptions(): Promise<RegistrationOptions> {
  const result = await send("/api/passkeys/register/options", {});
  if (
    !result ||
    typeof result !== "object" ||
    !("challenge" in result) ||
    typeof result.challenge !== "string" ||
    !("rpId" in result) ||
    typeof result.rpId !== "string" ||
    !("userId" in result) ||
    typeof result.userId !== "string" ||
    !("excludeCredentialIds" in result) ||
    !isStringArray(result.excludeCredentialIds)
  ) {
    throw new Error("Invalid passkey registration options");
  }
  return {
    challenge: result.challenge,
    rpId: result.rpId,
    userId: result.userId,
    excludeCredentialIds: result.excludeCredentialIds,
  };
}

const credentials = (ids: string[]): PublicKeyCredentialDescriptor[] =>
  ids.map((id) => ({ type: "public-key", id: fromBase64Url(id) }));

/** Asks for a passkey. Call it directly from a tap: Safari shows passkeys only then. */
export function requestAssertion(options: UnlockOptions): Promise<Credential | null> {
  return navigator.credentials.get({
    publicKey: {
      challenge: fromBase64Url(options.challenge),
      rpId: options.rpId,
      allowCredentials: credentials(options.credentialIds),
      userVerification: "required",
      timeout: 60_000,
    },
  });
}

export async function sendAssertion(credential: Credential | null): Promise<void> {
  if (
    !(credential instanceof PublicKeyCredential) ||
    !(credential.response instanceof AuthenticatorAssertionResponse)
  ) {
    throw new Error("No passkey assertion");
  }
  await send("/api/unlock", {
    credentialId: toBase64Url(credential.rawId),
    clientDataJson: toBase64Url(credential.response.clientDataJSON),
    authenticatorData: toBase64Url(credential.response.authenticatorData),
    signature: toBase64Url(credential.response.signature),
  });
}

/** Asks to create a passkey. Call it directly from a tap: Safari creates passkeys only then. */
export function requestRegistration(options: RegistrationOptions): Promise<Credential | null> {
  return navigator.credentials.create({
    publicKey: {
      challenge: fromBase64Url(options.challenge),
      rp: { id: options.rpId, name: "Primula" },
      user: { id: fromBase64Url(options.userId), name: "Primula", displayName: "Primula" },
      // ES256 first, the algorithm every platform authenticator supports; RS256 for those that prefer it.
      pubKeyCredParams: [
        { type: "public-key", alg: -7 },
        { type: "public-key", alg: -257 },
      ],
      authenticatorSelection: { residentKey: "required", requireResidentKey: true, userVerification: "required" },
      attestation: "none",
      excludeCredentials: credentials(options.excludeCredentialIds),
      timeout: 60_000,
    },
  });
}

export async function sendRegistration(credential: Credential | null): Promise<void> {
  if (
    !(credential instanceof PublicKeyCredential) ||
    !(credential.response instanceof AuthenticatorAttestationResponse)
  ) {
    throw new Error("No passkey registration");
  }
  await send("/api/passkeys/register", {
    clientDataJson: toBase64Url(credential.response.clientDataJSON),
    attestationObject: toBase64Url(credential.response.attestationObject),
  });
}
