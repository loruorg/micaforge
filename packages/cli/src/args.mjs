/** A mistake in the command line. It is printed with the command's own help, exit code 2. */
export class UsageError extends Error {}

/**
 * Read `--flag value`, `--flag=value` and `--switch`. An option that the command does not take is
 * an error that lists the ones it takes: a wrong option that is ignored gives a wrong result.
 *
 * @param {string[]} argv
 * @param {{ options?: readonly string[], switches?: readonly string[], words?: number }} takes
 */
export function readArgs(argv, { options = [], switches = [], words = 0 }) {
  /** @type {Record<string, string>} */
  const values = {};
  /** @type {Set<string>} */
  const on = new Set();
  /** @type {string[]} */
  const plain = [];
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (!arg.startsWith("--")) {
      if (plain.length === words) throw new UsageError(`"${arg}" is one word too many`);
      plain.push(arg);
      continue;
    }
    const at = arg.indexOf("=");
    const name = arg.slice(2, at < 0 ? undefined : at);
    if (switches.includes(name)) {
      if (at >= 0) throw new UsageError(`--${name} takes no value`);
      on.add(name);
    } else if (options.includes(name)) {
      const value = at < 0 ? argv[++i] : arg.slice(at + 1);
      if (value === undefined || value === "" || (at < 0 && value.startsWith("--"))) throw new UsageError(`--${name} needs a value`);
      values[name] = value;
    } else {
      const known = [...options, ...switches].map((option) => `--${option}`);
      throw new UsageError(`--${name} is not an option here. ${known.length ? `The options are ${known.join(", ")}.` : "This command has no options."}`);
    }
  }
  return { values, on, words: plain };
}
