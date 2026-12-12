#!/usr/bin/env node
// The Micaforge MCP server over stdio. See src/bridge.mjs and the README.
import process from "node:process";

import { run } from "../src/bridge.mjs";

// A client that closes its end of stdout has gone; there is nobody left to answer.
process.stdout.on("error", () => process.exit(0));

const code = await run();
// Exit once stdout has taken everything written to it: an idle keep-alive socket must not
// hold the process open, and exiting earlier could cut the last answer short.
process.stdout.write("", () => process.exit(code));
