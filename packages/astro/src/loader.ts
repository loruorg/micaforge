/**
 * The inline script that Astro puts in the head of every page. Astro cannot inject a script tag
 * with attributes, so this makes one.
 *
 * `<ClientRouter />` can run it again after a page change. The tracker follows those changes
 * itself, so one tag is enough.
 */
export function loader(tag: Record<string, string | boolean>): string {
  const { defer: _defer, ...attributes } = tag;
  // "<" would let a value close the inline script.
  const json = JSON.stringify(attributes).replace(/</g, "\\u003c");
  return `(function(w,d,a){if(w.__mfAstro)return;w.__mfAstro=1;var s=d.createElement("script"),k;for(k in a)s.setAttribute(k,a[k]);d.head.appendChild(s)})(window,document,${json});`;
}
