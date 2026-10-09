/** Turns a getUserMedia error into something a person can act on. */
export function mediaError(e: unknown, device: "camera" | "microphone"): { message: string; settings: boolean } {
  const name = (e as { name?: string })?.name ?? "";
  if (name === "NotAllowedError" || name === "SecurityError")
    return { message: `TidySpace isn't allowed to use the ${device}. Turn it on in System Settings, then try again.`, settings: true };
  if (name === "NotFoundError" || name === "OverconstrainedError")
    return { message: `No ${device} was found. If it's external, check the cable.`, settings: false };
  if (name === "NotReadableError")
    return { message: `The ${device} is in use by another app or isn't responding. Quit apps that might use it and try again.`, settings: false };
  return { message: `Couldn't start the ${device}: ${String((e as Error)?.message ?? e)}`, settings: false };
}
