/** A country's flag, from our own files. It decorates the name beside it. */
export function Flag({ code }: { code: string }) {
  const cc = code.trim().toLowerCase();
  if (!/^[a-z]{2}$/.test(cc)) return <span className="mf-flag" aria-hidden="true" />;
  return (
    <img
      className="mf-flag"
      src={`/flags/${cc}.svg`}
      width={18}
      height={12}
      alt=""
      loading="lazy"
      decoding="async"
      onError={(e) => {
        e.currentTarget.style.visibility = "hidden";
      }}
    />
  );
}
