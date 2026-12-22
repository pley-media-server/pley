#!/usr/bin/env bun
// Packages the built desktop app for the Microsoft Store, on Windows with the Windows SDK:
//
//   bun run --cwd apps/desktop build
//   bun apps/desktop/scripts/package-msix.mjs      apps/desktop/src-tauri/target/release/bundle/msix/pley-desktop.msix
//
// The package is unsigned: the Store signs it once it is certified. To try it on a computer, sign it
// with a certificate of your own that the computer trusts, its subject the manifest's Publisher.

import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { manifest, wholeIndex } from "./msix.mjs";

const app = join(dirname(fileURLToPath(import.meta.url)), "..");
const release = join(app, "src-tauri/target/release");
const program = join(release, "pley-desktop.exe");

/** The newest Windows SDK's folder of tools. */
function sdk() {
  const bin = join(process.env["ProgramFiles(x86)"] ?? "C:\\Program Files (x86)", "Windows Kits\\10\\bin");
  const versions = existsSync(bin) ? readdirSync(bin).filter((name) => existsSync(join(bin, name, "x64\\makeappx.exe"))) : [];
  versions.sort((a, b) => b.localeCompare(a, "en", { numeric: true }));
  if (!versions.length) throw new Error(`no Windows SDK in ${bin}`);
  return join(bin, versions[0], "x64");
}

function run(tool, ...args) {
  const { status, error } = spawnSync(tool, args, { stdio: "inherit" });
  if (error) throw error;
  if (status !== 0) throw new Error(`${tool} ended with ${status}`);
}

if (process.platform !== "win32") throw new Error("the Store's package is built on Windows");
if (!existsSync(program)) throw new Error(`${program} isn't built: bun run --cwd apps/desktop build`);

const tools = sdk();
const { version } = JSON.parse(readFileSync(join(app, "package.json"), "utf8"));
const out = join(release, "bundle/msix");
const files = join(release, "msix");
rmSync(files, { recursive: true, force: true });
rmSync(out, { recursive: true, force: true });
mkdirSync(files, { recursive: true });
mkdirSync(out, { recursive: true });

writeFileSync(join(files, "AppxManifest.xml"), manifest(readFileSync(join(app, "msix/AppxManifest.xml"), "utf8"), version));
cpSync(join(app, "msix/Assets"), join(files, "Assets"), { recursive: true });
cpSync(program, join(files, "pley-desktop.exe"));
cpSync(join(app, "../../LICENSE"), join(files, "LICENSE.txt"));

// The index of the pictures' sizes: without it Windows finds none of them by the manifest's names.
const config = join(release, "msix-priconfig.xml");
run(join(tools, "makepri.exe"), "createconfig", "/cf", config, "/dq", "en-US", "/o");
writeFileSync(config, wholeIndex(readFileSync(config, "utf8")));
run(join(tools, "makepri.exe"), "new", "/pr", files, "/cf", config, "/mn", join(files, "AppxManifest.xml"), "/of", join(files, "resources.pri"), "/o");
run(join(tools, "makeappx.exe"), "pack", "/d", files, "/p", join(out, "pley-desktop.msix"), "/o");
