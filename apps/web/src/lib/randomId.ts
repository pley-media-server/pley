/**
 * 32 random hex digits. `crypto.getRandomValues` works outside secure
 * contexts, unlike `crypto.randomUUID`: the desktop app and a browser on
 * the network often reach Pley over plain http, where randomUUID is missing.
 */
export function randomId(): string {
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}
