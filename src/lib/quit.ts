import { quitApp, quitCancelled } from "./ipc";

/**
 * Quitting (Cmd+Q, the menu): quits if nothing unsaved is kept, otherwise
 * tells the backend the quit was cancelled so it stops waiting for windows.
 */
export async function handleQuitRequest(canLeave: () => Promise<boolean>) {
  if (await canLeave()) await quitApp();
  else await quitCancelled().catch(() => {});
}
