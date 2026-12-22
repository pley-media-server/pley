// What the Microsoft Store's package of the desktop app says of itself, apart from
// package-msix.mjs so that it is tested on any system.

/**
 * The Store's version for the app's [version]: four numbers, the last 0 (the Store's own) and the
 * first never 0, which it refuses. The first is therefore one above the app's, so that every
 * later version stays above the ones before it: 0.1.17 is 1.1.17.0, and 1.0.0 will be 2.0.0.0.
 */
export function storeVersion(version) {
  const parts = /^(\d+)\.(\d+)\.(\d+)$/.exec(version)?.slice(1).map(Number);
  if (!parts) throw new Error(`${version} isn't a version of three numbers`);
  parts[0] += 1;
  if (parts.some((part) => part > 65535)) throw new Error(`${version} has a number above 65535, the Store's highest`);
  return [...parts, 0].join(".");
}

/** The manifest [template] for the app's [version]. */
export function manifest(template, version) {
  if (template.split("{{version}}").length !== 2) throw new Error("the manifest has no single {{version}}");
  return template.replace("{{version}}", storeVersion(version));
}

/**
 * makepri's [config] without its packaging element, which puts the pictures of 200% screens in an
 * index of their own, for a bundle's resource package. In a single package Windows reads the main
 * index alone, and would stretch the smaller pictures.
 */
export function wholeIndex(config) {
  const whole = config.replace(/\s*<packaging>[\s\S]*?<\/packaging>/, "");
  if (whole === config) throw new Error("makepri's config has no packaging element");
  return whole;
}
