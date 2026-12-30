#!/usr/bin/env node
import process from "node:process";

import { main } from "../src/cli.mjs";

process.exitCode = await main();
