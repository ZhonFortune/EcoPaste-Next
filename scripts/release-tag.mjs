import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

const mainRef = "refs/heads/main";
const originMain = "refs/remotes/origin/main";
const tagRefPrefix = "refs/tags/";
const releaseRef = /^refs\/tags\/(?:v|.*-v)[0-9]/;
const versionPart = "(?:0|[1-9][0-9]*)";
const versionPattern = `${versionPart}\\.${versionPart}\\.${versionPart}`;
const labelPattern = "[A-Za-z0-9]+(?:[._-][A-Za-z0-9]+)*";
const releaseTag = new RegExp(
  `^(?:v(${versionPattern})|(test|preview|stable)-v(${versionPattern})(?:-${labelPattern})?)$`,
);

/**
 * Reads Git objects without relying on the contents of the working tree.
 */
function git(...args) {
  return execFileSync("git", args, { encoding: "utf8" }).trim();
}

/**
 * Checks whether a commit is reachable from a ref.
 */
function isAncestor(commit, ref) {
  try {
    return git("merge-base", commit, ref) === commit;
  } catch {
    return false;
  }
}

/**
 * Reads an optional JSON file from a commit, returning an empty config when absent.
 */
function readOptionalJson(commit, path) {
  const trackedPaths = git("ls-tree", "-r", "--name-only", commit, "--", path)
    .split(/\r?\n/)
    .filter(Boolean);
  if (!trackedPaths.includes(path)) return {};

  return JSON.parse(git("show", `${commit}:${path}`));
}

/**
 * Validates a tag and the exact commit it would publish.
 */
function validate(tag, target, ...mainRefs) {
  const match = releaseTag.exec(tag);
  if (!match || match[0] !== tag) {
    throw new Error("Expected vX.Y.Z or {test,preview,stable}-vX.Y.Z[-label].");
  }

  const version = match[1] ?? match[3];
  const channel = match[2] ?? "stable";
  const commit = git(
    "rev-parse",
    "--verify",
    "--end-of-options",
    `${target}^{commit}`,
  );
  const onMain = mainRefs.some((ref) => isAncestor(commit, ref));
  if (!onMain) {
    throw new Error("Release tags must point to a commit on main.");
  }

  const packageVersion = JSON.parse(
    git("show", `${commit}:package.json`),
  ).version;
  const cargoManifest = git("show", `${commit}:src-tauri/Cargo.toml`);
  const cargoVersion = /^version = "([^"]+)"$/m.exec(cargoManifest)?.[1];
  if (packageVersion !== version || cargoVersion !== version) {
    throw new Error(
      `Expected package.json and Cargo.toml versions to match v${version}. Commit version changes to main before tagging.`,
    );
  }

  const config = JSON.parse(git("show", `${commit}:src-tauri/tauri.conf.json`));
  for (const platform of ["windows", "macos"]) {
    const overridePath = `src-tauri/tauri.${platform}.conf.json`;
    const overrides = readOptionalJson(commit, overridePath);
    const updaterArtifacts =
      overrides.bundle?.createUpdaterArtifacts ??
      config.bundle?.createUpdaterArtifacts;
    if (
      (overrides.identifier ?? config.identifier) !==
        "com.ayangweb.eco-paste" ||
      (overrides.productName ?? config.productName) !== "EcoPaste" ||
      updaterArtifacts !== false ||
      config.plugins?.updater ||
      overrides.plugins?.updater
    ) {
      throw new Error(
        "Release requires the original EcoPaste application identity and disabled Tauri updater.",
      );
    }
  }

  return { channel, commit };
}

/**
 * Checks tag updates against main, including a main ref updated in the same transaction.
 */
function validateRefUpdates(isPush) {
  const updates = readFileSync(0, "utf8")
    .trim()
    .split(/\r?\n/)
    .map((line) => {
      const [, target, ref] = line.split(" ");
      return { ref, target };
    })
    .filter(({ ref, target }) => {
      return ref && target && !/^0+$/.test(target);
    });

  const pendingMain = updates.find(({ ref }) => {
    return ref === (isPush ? mainRef : originMain);
  });
  const mainRefs = isPush
    ? [pendingMain?.target ?? originMain]
    : [mainRef, pendingMain?.target ?? originMain];
  for (const { ref, target } of updates) {
    if (releaseRef.test(ref)) {
      validate(ref.slice(tagRefPrefix.length), target, ...mainRefs);
    }
  }
}

const [command, tag, target = "HEAD"] = process.argv.slice(2);

try {
  switch (command) {
    case "create": {
      const { commit } = validate(tag, target, mainRef);
      execFileSync("git", ["tag", "--annotate", "--", tag, commit], {
        stdio: "inherit",
      });
      break;
    }
    case "reference-transaction": {
      validateRefUpdates(false);
      break;
    }
    case "validate": {
      const { channel } = validate(tag, target, originMain);
      process.stdout.write(`${channel}\n`);
      break;
    }
    case "pre-push": {
      if (tag === "origin") validateRefUpdates(true);
      break;
    }
    default:
      throw new Error("Unknown release-tag command.");
  }
} catch (error) {
  process.stderr.write(`${error.message}\n`);
  process.exitCode = 1;
}
