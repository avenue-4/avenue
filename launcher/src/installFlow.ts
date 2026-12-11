// The order of a registry install, apart from the window that shows it: the package is downloaded and checked
// first (`inspect_registry_mod`, which installs nothing), the player is asked about what it can do, and only an
// allowed package is installed (`download_registry_mod`, with the token of that inspection).

import type { PackageManifest, RegistryMod } from "./types";

export interface InstallSteps {
  /** Reads and checks the package; installs nothing. */
  inspect(m: RegistryMod): Promise<PackageManifest>;
  /** Shows what the package can do; resolves `true` when the player allows the install. */
  ask(m: RegistryMod, manifest: PackageManifest): Promise<boolean>;
  /** Installs the package that was inspected. */
  install(m: RegistryMod, inspectToken: string | undefined): Promise<unknown>;
}

/** Runs the steps in order. Resolves `false` when the player said no: nothing is installed then. */
export async function installWithConsent(m: RegistryMod, steps: InstallSteps): Promise<boolean> {
  const manifest = await steps.inspect(m);
  if (!(await steps.ask(m, manifest))) return false;
  await steps.install(m, manifest.inspectToken);
  return true;
}
