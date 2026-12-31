#!/usr/bin/env node
import process from "node:process";

import { main } from "../src/cli.mjs";

// `micaforge instructions | head` closes the pipe early. The reader has what it wanted.
process.stdout.on("error", (error) => {
  if (/** @type {NodeJS.ErrnoException} */ (error).code !== "EPIPE") throw error;
  process.exit();
});

process.exitCode = await main();
