/** Which addresses are pages for the public, and where their Markdown copies are. */

/** The dashboard, share and status documents are applications: not indexed, not copied. */
export const isPublicPage = (pathname: string): boolean => !/^\/(app|share|status|404)(\/|$)/.test(pathname);

/** The Markdown copy of a page: `/pricing/` has `/pricing.md`, the home page has `/index.md`. */
export const copyPath = (page: string): string => (page === "/" ? "/index.md" : `${page.replace(/\/+$/, "")}.md`);

/** The page of a Markdown copy. */
export const pagePath = (copy: string): string => (copy === "/index.md" ? "/" : copy.replace(/\.md$/, "/"));
