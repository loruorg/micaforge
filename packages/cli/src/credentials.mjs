/**
 * The API key of each install, in one file that only its owner can read. `MICAFORGE_API_KEY`
 * and `MICAFORGE_URL` come first, for CI and containers.
 */
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { homedir } from "node:os";
import { dirname, join } from "node:path";

/** @param {Record<string, string | undefined>} env */
export const credentialsFile = (env) =>
  join(env.XDG_CONFIG_HOME || join(env.HOME || env.USERPROFILE || homedir(), ".config"), "micaforge", "credentials.json");

/** @param {string} file @returns {Promise<{ url?: string, keys: Record<string, string> }>} */
export async function readCredentials(file) {
  try {
    const { url, keys } = JSON.parse(await readFile(file, "utf8"));
    return { url, keys: keys ?? {} };
  } catch (error) {
    if (/** @type {any} */ (error).code === "ENOENT") return { keys: {} };
    throw new Error(`${file} cannot be read as JSON. Delete it and run micaforge signup again.`, { cause: error });
  }
}

/** Keep `key` for the install at `url`, and use that install from now on. @param {string} file @param {string} url @param {string} key */
export async function saveKey(file, url, key) {
  const { keys } = await readCredentials(file);
  await mkdir(dirname(file), { recursive: true, mode: 0o700 });
  await writeSecret(file, `${JSON.stringify({ url, keys: { ...keys, [url]: key } }, null, 2)}\n`);
}

/** Write a file that only its owner can read, also when it exists with wider rights. @param {string} file @param {string} text */
export async function writeSecret(file, text) {
  await writeFile(file, "", { mode: 0o600 });
  const { chmod } = await import("node:fs/promises");
  await chmod(file, 0o600);
  await writeFile(file, text);
}
