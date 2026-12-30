/**
 * The inline script that Astro puts in the head of every page. Astro cannot inject a script tag
 * with attributes, so this makes one.
 *
 * With `<ClientRouter />` the page changes without a load. `astro:page-load` comes after the new
 * title is in place, and also on the first page, which the tracker counts itself.
 */
export function loader(tag: Record<string, string | boolean>): string {
  const { defer: _defer, ...attributes } = tag;
  // "<" would let a value close the inline script.
  const json = JSON.stringify(attributes).replace(/</g, "\\u003c");
  return `(function(w,d,a){if(w.__mfAstro)return;w.__mfAstro=1;var s=d.createElement("script"),k,u=function(){return location.pathname+location.search},p=u();for(k in a)s.setAttribute(k,a[k]);d.head.appendChild(s);d.addEventListener("astro:page-load",function(){if(u()!=p){p=u();w.micaforge&&w.micaforge.pageview&&w.micaforge.pageview()}})})(window,document,${json});`;
}
