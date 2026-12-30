/** A printed command must run as it is, also when npx started this one. */
export const RUN = "npx -y @micaforge/cli";

/** The script tag of a site. @param {string} url @param {number} site */
export const tagFor = (url, site) => `<script defer data-site="${site}" src="${url}/mf.js"></script>`;

/** Rows under their headings, in columns. @param {string[]} heads @param {unknown[][]} rows */
export function columns(heads, rows) {
  const cells = [heads, ...rows.map((row) => row.map((value) => (value === null || value === undefined ? "-" : String(value))))];
  const widths = heads.map((_, i) => Math.max(...cells.map((row) => row[i].length)));
  return cells.map((row) => row.map((cell, i) => cell.padEnd(widths[i])).join("  ").trimEnd()).join("\n");
}
