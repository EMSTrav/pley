// Whether a Trav_build has all of EMSTrav's work: every branch on the fork
// (and every local feature, fix or optimization branch) is either in the
// build, or listed in branches.json with how it got there or why it isn't.
// A branch nobody listed, or one with commits newer than the list knows, fails.
//
//   bun scripts/trav/check-build.mjs [ref, default HEAD] [--repo <folder>] [--list]
//
// Exits 1 when something is missing.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const args = process.argv.slice(2);
const take = (name) => {
  const i = args.indexOf(name);
  return i < 0 ? undefined : args.splice(i, 2)[1];
};
const repo = take("--repo") ?? join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const list = args.includes("--list");
const ref = args.find((a) => !a.startsWith("--")) ?? "HEAD";

const git = (...a) => execFileSync("git", ["-C", repo, ...a], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], maxBuffer: 1 << 28 }).trim();
const ok = (...a) => {
  try {
    git(...a);
    return true;
  } catch {
    return false;
  }
};

const { branches, features } = JSON.parse(readFileSync(join(dirname(fileURLToPath(import.meta.url)), "branches.json"), "utf8"));

// The fork is "fork" on EMSTrav's PC and "origin" in a cloud session.
const remote = git("remote", "-v").split("\n").find((l) => /EMSTrav\/pley/i.test(l))?.split(/\s/)[0];
if (!remote) throw new Error("no remote is EMSTrav's fork");
const tips = new Map();
const kinds = /^(feature|fix|optimization|deployment|audiobooks)/;
for (const line of git("for-each-ref", "--format=%(objectname) %(refname)", "refs/heads", `refs/remotes/${remote}`).split("\n")) {
  const [sha, name] = line.split(" ");
  const branch = name.replace("refs/heads/", "").replace(`refs/remotes/${remote}/`, "");
  // The fork's copy comes last, and wins over an older local one.
  if (kinds.test(branch)) tips.set(branch, sha);
}

const missing = [];
const notes = [];
for (const [branch, sha] of [...tips].sort()) {
  // Merges apart, all its commits are in.
  if (git("rev-list", "--no-merges", "--count", `${ref}..${sha}`) === "0") continue;
  const known = branches[branch];
  if (!known) missing.push(`${branch}: not in the build, and not listed`);
  else if (!sha.startsWith(known.at) && !ok("merge-base", "--is-ancestor", sha, known.at))
    missing.push(`${branch}: has commits newer than the ${known.at} listed (now ${sha.slice(0, 9)})`);
  else if (known.how === "left out") notes.push(`${branch}: ${known.why}`);
}
// A merge can be there and its code gone (a revert, a conflict resolved wrongly).
for (const [what, { file, has }] of Object.entries(features)) {
  let text = "";
  try {
    text = git("show", `${ref}:${file}`);
  } catch {
    // Reported below: the file isn't there.
  }
  if (!text.includes(has)) missing.push(`${what}: "${has}" isn't in ${file}`);
  else if (list) console.log(`  in: ${what}`);
}

for (const note of notes) console.log(`  left out on purpose: ${note}`);
if (missing.length) {
  console.log(`\nMISSING FROM THIS BUILD (${missing.length}):`);
  for (const m of missing) console.log(`  ${m}`);
  process.exit(1);
}
console.log(`All of EMSTrav's work is in: ${tips.size} branches and ${Object.keys(features).length} features checked.`);
