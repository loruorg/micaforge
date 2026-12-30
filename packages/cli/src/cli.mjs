/**
 * The `micaforge` command.
 *
 * It asks nothing: a missing value is an error that names the option. Each command takes
 * `--json`, which prints one JSON object on stdout, errors included. `main` takes its
 * surroundings as parameters, so the tests run the real command.
 *
 * Exit codes: 0 done, 1 failed or something is missing, 2 a wrong command line.
 */
import process from "node:process";
import { connection, login, packaged, signup, token } from "./account.mjs";
import { UsageError, readArgs } from "./args.mjs";
import { Api, CommandError, HOSTED } from "./client.mjs";
import { credentialsFile, readCredentials } from "./credentials.mjs";
import { get, report } from "./reports.mjs";
import { check, init, mcp, sites, tag } from "./setup.mjs";
import { RUN } from "./text.mjs";

export const VERSION = "1.1.0";

/**
 * @typedef {{ values: Record<string, string>, on: Set<string>, words: string[], api: Api,
 *   env: Record<string, string | undefined>, cwd: string, stdin: () => Promise<string>,
 *   fetch: typeof globalThis.fetch }} Context
 * @typedef {{ data: unknown, text: string, code?: number }} Result
 * @typedef {{ use: string, about: string, options?: readonly string[], switches?: readonly string[],
 *   words?: number, needsKey?: boolean, run: (context: Context) => Promise<Result> }} Command
 */

/** @type {Command} */
const instructions = {
  use: "instructions",
  about: "Print the guide for coding agents: setup, checks, API, MCP",
  async run() {
    const text = (await packaged("instructions.md")).trimEnd();
    return { data: { instructions: text }, text };
  },
};

/** @type {Record<string, Command>} */
export const COMMANDS = { instructions, signup, login, token, sites, tag, check, report, get, mcp, init };

/** @param {Command} command */
const usage = (command) => `Usage: ${RUN} ${command.use} [--json]\n\n${command.about}.${command.options?.length ? `\nOptions: ${[...command.options, ...(command.switches ?? [])].map((name) => `--${name}`).join(", ")}` : ""}`;

const HELP = `micaforge ${VERSION}: set up Micaforge web analytics and read the numbers.

Commands
${Object.values(COMMANDS)
  .map((command) => `  ${command.use}\n      ${command.about}`)
  .join("\n")}

Every command takes --json, and --url <address> for a self-hosted install.
MICAFORGE_API_KEY and MICAFORGE_URL replace the stored key and address.

For agents
  Run "${RUN} instructions" first. No command asks a question.
  Only a person can read the sign-in code from the mailbox, unless you can read that mailbox.
`;

/**
 * @param {{ argv?: string[], env?: Record<string, string | undefined>, cwd?: string,
 *   out?: (text: string) => void, err?: (text: string) => void, stdin?: () => Promise<string>,
 *   fetch?: typeof globalThis.fetch }} [surroundings]
 * @returns {Promise<number>} the exit code
 */
export async function main({
  argv = process.argv.slice(2),
  env = process.env,
  cwd = process.cwd(),
  out = (text) => void process.stdout.write(text),
  err = (text) => void process.stderr.write(text),
  stdin = readStdin,
  fetch = globalThis.fetch,
} = {}) {
  const json = argv.includes("--json");
  const [name, ...rest] = argv.filter((arg) => arg !== "--json");
  const command = name && Object.hasOwn(COMMANDS, name) ? COMMANDS[name] : undefined;
  /** @param {string} message @param {string} code @param {number} exit */
  const fail = (message, code, exit) => {
    if (json) out(`${JSON.stringify({ error: { code, message } })}\n`);
    else err(`micaforge: ${message}\n`);
    return exit;
  };

  if (name === "--version" || name === "-v") {
    out(`${VERSION}\n`);
    return 0;
  }
  if (!name || ["--help", "-h", "help"].includes(name)) {
    const about = rest[0] && Object.hasOwn(COMMANDS, rest[0]) ? COMMANDS[rest[0]] : undefined;
    out(about ? `${usage(about)}\n` : HELP);
    return 0;
  }
  if (!command) return fail(`there is no command "${name}". The commands are ${Object.keys(COMMANDS).join(", ")}.`, "usage", 2);
  if (rest.includes("--help") || rest.includes("-h")) {
    out(`${usage(command)}\n`);
    return 0;
  }

  try {
    const args = readArgs(rest, command);
    const { url, key } = connection(env, args.values.url, await readCredentials(credentialsFile(env)), HOSTED);
    if (command.needsKey && !key)
      throw new CommandError(`There is no API key for ${url}. Make an account: ${RUN} signup --email <address> --site <domain>. Or store a key: ${RUN} login --key -`, "no_key");
    const api = new Api({ url, key: command.needsKey ? key : undefined, fetch, version: VERSION });
    const result = await command.run({ ...args, api, env, cwd, stdin, fetch });
    out(`${json ? JSON.stringify(result.data) : result.text}\n`);
    return result.code ?? 0;
  } catch (error) {
    if (error instanceof UsageError) return fail(`${error.message}\n${usage(command)}`, "usage", 2);
    if (error instanceof CommandError) return fail(error.message, error.code, 1);
    return fail(error instanceof Error ? error.message : String(error), "failed", 1);
  }
}

async function readStdin() {
  let text = "";
  for await (const chunk of process.stdin) text += chunk;
  return text;
}
